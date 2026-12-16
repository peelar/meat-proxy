use super::review::{note, small};
use crate::*;
use changes::Filter;

pub(super) fn open_finding(s: &mut App, id: &str, path: &str, line: u32) {
    let Some(pr) = s.prs.iter().find(|p| p.id == id) else {
        return;
    };
    // Reuse a full comparison only when it was fetched for this exact revision.
    if !s.desk.viewer.as_ref().is_some_and(|v| {
        v.id == id
            && v.range.since.is_none()
            && v.range.valid(pr)
            && !matches!(v.result, Some(Err(_)))
    }) {
        s.open_diff(&pr.clone(), None);
    }
    if let Some(view) = s.desk.viewer.as_mut() {
        view.focus = Some((path.into(), line));
        view.filter = Filter::All;
        view.limit = 160;
    }
}

fn toggle_marks(s: &mut App, keys: &[String], mark: bool) {
    for key in keys {
        if mark {
            s.desk.data.marks.insert(key.clone());
        } else {
            s.desk.data.marks.remove(key);
        }
    }
    s.save_workflow();
}
fn discussion(s: &App, k: &Kit, p: &PullRequest, v: &changes::Viewer) -> El {
    let mut body = col().w_full().gap(6.);
    let Some(thread) = s.desk.discussion.as_ref().filter(|d| d.applies(p)) else {
        return body.child(note(
            k,
            if s.desk.comments.is_pending() {
                "Loading comments…"
            } else {
                "Open GitHub to see the discussion."
            },
        ));
    };
    let Ok(items) = &thread.result else {
        return body.child(note(
            k,
            "Could not load comments. Close and reopen Discussion to retry.",
        ));
    };
    let mut count = 0;
    for c in items
        .iter()
        .filter(|c| v.focus.as_ref().is_none_or(|(path, _)| *path == c.path))
    {
        count += 1;
        let mut line = row()
            .w_full()
            .center_y()
            .gap(6.)
            .child(col().grow(1.).min_w(0.).child(note(
                k,
                format!(
                    "@{}  ·  {}  ·  {}",
                    c.by,
                    c.path,
                    if c.revision == p.head_oid {
                        "Current revision"
                    } else {
                        "Earlier discussion"
                    }
                ),
            )));
        if c.url.starts_with("https://github.com/") {
            let url = c.url.clone();
            line = line.child(small(k, "Open thread", move |s| {
                notify::open_url_in_browser(&url, s.allow_os_side_effects && !s.preview)
            }));
        }
        if !c.path.is_empty() {
            line = line.child(super::review::remember(k, p, &c.path));
        }
        body = body.child(line).child(
            text(c.text.clone())
                .wrap()
                .font(k.ty.small)
                .color(k.c.text_base),
        );
    }
    if count == 0 {
        body = body.child(note(
            k,
            "No matching comments in the latest 12 review comments.",
        ));
    }
    body.max_h(215.).scroll(ScrollSpec {
        stick_bottom: false,
    })
}

