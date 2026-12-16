//! Durable user decisions and write receipts. Only the UI thread mutates the ledger.
//! A write must have a saved receipt before a worker can send it to GitHub.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Default)]
pub struct Desk {
    pub data: Ledger,
    pub selected: Option<String>,
    pub rows: std::cell::RefCell<Vec<String>>,
    pub hints: bool,
    pub activity: bool,
    pub armed_revision: (String, String),
    pub viewer: Option<changes::Viewer>,
    pub comments: Latest<reviewer::Discussion>,
    pub discussion: Option<reviewer::Discussion>,
    pub show_comments: bool,
    pub diff: Latest<(String, changes::Range, Result<changes::Diff, String>)>,
    pub stack_confirm: Option<(String, Advance)>,
    pub retrying: Option<usize>,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Ledger {
    pub history: triage::History,
    pub done: HashMap<String, Checkpoint>,
    pub jobs: Vec<Job>,
    pub marks: HashSet<String>,
    pub fixes: HashMap<String, Fix>,
    pub advance: HashMap<String, Advance>,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Advance {
    pub head: String,
    pub parent: String,
    pub target: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Fix {
    pub before: String,
    pub after: String,
    pub provider: String,
    pub report: String,
    pub ci: String,
    pub original_checks: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Checkpoint {
    fingerprint: String,
    at: i64,
    later: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Op {
    Approve,
    Merge,
    Auto(bool),
    Update,
    Fix,
    Request(Vec<String>),
    Advance(String),
}
impl Op {
    pub fn label(&self) -> &'static str {
        match self {
            Self::Approve => "Approve",
            Self::Merge => "Merge",
            Self::Auto(true) => "Enable auto-merge",
            Self::Auto(false) => "Disable auto-merge",
            Self::Update => "Update branch",
            Self::Fix => "Agent fix",
            Self::Request(_) => "Request review",
            Self::Advance(_) => "Advance stack",
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub enum Status {
    Running,
    Failed,
    Interrupted,
    Sent,
    Discarded,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Job {
    pub id: String,
    pub head: String,
    pub base: String,
    pub op: Op,
    pub automatic: bool,
    pub status: Status,
    pub detail: String,
    pub at: i64,
}
impl Job {
    // At most one writer per PR. A failed operation can only be retried from
    // its own receipt. A manual and a stack merge have the same effect.
    fn blocks(&self, p: &PullRequest, op: &Op, retry: bool) -> bool {
        if self.id != p.id {
            return false;
        }
        if self.status == Status::Running {
            return true;
        }
        let merge = |op: &Op| matches!(op, Op::Merge | Op::Advance(_));
        if self.head != p.head_oid || (&self.op != op && !(merge(&self.op) && merge(op))) {
            return false;
        }
        match self.status {
            Status::Failed => !retry,
            Status::Sent => !matches!(op, Op::Auto(_)),
            Status::Discarded => false,
            Status::Interrupted | Status::Running => true,
        }
    }

    fn observed(&self, p: &PullRequest) -> bool {
        self.head == p.head_oid
            && match &self.op {
                Op::Approve => p.viewer_approved && p.reviewed_oid == self.head,
                Op::Auto(on) => (p.auto_merge == model::AutoMerge::On) == *on,
                Op::Request(who) => who.iter().all(|l| p.requested_reviewers.contains(l)),
                _ => false,
            }
    }
    pub fn can_retry(&self, p: &PullRequest) -> bool {
        self.status == Status::Failed
            && self.id == p.id
            && !p.head_oid.is_empty()
            && self.head == p.head_oid
            && self.base == p.base_name
            && !self.observed(p)
            && match &self.op {
                Op::Approve => can_approve(p),
                Op::Merge => {
                    p.ownership == Ownership::Mine && p.merge_readiness.is_ready() && !p.is_draft
                }
                Op::Auto(on) => {
                    if *on {
                        p.auto_merge == model::AutoMerge::Available && !p.merge_readiness.is_ready()
                    } else {
                        p.auto_merge == model::AutoMerge::On
                    }
                }
                Op::Fix => p.agent_prompt().is_some(),
                Op::Update => p.can_update_branch,
                Op::Request(who) => {
                    p.unanswered_threads == Some(0)
                        && who
                            .iter()
                            .all(|l| p.due_for_another_look().contains(&l.as_str()))
                }
                Op::Advance(_) => stack_ready(p),
            }
    }
}
pub fn can_approve(p: &PullRequest) -> bool {
    !p.is_draft
        && p.ownership == Ownership::Theirs
        && matches!(
            p.attention(0, 0, current_epoch_hour()),
            PrAttention::IncomingAssigned | PrAttention::IncomingViaTeam
        )
}
fn fingerprint(p: &PullRequest) -> String {
    let mut replies: Vec<_> = p.feedback.iter().map(|t| &t.0).collect();
    replies.sort();
    let mut approvals = p.approved_by.clone();
    approvals.sort();
    let mut failures: Vec<_> = p.failing_checks.iter().map(|c| &c.name).collect();
    failures.sort();
    let mut reviewers = p.requested_reviewers.clone();
    reviewers.sort();
    let facts = (
        &p.head_oid,
        &p.base_name,
        p.is_draft,
        p.review_state,
        p.ci_status,
        p.merge_readiness,
        p.asked.as_ref().map(|a| &a.at),
        p.unanswered_threads,
        replies,
        &p.feedback_at,
        approvals,
        failures,
        &p.changes_requested,
        reviewers,
        p.incoming_reason,
    );
    blake3::hash(&serde_json::to_vec(&facts).unwrap())
        .to_hex()
        .to_string()
}
impl Ledger {
    pub fn interrupt(&mut self) {
        for j in &mut self.jobs {
            if j.status == Status::Running {
                j.status = Status::Interrupted;
                j.detail =
                    "Interrupted. Check GitHub before discarding. No automatic replay.".into();
            }
        }
    }
    fn reconcile(&mut self, p: &PullRequest, now: i64) -> bool {
        if p.head_oid.is_empty() {
            return false;
        }
        let mut changed = false;
        for j in &mut self.jobs {
            if j.id == p.id
                && matches!(j.status, Status::Interrupted | Status::Failed)
                && j.observed(p)
            {
                j.status = Status::Sent;
                j.detail = "Confirmed on GitHub".into();
                changed = true;
            }
        }
        if let Some(f) = self.fixes.get_mut(&p.id)
            && p.head_oid == f.after
            && f.ci != p.ci_status.as_str()
        {
            f.ci = p.ci_status.as_str().into();
            changed = true;
        }
        if self
            .advance
            .get(&p.id)
            .is_some_and(|a| a.head != p.head_oid)
        {
            self.advance.remove(&p.id);
            changed = true;
        }
        if self
            .done
            .get(&p.id)
            .is_some_and(|d| d.fingerprint != fingerprint(p) || (d.later && now >= d.at + 3600))
        {
            self.done.remove(&p.id);
            changed = true;
        }
        changed
    }
}
impl App {
    pub fn save_workflow(&mut self) -> bool {
        if self.preview {
            return true;
        }
        let saved = self.db().is_some_and(|db| {
            db.set_setting(
                "workflow_v1",
                &serde_json::to_string(&self.desk.data).unwrap(),
            )
            .is_ok()
        });
        if !saved {
            self.status_banner = Some(Notice::error(
                "Could not save activity.",
                "Check database access. New actions are paused until the next successful save.",
            ))
        }
        saved
    }
    pub fn checkpoint(&mut self, id: &str, later: bool) {
        if let Some(p) = self
            .prs
            .iter()
            .find(|p| p.id == id && !p.head_oid.is_empty())
        {
            self.desk.data.done.insert(
                id.into(),
                Checkpoint {
                    fingerprint: fingerprint(p),
                    at: chrono::Utc::now().timestamp(),
                    later,
                },
            );
            if !self.save_workflow() {
                self.desk.data.done.remove(id);
            }
        }
    }
    pub fn stale_diff(&self, p: &PullRequest) -> bool {
        self.desk
            .viewer
            .as_ref()
            .is_some_and(|v| v.id == p.id && !v.range.valid(p))
    }
    pub fn begin(&mut self, p: &PullRequest, op: Op, automatic: bool) -> bool {
        if self.preview
            || p.head_oid.is_empty()
            || self.boot_failed
            || (op == Op::Approve && p.viewer_approved && p.reviewed_oid == p.head_oid)
        {
            return false;
        }
        if matches!(op, Op::Approve | Op::Merge | Op::Auto(true)) && self.stale_diff(p) {
            self.status_banner = Some(Notice::error(
                "The diff is out of date.",
                "Open the current changes before proceeding.",
            ));
            return false;
        }
        let jobs = &mut self.desk.data.jobs;
        if jobs
            .iter()
            .enumerate()
            .any(|(i, j)| j.blocks(p, &op, self.desk.retrying == Some(i)))
        {
            self.status_banner = Some(Notice::info(
                "Check Activity before continuing.",
                "This PR has a pending or previous operation.",
            ));
            return false;
        }
        jobs.push(Job {
            id: p.id.clone(),
            head: p.head_oid.clone(),
            base: p.base_name.clone(),
            op,
            automatic,
            status: Status::Running,
            detail: String::new(),
            at: chrono::Utc::now().timestamp(),
        });
        if !self.save_workflow() {
            self.desk.data.jobs.pop();
            return false;
        }
        true
    }
    pub fn finish(&mut self, id: &str, result: &Result<(), String>) {
        if let Some(job) = self
            .desk
            .data
            .jobs
            .iter_mut()
            .rev()
            .find(|j| j.id == id && j.status == Status::Running)
        {
            job.status = if result.is_ok() {
                Status::Sent
            } else {
                Status::Failed
            };
            job.detail = result.as_ref().err().cloned().unwrap_or_default();
            if matches!(job.op, Op::Advance(_)) && result.is_ok() {
                self.desk.data.advance.remove(id);
            }
            self.desk.data.done.remove(id);
            self.save_workflow();
        }
    }
    pub fn retry(&mut self, index: usize) {
        let Some(j) = self.desk.data.jobs.get(index).cloned() else {
            return;
        };
        let Some(p) = self.prs.iter().find(|p| j.can_retry(p)).cloned() else {
            return;
        };
        let count = self.desk.data.jobs.len();
        self.desk.retrying = Some(index);
        match j.op {
            Op::Approve => self.press_approve(&p.id),
            Op::Merge => self.press_merge(&p.id),
            Op::Update => self.press_unblock(&p.id, Unblock::UpdateBranch),
            Op::Auto(on) if self.auto_merge_target(&p.id) == Some(on) => {
                self.press_auto_merge(&p.id)
            }
            Op::Fix => self.press_fix(&p.id),
            Op::Request(who) => {
                self.dispatch_plans(vec![(p, autonomy::Action::RerequestReview(who))])
            }
            Op::Advance(parent)
                if self.desk.data.advance.get(&p.id).is_some_and(|a| {
                    a.target == p.base_name && a.head == p.head_oid && a.parent == parent
                }) =>
            {
                self.dispatch_plans(vec![(p, autonomy::Action::Advance(parent))])
            }
            _ => {}
        }
        self.desk.retrying = None;
        if self.desk.data.jobs.len() > count {
            self.desk.data.jobs[index].status = Status::Discarded;
            self.save_workflow();
        }
    }
    pub fn reconcile_work(&mut self) {
        let now = chrono::Utc::now().timestamp();
        let mut changed = false;
        for p in &self.prs {
            changed |= self.desk.data.reconcile(p, now);
        }
        if changed {
            self.save_workflow();
        }
        if let Some((id, a)) = &self.desk.stack_confirm
            && stacks::enrollment(&self.prs, id).as_ref() != Some(a)
        {
            self.desk.stack_confirm = None;
        }
        if let Some((id, _)) = &self.merge_armed
            && !self.prs.iter().any(|p| {
                &p.id == id
                    && self.desk.armed_revision == (p.head_oid.clone(), p.base_name.clone())
                    && p.merge_readiness.is_ready()
            })
        {
            self.merge_armed = None;
        }
    }
    pub fn dispatch_plans(&mut self, plans: Vec<(PullRequest, autonomy::Action)>) {
        if self.preview
            || !self.allow_os_side_effects
            || self.autonomy_worker.is_pending()
            || self
                .desk
                .data
                .jobs
                .iter()
                .any(|j| j.automatic && j.status == Status::Running)
        {
            return;
        }
        let jobs: Vec<_> = plans
            .into_iter()
            .filter(|(p, a)| self.begin(p, a.op(), true))
            .collect();
        if jobs.is_empty() {
            return;
        }
        self.autonomy_worker.request((), move |()| {
            jobs.into_iter()
                .map(|(p, a)| {
                    let r = autonomy::perform(&p, &a);
                    (p, a, r)
                })
                .collect()
        });
    }
}

pub fn stack_ready(p: &PullRequest) -> bool {
    p.ownership == Ownership::Mine
        && !p.is_draft
        && p.stack_base.is_none()
        && !p.base_name.is_empty()
        && !p.head_oid.is_empty()
        && p.merge_readiness == model::MergeReadiness::Ready
        && p.review_state == model::ReviewState::Approved
        && p.ci_status == CiStatus::Passing
        && p.unanswered_threads == Some(0)
        && p.auto_merge != model::AutoMerge::On
}

#[cfg(test)]
mod tests {
    use super::*;
    fn app() -> App {
        let mut s = init();
        s.allow_os_side_effects = false;
        s.db.set(Database::open_in_memory().unwrap()).ok().unwrap();
        s.prs = scenes::demo_prs();
        for p in &mut s.prs {
            p.head_oid = "head".into();
            p.base_name = "main".into();
        }
        s
    }
    #[test]
    fn restart_preserves_marks_and_checkpoints_and_quarantines_pending_writes() {
        let mut s = app();
        let mut p = s.prs[0].clone();
        s.desk.data.marks.insert("hunk".into());
        s.checkpoint(&p.id, false);
        assert!(s.begin(&p, Op::Approve, false));
        assert!(!s.begin(&p, Op::Approve, false));
        assert!(!s.begin(&p, Op::Update, true));
        let snap = s.db().unwrap().load_snapshot().unwrap();
        let mut restored = app();
        restored.apply_snapshot(snap);
        assert!(restored.desk.data.marks.contains("hunk"));
        assert!(restored.desk.data.done.contains_key(&p.id));
        assert_eq!(restored.desk.data.jobs[0].status, Status::Interrupted);
        assert!(!restored.begin(&p, Op::Approve, false));
        p.reviewed_oid = p.head_oid.clone();
        p.viewer_approved = true;
        restored.desk.data.reconcile(&p, 0);
        assert_eq!(restored.desk.data.jobs[0].status, Status::Sent);
        assert!(!restored.begin(&p, Op::Approve, false));
    }
    #[test]
    fn prior_failures_require_deliberate_retry_on_the_same_revision() {
        let mut s = app();
        let mut p = s.prs[0].clone();
        assert!(s.begin(&p, Op::Approve, false));
        s.finish(&p.id, &Err("network".into()));
        assert!(!s.begin(&p, Op::Approve, false));
        let j = &s.desk.data.jobs[0];
        assert!(j.can_retry(&p));
        p.base_name = "release".into();
        assert!(!j.can_retry(&p));
        p.base_name = "main".into();
        p.head_oid = "next".into();
        assert!(!j.can_retry(&p));
        p.head_oid.clear();
        assert!(!j.can_retry(&p));
        assert!(!s.begin(&p, Op::Approve, false));
    }
    #[test]
    fn retry_replaces_only_the_failed_attempt_and_cannot_repeat_a_success() {
        let mut s = app();
        let p = s.prs[0].clone();
        for attempt in 0usize..3 {
            s.desk.retrying = attempt.checked_sub(1usize);
            assert!(s.begin(&p, Op::Approve, false));
            if let Some(i) = s.desk.retrying.take() {
                s.desk.data.jobs[i].status = Status::Discarded
            }
            if attempt < 2 {
                s.finish(&p.id, &Err("offline".into()))
            } else {
                s.finish(&p.id, &Ok(()))
            }
        }
        assert!(!s.begin(&p, Op::Approve, false));
    }
    #[test]
    fn a_stale_diff_blocks_writes_and_a_new_head_resets_merge_confirmation() {
        let mut s = app();
        s.preview = true;
        let mut p = s.prs[1].clone();
        p.merge_readiness = model::MergeReadiness::Ready;
        s.prs = vec![p.clone()];
        s.open_diff(&p, None);
        s.press_merge(&p.id);
        assert!(s.merge_armed.is_some());
        p.head_oid = "new".into();
        s.prs[0] = p.clone();
        s.reconcile_work();
        assert!(s.merge_armed.is_none());
        s.preview = false;
        assert!(!s.begin(&p, Op::Merge, false));
        assert!(s.desk.data.jobs.is_empty());
    }
    #[test]
    fn clock_ticks_do_not_resurface_done_but_new_feedback_requests_and_ci_do() {
        let mut s = app();
        let p = s.prs[0].clone();
        for event in 0..4 {
            s.checkpoint(&p.id, false);
            let mut next = p.clone();
            next.idle_hours += 48;
            assert!(!s.desk.data.reconcile(&next, i64::MAX));
            assert!(!s.needs_you(&p, 0));
            assert!(!s.in_inbox(&p, 0));
            match event {
                0 => next.head_oid = "new".into(),
                1 => {
                    next.asked = Some(model::Ask {
                        at: "later".into(),
                        ..Default::default()
                    })
                }
                2 => next.ci_status = CiStatus::Failing,
                _ => next
                    .feedback
                    .push(("reply".into(), "comment".into(), "url".into())),
            }
            assert!(s.desk.data.reconcile(&next, 1));
            assert!(!s.desk.data.reconcile(&next, 2));
        }
        s.checkpoint(&p.id, true);
        let at = s.desk.data.done[&p.id].at;
        assert!(!s.desk.data.reconcile(&p, at + 3599));
        assert!(s.desk.data.reconcile(&p, at + 3600));
    }
    #[test]
    fn stacks_require_explicit_permission_pinned_to_a_child_and_passing_checks() {
        let mut s = app();
        let mut p = s.prs.iter().find(|p| p.number == 412).unwrap().clone();
        let a = stacks::enrollment(&s.prs, &p.id).unwrap();
        assert!(a.parent.ends_with("/418"));
        assert_eq!(a.target, "main");
        assert!(s.desk.data.advance.is_empty());
        s.desk.data.advance.insert(p.id.clone(), a);
        p.review_state = model::ReviewState::Approved;
        p.unanswered_threads = Some(0);
        p.ci_status = CiStatus::Passing;
        p.merge_readiness = model::MergeReadiness::Ready;
        assert!(!stack_ready(&p));
        p.stack_base = None;
        assert!(stack_ready(&p));
        p.ci_status = CiStatus::Pending;
        assert!(!stack_ready(&p));
        p.ci_status = CiStatus::Passing;
        p.unanswered_threads = None;
        assert!(!stack_ready(&p));
        p.head_oid = "new".into();
        s.desk.data.reconcile(&p, 0);
        assert!(s.desk.data.advance.is_empty());
    }
    #[test]
    fn deduplicated_stack_updates_are_grouped_without_losing_other_notifications() {
        let prs = scenes::demo_prs();
        let events: Vec<_> = prs
            .iter()
            .take(3)
            .map(|p| NotificationEvent {
                id: p.id.clone(),
                title: p.title.clone(),
                body: p.title.clone(),
                pr_url: p.url.clone(),
                kind: model::NotificationKind::ReviewActivity,
                timestamp_label: "now".into(),
                unread: true,
            })
            .collect();
        let db = Database::open_in_memory().unwrap();
        for e in &events {
            assert!(db.insert_notification(e).unwrap());
            assert!(!db.insert_notification(e).unwrap());
        }
        let summaries = stacks::consolidate(&prs, &events);
        assert_eq!(summaries.len(), 2);
        assert!(summaries.iter().any(|e| e.title.contains("2 updates")));
    }
}
