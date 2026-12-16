//! Draft locally. GitHub owns submission and the final choice of review event.
use crate::*;
use rune_kit::TextArea;

pub(crate) fn draft(s: &App, p: &PullRequest) -> String {
    let Some(report) = s.current_review(p).and_then(|r| r.result.as_ref().ok()) else {
        return String::new();
    };
    report
        .findings
        .iter()
        .map(|f| {
            format!(
                "`{}:{}` — {} {}",
                f.path,
                f.line,
                f.issue.trim(),
                f.action.trim()
            )
        })
        .collect::<Vec<_>>()
        .join("\n\n")
}

fn available(s: &App, p: &PullRequest) -> bool {
    !p.head_oid.is_empty() && workflow::can_approve(p) && !s.stale_diff(p) && !s.is_approving(&p.id)
}

pub(super) fn button(s: &App, k: &Kit, p: &PullRequest) -> El {
    let id = p.id.clone();
    let open = s
        .reviews
        .drafting
        .as_ref()
        .is_some_and(|(active, _)| active == &id);
    Button::new("Request changes")
        .variant(if s.recommendation(p).0 == triage::Bucket::Needs {
            ButtonVariant::Neutral
        } else {
            ButtonVariant::Ghost
        })
        .control_size(ControlSize::Small)
        .help("Draft feedback here and submit it yourself on GitHub")
        .disabled(open || !available(s, p))
        .on_press(move |s: &mut App| {
            let Some(p) = s.prs.iter().find(|p| p.id == id && available(s, p)) else {
                return;
            };
            if let Some((other, _)) = &s.reviews.drafting
                && other != &id
                && !s.review_draft.text.trim().is_empty()
                && s.prs.iter().any(|p| &p.id == other)
            {
                s.status_banner = Some(Notice::info(
                    "A review draft is still open.",
                    format!("Finish or discard the draft on {other} first."),
                ));
                return;
            }
            s.review_draft = TextEdit::new(draft(s, p));
            s.reviews.drafting = Some((id.clone(), p.head_oid.clone()));
        })
        .build(k)
        .key(format!("request-changes-{}", p.id))
}

pub(super) fn editor(s: &App, k: &Kit, p: &PullRequest) -> Option<El> {
    let (active, head) = s.reviews.drafting.as_ref()?;
    if *active != p.id {
        return None;
    }
    let id = p.id.clone();
    let stale = head != &p.head_oid || !available(s, p);
    let instruction = if stale {
        "This draft is out of date. Check the current changes before starting a new review."
    } else {
        "Paste the draft into Review changes on GitHub and select Request changes."
    };
    let actions = row()
        .center_y()
        .gap(6.)
        .w_full()
        .child(
            text("Review draft")
                .font(k.ty.ui_medium)
                .color(k.c.text_base),
        )
        .child(el().grow(1.))
        .child(
            Button::new("Discard")
                .variant(ButtonVariant::Ghost)
                .control_size(ControlSize::Small)
                .on_press(|s: &mut App| {
                    s.reviews.drafting = None;
                    s.review_draft = TextEdit::new("");
                })
                .build(k)
                .key("discard-review-draft"),
        )
        .child(
            Button::new("Copy and open GitHub")
                .control_size(ControlSize::Small)
                .disabled(stale || s.review_draft.text.trim().is_empty())
                .on_press_tx(move |s: &mut App, tx: &mut Tx| {
                    let Some((active, head)) = &s.reviews.drafting else {
                        return;
                    };
                    let Some(pr) = s.prs.iter().find(|p| {
                        p.id == id && active == &id && p.head_oid == *head && available(s, p)
                    }) else {
                        return;
                    };
                    let body = s.review_draft.text.trim();
                    if body.is_empty() {
                        return;
                    }
                    tx.copy(body.to_owned());
                    notify::open_url_in_browser(
                        &format!("{}/files", pr.url.trim_end_matches('/')),
                        s.allow_os_side_effects && !s.preview,
                    );
                    s.status_banner = Some(Notice::info(
                        "Review draft copied.",
                        "Paste it into Review changes on GitHub to submit.",
                    ));
                    s.reviews.drafting = None;
                    s.review_draft = TextEdit::new("");
                })
                .build(k)
                .key("copy-review-draft"),
        );
    Some(
        col()
            .w_full()
            .gap(6.)
            .child(actions)
            .child(
                TextArea::new(&s.review_draft)
                    .label("Review draft")
                    .placeholder("What should change before you approve?")
                    .width(None)
                    .auto_grow(3, 8)
                    .wrap_anywhere()
                    .on_edit(|s: &mut App| &mut s.review_draft)
                    .build(k)
                    .key("review-draft"),
            )
            .child(
                text(instruction)
                    .font(k.ty.small)
                    .color(if stale {
                        k.c.warning.fg
                    } else {
                        k.c.text_muted
                    })
                    .wrap(),
            ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    fn draft_view(s: &App, cx: &mut Cx<App>) -> El {
        let k = Kit::neutral(cx.system_dark());
        let p = &s.prs[0];
        col()
            .w_full()
            .child(button(s, &k, p))
            .children(editor(s, &k, p))
    }
    fn fixture() -> App {
        let mut s = init();
        s.preview = true;
        s.allow_os_side_effects = false;
        SCENES
            .iter()
            .find(|(name, _)| *name == "decision")
            .unwrap()
            .1(&mut s);
        s
    }
    #[test]
    fn obsolete_feedback_stays_editable_but_cannot_be_handed_off() {
        let mut s = fixture();
        s.reviews.drafting = Some((s.prs[0].id.clone(), "old".into()));
        s.review_draft = TextEdit::new("For an earlier revision");
        let clipboard = rune::clipboard::memory();
        let mut rt = Runtime::new(s, draft_view, (560., 490.), Env::new(false, 1.));
        rt.use_clipboard(&clipboard);
        rt.frame(0.);
        if let Some((x, y)) = rt.find("copy-review-draft") {
            rt.pointer_down(x, y);
            rt.pointer_up(x, y);
            rt.frame(0.1);
        }
        assert!(clipboard.text().is_none());
        assert_eq!(rt.state.review_draft.text, "For an earlier revision");
        let (x, y) = rt.find("discard-review-draft").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.2);
        assert!(rt.state.reviews.drafting.is_none());
        assert!(rt.state.review_draft.text.is_empty());
    }
    #[test]
    fn feedback_handoff_only_copies_the_edited_text() {
        let s = fixture();
        let id = s.prs[0].id.clone();
        let clipboard = rune::clipboard::memory();
        let mut rt = Runtime::new(s, draft_view, (560., 490.), Env::new(true, 1.));
        rt.use_clipboard(&clipboard);
        rt.frame(0.);
        let (x, y) = rt.find(&format!("request-changes-{id}")).unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.1);
        assert!(
            rt.state
                .review_draft
                .text
                .contains("payments/authorize.py:142")
        );
        rt.update(|s, _| s.review_draft = TextEdit::new("Please reuse the key."));
        rt.frame(0.2);
        let (x, y) = rt.find("copy-review-draft").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.3);
        assert_eq!(&*clipboard.text().unwrap(), "Please reuse the key.");
        assert!(rt.state.reviews.drafting.is_none());
        assert!(rt.state.desk.data.jobs.is_empty());
    }
}