pub(super) fn diff(s: &App, k: &Kit, p: &PullRequest, v: &changes::Viewer) -> El {
    let mut body = col().w_full().gap(5.).pb(6.);
    let id = p.id.clone();
    let title = row()
        .center_y()
        .w_full()
        .justify_between()
        .child(text("Changes").font(k.ty.ui_medium).color(k.c.text_base))
        .gap(10.)
        .child(
            col().grow(1.).min_w(0.).child(
                text(format!("{} → {}", p.head_ref, p.base_name))
                    .truncate()
                    .font(k.ty.mono)
                    .color(k.c.text_muted),
            ),
        )
        .children(v.range.valid(p).then(|| {
            small(
                k,
                if s.desk.show_comments {
                    "Hide discussion"
                } else {
                    "Discussion"
                },
                move |s| {
                    s.desk.show_comments ^= true;
                    if s.desk.show_comments
                        && !s.preview
                        && s.allow_os_side_effects
                        && let Some(pr) = s.prs.iter().find(|pr| pr.id == id).cloned()
                    {
                        s.desk.discussion = None;
                        s.desk.comments.request((), move |()| reviewer::Discussion {
                            result: reviewer::comments(&pr),
                            id: pr.id,
                            head: pr.head_oid,
                        });
                    }
                },
            )
            .key("show-discussion")
        }))
        .child(small(k, "Close", |s| s.desk.viewer = None).key("close-changes"));
    body = body.child(title);
    if !v.range.valid(p) {
        return body.child(note(
            k,
            "Revision changed. Reopen the diff to review the latest code.",
        ));
    }
    if s.desk.show_comments {
        body = body.child(discussion(s, k, p, v));
    }
    let d = match &v.result {
        None => return body.child(note(k, "Loading changes…")),
        Some(Err(e)) => return body.child(note(k, e.clone())),
        Some(Ok(d)) => d,
    };
    let target = v
        .focus
        .as_ref()
        .and_then(|(path, line)| d.locate(path, *line));
    if let Some((path, line)) = &v.focus {
        let label = if target.is_some() {
            format!("Finding · {path}:{line}")
        } else {
            format!("{path}:{line} is outside the available patch. Showing all files.")
        };
        body = body.child(
            row()
                .w_full()
                .center_y()
                .gap(8.)
                .child(col().grow(1.).min_w(0.).child(note(k, label)))
                .child(
                    small(k, "All files", |s| {
                        if let Some(v) = s.desk.viewer.as_mut() {
                            v.focus = None;
                            v.limit = 160;
                        }
                    })
                    .key("changes-all-files"),
                ),
        );
    } else {
        let mut tabs = row().center_y().gap(4.);
        for (mode, label) in [
            (Filter::All, "All"),
            (Filter::Unreviewed, "Unreviewed"),
            (Filter::Reviewed, "Reviewed"),
        ] {
            let button = small(k, label, move |s| {
                if let Some(v) = s.desk.viewer.as_mut() {
                    v.filter = mode;
                    v.limit = 160;
                }
            })
            .key(format!("changes-{label}"));
            tabs = tabs.child(if mode == v.filter {
                button.fill(k.c.layer_02)
            } else {
                button
            });
        }
        body = body.child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(note(k, d.title.clone()))
                .child(tabs),
        );
    }
    let mut list = col()
        .key(format!("diff-list-{}-{:?}", v.id, v.focus))
        .w_full()
        .gap(4.)
        .max_h(430.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let marked = |h: &changes::Hunk| s.desk.data.marks.contains(&h.key);
    let mut total = 0;
    let mut visible = 0;
    for file in &d.files {
        if target.is_some() && v.focus.as_ref().is_some_and(|(path, _)| *path != file.path) {
            continue;
        }
        let shown: Vec<_> = file
            .hunks
            .iter()
            .filter(|h| target.is_none_or(|(cited, _)| h.key == cited.key))
            .filter(|h| match v.filter {
                Filter::All => true,
                Filter::Reviewed => marked(h),
                Filter::Unreviewed => !marked(h),
            })
            .collect();
        if shown.is_empty() && (!file.incomplete || v.filter == Filter::Reviewed) {
            continue;
        }
        visible += 1;
        let mut header = row().center_y().w_full().justify_between().child(
            col().grow(1.).min_w(0.).child(
                text(file.path.clone())
                    .wrap()
                    .font(k.ty.mono)
                    .color(k.c.text_base),
            ),
        );
        header = header.child(super::review::remember(k, p, &file.path));
        if !file.incomplete && target.is_none() {
            let all = file.hunks.iter().all(marked);
            let keys: Vec<_> = file.hunks.iter().map(|h| h.key.clone()).collect();
            header = header.child(
                small(
                    k,
                    if all {
                        "Unmark file"
                    } else {
                        "Mark file reviewed"
                    },
                    move |s| toggle_marks(s, &keys, !all),
                )
                .key(format!("mark-file-{}", file.path)),
            );
        }
        if target.is_none() {
            list = list.child(header);
        }
        for n in s.history().related(p).filter(|n| n.path == file.path) {
            let url = n.source.clone();
            list = list.child(
                row()
                    .w_full()
                    .center_y()
                    .gap(6.)
                    .child(
                        col()
                            .min_w(0.)
                            .grow(1.)
                            .child(note(k, format!("Saved note · {}", n.text))),
                    )
                    .child(small(k, "Source", move |s| {
                        notify::open_url_in_browser(&url, s.allow_os_side_effects)
                    })),
            );
        }
        if file.incomplete {
            list = list.child(note(
                k,
                "Patch missing or partial. Check this file on GitHub.",
            ))
        }
        for h in shown {
            let is_marked = marked(h);
            let key = h.key.clone();
            let mut lines = h.patch.lines();
            let title = lines.next().unwrap_or_default();
            let start = target.map_or(0, |(_, n)| n.saturating_sub(6));
            let complete = !file.incomplete
                && start == 0
                && lines
                    .clone()
                    .take(v.limit.saturating_sub(total) + 1)
                    .count()
                    <= v.limit.saturating_sub(total);
            if total < v.limit {
                list = list.child(
                    row()
                        .w_full()
                        .center_y()
                        .justify_between()
                        .fill(k.c.layer_02)
                        .px(6.)
                        .child(
                            col().grow(1.).min_w(0.).child(
                                text(title).font(k.ty.mono).truncate().color(k.c.text_muted),
                            ),
                        )
                        .children(complete.then(|| {
                            small(
                                k,
                                if is_marked {
                                    "Reviewed ✓"
                                } else {
                                    "Mark reviewed"
                                },
                                move |s| toggle_marks(s, std::slice::from_ref(&key), !is_marked),
                            )
                            .key(format!("mark-hunk-{}", h.key))
                        })),
                );
            }
            if start > 0 {
                list = list.child(note(
                    k,
                    "Earlier lines hidden. Choose All files for the full hunk.",
                ));
            }
            for (offset, line) in lines.enumerate().skip(start) {
                total += 1;
                if total > v.limit {
                    continue;
                }
                let color = match line.as_bytes().first() {
                    Some(b'+') => mint(k),
                    Some(b'-') => k.c.danger.fg,
                    _ => k.c.text_base,
                };
                let mut code = col()
                    .w_full()
                    .px(7.)
                    .py(1.)
                    .child(text(line).wrap().font(k.ty.mono).color(color));
                if target.is_some_and(|(_, n)| n == offset) {
                    code = code.fill(k.c.warning.fg.alpha(0.16))
                } else if line.starts_with(['+', '-']) {
                    code = code.fill(color.alpha(0.08))
                }
                list = list.child(code);
            }
        }
        if total >= v.limit {
            break;
        }
    }
    if visible == 0 {
        list = list.child(note(k, "No changes in this view."))
    }
    if total >= v.limit {
        list = list.child(small(k, "Show more lines", |s| {
            if let Some(v) = s.desk.viewer.as_mut() {
                v.limit += 160
            }
        }));
    }
    if d.limited {
        list = list.child(note(
            k,
            "GitHub limits comparisons to 300 files. Check the full PR on GitHub.",
        ))
    }
    body.child(list)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::{Env, Runtime};
    #[test]
    fn a_finding_reuses_a_current_full_patch_and_can_return_to_all_files() {
        let mut s = init();
        s.preview = true;
        SCENES
            .iter()
            .find(|(name, _)| *name == "review-round")
            .unwrap()
            .1(&mut s);
        let id = s.prs[0].id.clone();
        let v = s.desk.viewer.as_mut().unwrap();
        v.range.since = None;
        v.filter = Filter::Reviewed;
        open_finding(&mut s, &id, "metal/layer.rs", 25);
        let v = s.desk.viewer.as_ref().unwrap();
        assert!(v.result.as_ref().unwrap().is_ok());
        assert_eq!(v.focus, Some(("metal/layer.rs".into(), 25)));
        assert!(v.filter == Filter::All);
        let mut rt = Runtime::new(s, view, (920., 1050.), Env::new(true, 2.));
        rt.frame(0.);
        assert!(rt.find("mark-file-metal/layer.rs").is_none());
        let (x, y) = rt.find("changes-all-files").unwrap();
        rt.pointer_down(x, y);
        rt.pointer_up(x, y);
        rt.frame(0.016);
        assert!(rt.state.desk.viewer.as_ref().unwrap().focus.is_none());
        assert!(rt.find("mark-file-metal/layer.rs").is_some());
        rt.state.prs[0].head_oid = "different".into();
        open_finding(&mut rt.state, &id, "metal/layer.rs", 25);
        let v = rt.state.desk.viewer.as_ref().unwrap();
        assert_eq!(v.range.head, "different");
        assert!(v.result.as_ref().unwrap().is_err());
    }
}
