//! Separate the cost of investigating a PR from the decision left to the reviewer.
use crate::*;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bucket {
    Needs,
    Quick,
    Lgtm,
    Unknown,
    Running,
}
use Bucket::*;

pub fn sensitive(p: &PullRequest) -> bool {
    let title = p.title.to_ascii_lowercase();
    title.contains("hotfix")
        || title.contains("security")
        || p.files.iter().any(|path| {
            let lower = path.to_ascii_lowercase();
            [
                "payment",
                "permission",
                "authoriz",
                "authentication",
                "auth_",
                "password",
                "refund",
                "payout",
                "schema.graphql",
                ".tf",
                "auth/",
                "auth.",
                "login",
                "oauth",
                "secret",
                "migration",
                "security",
                "billing",
                "infra/",
                "terraform",
                ".github/",
                "dockerfile",
                "session",
                "access_control",
                "credentials",
                "crypto",
                "passwd",
                "token",
                "webhook/sign",
            ]
            .iter()
            .any(|part| lower.contains(part))
        })
}
fn complete(p: &PullRequest) -> bool {
    !p.files.is_empty() && p.changed_files == Some(p.files.len())
}
pub fn routine(p: &PullRequest) -> Option<&'static str> {
    if !complete(p) || sensitive(p) || p.external || p.is_draft {
        return None;
    }
    if p.files
        .iter()
        .all(|f| f.ends_with(".md") || f.ends_with(".rst"))
    {
        Some("Documentation only")
    } else if p.files.iter().all(|f| {
        (f.starts_with("locales/") || f.contains("/locales/") || f.contains("/locale/"))
            && (f.ends_with(".po") || f.ends_with(".json") || f.ends_with(".strings"))
    }) {
        Some("Translations only")
    } else {
        None
    }
}
pub fn fast(p: &PullRequest, a: &HashMap<String, f32>) -> (Bucket, &'static str) {
    let high = |q: &str| a.get(q).is_some_and(|v| *v >= 0.65);
    let low = |q: &str| a.get(q).is_some_and(|v| *v <= 0.10);
    if p.is_draft {
        return (Unknown, "Draft");
    }
    if p.ci_status == CiStatus::Failing || p.merge_readiness == model::MergeReadiness::Conflicts {
        return (Needs, "Check the blockers");
    }
    if !p.feedback.is_empty() {
        return (Needs, "Open feedback");
    }
    if p.review_state == model::ReviewState::ChangesRequested {
        return (Needs, "Changes requested");
    }
    if sensitive(p) || high("sensitive") {
        return (Needs, "Sensitive change");
    }
    if high("decision") {
        return (Needs, "Product decision");
    }
    if let Some(reason) = routine(p) {
        return (Lgtm, reason);
    }
    if p.external {
        return (Needs, "External contribution");
    }
    if p.additions.saturating_add(p.deletions) >= 600 {
        return (Needs, "Large change");
    }
    if !complete(p) {
        return (Unknown, "Incomplete file list");
    }
    if high("context") || high("reading") {
        return (Needs, "Needs surrounding code");
    }
    if high("behavior") {
        return (Needs, "Behavior change");
    }
    if a.get("_patch") == Some(&1.)
        && a.get("mechanical").is_some_and(|v| *v >= 0.95)
        && ["behavior", "sensitive", "decision", "context"]
            .iter()
            .all(|q| low(q))
    {
        return (Lgtm, "Mechanical diff");
    }
    if p.additions.saturating_add(p.deletions) <= 120 && p.files.len() <= 4 {
        return (
            Quick,
            if high("followup") {
                "Follow-up change"
            } else if high("pattern") {
                "Matches an existing pattern"
            } else {
                "Small change"
            },
        );
    }
    (Unknown, "Review required")
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Settings {
    pub automatic: bool,
    pub mine: bool,
    pub private: bool,
    pub patch: bool,
    pub thorough: bool,
    pub parallel: bool,
    pub limit: usize,
    pub instructions: String,
    pub paths: String,
}
impl Settings {
    pub fn cap(&self) -> usize {
        if self.limit == 0 {
            10
        } else {
            self.limit.min(100)
        }
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    Clean,
    Glance,
    Concern,
    Decision,
    Incomplete,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Report {
    pub verdict: Verdict,
    pub summary: String,
    pub findings: Vec<Finding>,
    #[serde(default)]
    pub resolved: Vec<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Finding {
    pub path: String,
    pub line: u32,
    pub issue: String,
    pub action: String,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Record {
    pub head: String,
    pub key: String,
    pub provider: String,
    pub result: Result<Report, String>,
    pub answers: Vec<(String, String)>,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Note {
    pub repo: String,
    pub path: String,
    pub source: String,
    pub text: String,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct History {
    pub settings: Settings,
    pub records: HashMap<String, Vec<Record>>,
    pub notes: Vec<Note>,
    pub day: String,
    pub used: usize,
}
#[derive(Clone)]
pub struct Request {
    pub id: String,
    pub key: String,
    pub question: Option<String>,
    pub automatic: bool,
}
#[derive(Default)]
pub struct Runtime {
    pub queue: VecDeque<Request>,
    pub running: HashSet<String>,
    pub jobs: RowJobs<Request, Result<Report, String>>,
    pub focused: bool,
    pub open_reviews: HashMap<String, String>,
    pub open_fixes: HashSet<String>,
    pub remembering: Option<(String, String)>,
    pub questions: HashMap<String, Vec<(String, String)>>,
    pub drafting: Option<(String, String)>,
    pub editing: Option<String>,
    pub fix_confirm: Option<(String, String)>,
}
impl Report {
    pub fn actionable(&self) -> bool {
        !self.findings.is_empty() || self.verdict == Verdict::Decision
    }
}

impl History {
    pub fn related<'a>(&'a self, p: &'a PullRequest) -> impl Iterator<Item = &'a Note> {
        self.notes
            .iter()
            .rev()
            .filter(move |n| n.repo == p.repo && p.files.contains(&n.path))
    }
    pub fn watch(&self, p: &PullRequest) -> bool {
        self.related(p).next().is_some()
            || self
                .settings
                .paths
                .split(',')
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .any(|pattern| {
                    p.files
                        .iter()
                        .any(|file| file.starts_with(pattern.trim_end_matches('*')))
                })
    }
}
impl App {
    pub fn history(&self) -> &History {
        &self.desk.data.history
    }
    pub fn review_key(&self, p: &PullRequest) -> String {
        let mut h = blake3::Hasher::new();
        for field in [
            "review-v1",
            &p.id,
            &p.head_oid,
            &p.title,
            &p.body,
            &p.base_oid,
            &p.base_name,
            self.agent.provider.id(),
            &self.agent.model,
            &self.history().settings.instructions,
            &p.feedback_at,
        ] {
            h.update(field.as_bytes());
            h.update(&[0]);
        }
        for n in self.history().related(p).take(6) {
            h.update(n.path.as_bytes());
            h.update(n.text.as_bytes());
        }
        for f in &p.feedback {
            h.update(f.0.as_bytes());
        }
        h.finalize().to_hex().to_string()
    }
    pub fn current_review(&self, p: &PullRequest) -> Option<&Record> {
        let r = self.history().records.get(&p.id)?.last()?;
        (r.head == p.head_oid && r.key == self.review_key(p)).then_some(r)
    }
    pub fn busy_review(&self, id: &str) -> bool {
        self.reviews.running.contains(id) || self.reviews.queue.iter().any(|r| r.id == id)
    }
    pub fn recommendation(&self, p: &PullRequest) -> (Bucket, String) {
        if p.head_oid.is_empty() {
            return (Unknown, "Waiting for sync".into());
        }
        let a = self.answers_for(p);
        let (bucket, reason) = fast(p, &a);
        if self.busy_review(&p.id) {
            return (
                Running,
                if self.reviews.running.contains(&p.id) {
                    "Review in progress"
                } else {
                    "Queued for review"
                }
                .into(),
            );
        }
        if let Some(record) = self.current_review(p) {
            let Ok(r) = &record.result else {
                return (Unknown, "Review failed · retry".into());
            };
            let outcome = match r.verdict {
                Verdict::Incomplete => Unknown,
                Verdict::Decision | Verdict::Concern => Needs,
                _ if sensitive(p)
                    || p.external
                    || p.is_draft
                    || !p.feedback.is_empty()
                    || a.get("sensitive").is_some_and(|x| *x >= 0.65)
                    || p.ci_status == CiStatus::Failing
                    || p.merge_readiness == model::MergeReadiness::Conflicts
                    || p.review_state == model::ReviewState::ChangesRequested
                    || self.history().watch(p)
                    || a.get("decision").is_some_and(|x| *x >= 0.65) =>
                {
                    Needs
                }
                Verdict::Glance => Quick,
                Verdict::Clean => Lgtm,
            };
            return (outcome, format!("{} · {}", record.provider, r.summary));
        }
        if self.history().watch(p) {
            return (Needs, "Flagged for careful review".into());
        }
        if self.history().records.contains_key(&p.id) {
            return (Needs, "Previous review is out of date".into());
        }
        if self.desk.data.history.settings.thorough && bucket == Lgtm && self.auto_scope(p) {
            return (Unknown, "Awaiting thorough review".into());
        }
        if a.contains_key("_patch")
            && let Some(j) = self.judgment(p)
        {
            return (bucket, format!("{} · {reason}", j.by));
        }
        (bucket, reason.into())
    }
    pub fn auto_scope(&self, p: &PullRequest) -> bool {
        let settings = &self.history().settings;
        (if p.ownership == Ownership::Mine {
            settings.mine
        } else {
            settings.automatic
                && p.incoming_reason == model::IncomingReason::AssignedOrReviewRequested
        }) && !p.is_draft
            && (!p.private_repo || settings.private)
            && !self.ignored.contains(&p.id)
            && !self.desk.data.done.contains_key(&p.id)
            && !self.hidden_from_inbox(p, current_epoch_hour())
    }
    fn auto_review(&self, p: &PullRequest) -> bool {
        if !self.auto_scope(p) || self.current_review(p).is_some() {
            return false;
        }
        let h = self.history();
        if h.settings.thorough || h.watch(p) || h.records.contains_key(&p.id) || sensitive(p) {
            return true;
        }
        let (b, _) = fast(p, &self.answers_for(p));
        matches!(b, Needs | Unknown) || (p.ownership == Ownership::Mine && b != Lgtm)
    }
    pub fn plan_reviews(&mut self) {
        if self.preview
            || !self.allow_os_side_effects
            || !self.onboarded
            || self.boot_failed
            || self.ai.worker.is_pending()
        {
            return;
        }
        if self.history().day == chrono::Local::now().date_naive().to_string()
            && self.history().used >= self.history().settings.cap()
        {
            return;
        }
        let ids: Vec<_> = self
            .prs
            .iter()
            .filter(|p| self.auto_review(p))
            .map(|p| p.id.clone())
            .collect();
        for id in ids {
            self.enqueue(&id, None, true)
        }
    }
    pub fn enqueue(&mut self, id: &str, question: Option<String>, automatic: bool) {
        if self.busy_review(id) || self.preview || !self.allow_os_side_effects || self.boot_failed {
            return;
        }
        let Some(p) = self.prs.iter().find(|p| p.id == id) else {
            return;
        };
        if p.head_oid.is_empty()
            || p.base_oid.is_empty()
            || (p.private_repo && !self.history().settings.private)
        {
            return;
        }
        let req = Request {
            id: id.into(),
            key: self.review_key(p),
            question,
            automatic,
        };
        if automatic {
            self.reviews.queue.push_back(req)
        } else {
            self.reviews.queue.push_front(req)
        }
    }
    pub fn poll_reviews(&mut self) -> bool {
        let (landed, mut changed) = self.reviews.jobs.take_landed();
        for (id, req, result) in landed {
            self.reviews.running.remove(&id);
            let Some(p) = self
                .prs
                .iter()
                .find(|p| p.id == id && self.review_key(p) == req.key)
            else {
                continue;
            };
            let records = self
                .desk
                .data
                .history
                .records
                .entry(id.clone())
                .or_default();
            if let Some(q) = req.question {
                match result {
                    Ok(reply) => {
                        if let Some(row) = records.last_mut().filter(|r| r.key == req.key) {
                            row.answers.push((q, reply.summary));
                            if row.answers.len() > 8 {
                                row.answers.remove(0);
                            }
                        } else {
                            let answers = self.reviews.questions.entry(req.key).or_default();
                            answers.push((q, reply.summary));
                            if answers.len() > 8 {
                                answers.remove(0);
                            }
                        }
                    }
                    Err(e) => self.status_banner = Some(Notice::error("Could not answer.", e)),
                }
            } else {
                records.push(Record {
                    key: req.key,
                    head: p.head_oid.clone(),
                    provider: self.agent.provider.label().into(),
                    result,
                    answers: vec![],
                });
                if records.len() > 4 {
                    records.remove(0);
                }
                if records.last().is_some_and(|r|matches!(&r.result,Ok(r) if matches!(r.verdict,Verdict::Concern|Verdict::Decision))){
                    self.desk.data.done.remove(&id);
                }
            }
            self.save_workflow();
        }
        if changed {
            self.reviews
                .running
                .retain(|id| self.reviews.jobs.contains(id));
        }
        if self.preview || !self.allow_os_side_effects || self.boot_failed {
            return changed;
        }
        while self.reviews.running.len()
            < if self.history().settings.parallel {
                2
            } else {
                1
            }
        {
            let Some(req) = self.reviews.queue.pop_front() else {
                break;
            };
            changed = true;
            let Some(p) = self.prs.iter().find(|p| p.id == req.id).cloned() else {
                continue;
            };
            if self.review_key(&p) != req.key
                || (p.private_repo && !self.history().settings.private)
                || (req.automatic && !self.auto_review(&p))
            {
                continue;
            }
            let h = &mut self.desk.data.history;
            let day = chrono::Local::now().date_naive().to_string();
            if day != h.day {
                h.day = day;
                h.used = 0;
            }
            if h.used >= h.settings.cap() {
                self.status_banner = Some(Notice::info(
                    "Daily agent limit reached.",
                    "Review remaining PRs manually or change the limit in Settings.",
                ));
                self.reviews.queue.clear();
                break;
            }
            h.used += 1;
            if !self.save_workflow() {
                self.reviews.queue.clear();
                break;
            }
            let cfg = self.agent.clone();
            let reason = self.recommendation(&p).1;
            let prev = self
                .history()
                .records
                .get(&p.id)
                .and_then(|rs| rs.iter().rev().find(|r| r.result.is_ok()))
                .cloned();
            let notes = self.history().related(&p).take(6).cloned().collect();
            let instructions = self.history().settings.instructions.clone();
            let q = req.question.clone();
            let id = p.id.clone();
            self.reviews.running.insert(id.clone());
            self.reviews
                .jobs
                .start(&id, req, self.waker.as_ref(), move || {
                    reviewer::run(&p, &cfg, &reason, prev, notes, &instructions, q)
                });
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn fixture() -> App {
        let mut s = init();
        s.preview = true;
        SCENES.iter().find(|(name, _)| *name == "triage").unwrap().1(&mut s);
        s
    }
    #[test]
    fn replay_assigned_reviews_and_override_unsafe_shortcuts() {
        let s = fixture();
        assert_eq!(
            s.prs
                .iter()
                .map(|p| s.recommendation(p).0)
                .collect::<Vec<_>>(),
            [Needs, Quick, Lgtm, Lgtm, Lgtm, Lgtm, Running]
        );
        let mut p = s.prs[3].clone();
        let mut a = s.answers_for(&p);
        a.remove("_patch");
        assert_eq!(fast(&p, &a).0, Quick);
        a.insert("_patch".into(), 1.);
        p.changed_files = Some(2);
        assert_eq!(fast(&p, &a).0, Unknown);
        p.files.push("auth/session.rs".into());
        assert_eq!(fast(&p, &a).0, Needs);
        p = s.prs[2].clone();
        p.ci_status = CiStatus::Failing;
        assert_eq!(fast(&p, &a).0, Needs);
    }
    #[test]
    fn clean_report_cannot_override_risk_and_becomes_stale() {
        let mut s = fixture();
        let mut p = s.prs[5].clone();
        p.files = vec!["payments/capture.rs".into()];
        assert_eq!(s.recommendation(&p).0, Needs);
        p.head_oid = "new".into();
        assert!(s.current_review(&p).is_none());
        assert_eq!(s.recommendation(&p).0, Needs);
        s.agent.model = "different".into();
        assert!(s.current_review(&s.prs[5]).is_none());
    }
    #[test]
    fn notes_match_repo_and_path_and_survive_restart() {
        let mut s = fixture();
        let p = s.prs[2].clone();
        s.desk.data.history.notes.push(Note {
            repo: p.repo.clone(),
            source: p.url.clone(),
            path: p.files[0].clone(),
            text: "Verify plural forms".into(),
        });
        s.preview = false;
        s.db.set(Database::open_in_memory().unwrap()).ok().unwrap();
        assert!(s.save_workflow());
        let h = s.db().unwrap().load_snapshot().unwrap().workflow.history;
        assert!(h.watch(&p));
        assert!(!h.watch(&s.prs[3]));
        let mut other = p.clone();
        other.repo = "org/other".into();
        assert!(!h.watch(&other));
        assert_eq!(s.recommendation(&p).0, Needs);
        assert!(h.records.contains_key(&s.prs[0].id));
    }
    #[test]
    fn automatic_dispatch_requires_consent_and_honors_the_daily_limit() {
        let mut s = fixture();
        s.preview = false;
        s.onboarded = true;
        s.allow_os_side_effects = true;
        s.reviews.running.clear();
        s.prs = vec![s.prs[1].clone()];
        s.prs[0].private_repo = true;
        s.plan_reviews();
        assert!(s.reviews.queue.is_empty());
        s.desk.data.history.settings.automatic = true;
        s.desk.data.history.settings.thorough = true;
        s.plan_reviews();
        assert!(s.reviews.queue.is_empty());
        s.desk.data.history.settings.private = true;
        s.plan_reviews();
        s.plan_reviews();
        assert_eq!(s.reviews.queue.len(), 1);
        s.desk.data.history.day = chrono::Local::now().date_naive().to_string();
        s.desk.data.history.used = 100;
        s.poll_reviews();
        assert!(s.reviews.queue.is_empty() && s.reviews.jobs.is_empty());
        assert!(s.status_banner.is_some());
    }
    #[test]
    fn late_results_are_discarded_and_failed_reviews_are_retryable() {
        let mut s = fixture();
        for stale in [true, false] {
            let p = &s.prs[1];
            let id = p.id.clone();
            let req = Request {
                id: id.clone(),
                key: s.review_key(p),
                question: None,
                automatic: false,
            };
            s.reviews
                .jobs
                .start(&id, req, None, || Err("offline".into()));
            if stale {
                s.prs[1].head_oid = "another".into()
            }
            for _ in 0..200 {
                if s.poll_reviews() {
                    break;
                }
                std::thread::sleep(std::time::Duration::from_millis(5));
            }
            assert!(s.reviews.jobs.is_empty());
            assert_eq!(s.current_review(&s.prs[1]).is_none(), stale);
        }
        assert_eq!(s.recommendation(&s.prs[1]).0, Unknown);
        assert!(s.desk.data.jobs.is_empty());
    }
    // Run in a child test process so parallel tests never inherit the fixture PATH.
    #[test]
    fn offline_review_and_followup() {
        use std::{fs, os::unix::fs::PermissionsExt, process::Command};
        let test = "triage::tests::offline_review_and_followup";
        if std::env::var_os("MEAT_PROXY_REVIEW_FIXTURES").is_none() {
            let dir =
                std::env::temp_dir().join(format!("meat-proxy-review-{}", std::process::id()));
            fs::create_dir(&dir).unwrap();
            let script = |name: &str, body: &str| {
                let path = dir.join(name);
                fs::write(&path, format!("#!/bin/sh\nset -eu\n{body}\n")).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            };
            script(
                "gh",
                r#"case "$*" in
              *compare/*) printf '%s' '{"files":[{"filename":"app.rs","additions":1,"deletions":0,"patch":"@@ -0,0 +1 @@\n+retry()"}]}' ;;
              *contents/*) echo 'surrounding source' ;;
              *comments*) echo '[{"body":"keep the retry bound"}]' ;;
              *) exit 91 ;;
            esac"#,
            );
            for cli in ["codex", "claude"] {
                script(
                    cli,
                    r#"evidence=$(/bin/cat)
                for phrase in 'retry()' 'surrounding source' 'keep the retry bound' 'local decision'; do
                    echo "$evidence" | /usr/bin/grep -Fq "$phrase"
                done
                case "$evidence" in
                    *"Why retry?"*) echo 'The first request can time out.' ;;
                    *) echo '{"verdict":"concern","summary":"Duplicate request","findings":[{"path":"app.rs","line":1,"issue":"Duplicate","action":"Guard"}]}' ;;
                esac"#,
                );
            }
            let output = Command::new(std::env::current_exe().unwrap())
                .args(["--exact", test, "--nocapture"])
                .env_clear()
                .env("PATH", &dir)
                .env("HOME", &dir)
                .env("MEAT_PROXY_REVIEW_FIXTURES", &dir)
                .output()
                .unwrap();
            fs::remove_dir_all(&dir).unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            return;
        }
        let root =
            std::path::PathBuf::from(std::env::var_os("MEAT_PROXY_REVIEW_FIXTURES").unwrap());
        assert_eq!(std::env::var_os("PATH").unwrap(), root.as_os_str());
        for cmd in ["gh", "claude", "codex"] {
            assert!(root.join(cmd).is_file());
        }
        for provider in agent::Provider::ALL {
            let mut s = fixture();
            s.reviews = Runtime::default();
            s.preview = false;
            s.allow_os_side_effects = true;
            s.db.set(Database::open_in_memory().unwrap()).ok().unwrap();
            s.agent.provider = provider;
            let mut p = s.prs[1].clone();
            p.additions = 1;
            p.deletions = 0;
            p.files = vec!["app.rs".into()];
            s.prs = vec![p.clone()];
            s.desk.data.history.notes.push(Note {
                repo: p.repo.clone(),
                path: "app.rs".into(),
                source: p.url.clone(),
                text: "local decision".into(),
            });
            for q in [None, Some("Why retry?".into())] {
                s.enqueue(&p.id, q, false);
                assert!(s.busy_review(&p.id));
                for _ in 0..500 {
                    s.poll_reviews();
                    if !s.busy_review(&p.id) {
                        break;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(10));
                }
                assert!(!s.busy_review(&p.id));
                assert_eq!(
                    s.current_review(&p)
                        .unwrap()
                        .result
                        .as_ref()
                        .unwrap()
                        .verdict,
                    Verdict::Concern
                );
            }
            assert_eq!(s.history().used, 2);
            assert_eq!(
                s.current_review(&p).unwrap().answers[0].1,
                "The first request can time out."
            );
            assert!(s.desk.data.jobs.is_empty());
        }
    }
}
