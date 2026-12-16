//! The Settings and Repositories sheets.

use crate::*;

/// The titles of the Settings sections.
pub(crate) const SECTION_TITLE: TextStyle = TextStyle::new(17.0, 650.0).lh(24.0);

/// A switch for one choice about which pull requests the sync brings in.
pub(crate) fn sync_option_row(
    k: &Kit,
    label: &'static str,
    on: bool,
    key: &'static str,
    field: fn(&mut github::SyncOptions) -> &mut bool,
) -> El {
    setup_row(
        k,
        label,
        Switch::new(on)
            .label(label)
            .hide_label()
            .on_toggle(move |s: &mut App| {
                let flag = field(&mut s.sync_options);
                *flag = !*flag;
                let value = *flag;
                s.save_flag(key, value);
                s.trigger_sync();
            })
            .build(k)
            .key(format!("option-{key}")),
    )
}

/// Settings › Fix with an agent: Copy prompt becomes Fix, which runs the prompt in a detached
/// Claude Code or Codex session.
fn agent_section(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let on = s.agent.enabled;
    col()
        .w_full()
        .gap(10.0)
        .child(text("Fix with an agent").font(SECTION_TITLE).color(c.text_base))
        .child(
            text("Instead of copying a prompt, a Fix button runs it for you: Meat Proxy clones the repository, checks the pull request out and starts the agent there, unattended and without asking for permissions. It says when the agent pushed, or didn't.")
                .wrap()
                .font(k.ty.small)
                .color(c.text_faint),
        )
        .child(setup_row(
            k,
            "Run agents from the Fix button",
            Switch::new(on)
                .label("Run agents from the Fix button")
                .hide_label()
                .on_toggle(|s: &mut App| s.toggle_agent())
                .build(k)
                .key("option-agent-enabled"),
        ))
        .child(setup_row(
            k,
            "Agent",
            SegmentedControl::new(
                &agent::Provider::ALL.map(|p| p.label()),
                Some(s.agent.provider.index()),
            )
            .label("Agent")
            .width(Some(220.0))
            .on_pick(|s: &mut App, idx, _| {
                s.pick_agent_provider(agent::Provider::ALL[idx.min(1)]);
            })
            .build(k)
            .key("option-agent-provider"),
        ))
        .child(setup_row(
            k,
            "Model",
            model_select(s, k, layer),
        ))
}

/// The agent's model: its default, or one of the models it offers.
fn model_select(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let provider = s.agent.provider;
    let mut options = vec![agent::DEFAULT_MODEL.to_owned()];
    options.extend(agent::models(provider).into_iter().map(|(_, name)| name));
    // A model saved by an earlier version, or by the other agent, still shows.
    let current = agent::model_name(provider, &s.agent.model);
    if !options.contains(&current) {
        options.push(current.clone());
    }
    Select::new("option-agent-model", &options)
        .label("Agent model")
        .appearance(SelectAppearance::Field)
        .width(220.0)
        .current(Some(&current))
        .open(s.agent_model_open)
        .on_toggle(|s: &mut App| s.agent_model_open = !s.agent_model_open)
        .on_close(|s: &mut App| s.agent_model_open = false)
        .on_choose(|s: &mut App, choice: &str, _: &mut Tx| s.pick_agent_model(choice))
        .build(k, layer)
}

/// Settings › Autonomous: two switches, by who an action reaches. What each does stays out of
/// sight; the notification after each action says it.
pub(crate) fn autonomy_section(s: &App, k: &Kit) -> El {
    let switch = |label: &'static str, on: bool, branches: bool, key: &'static str| {
        setup_row(
            k,
            label,
            Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle(move |s: &mut App| s.toggle_autonomy(branches))
                .build(k)
                .key(key),
        )
    };
    col()
        .w_full()
        .gap(10.0)
        .child(text("Autonomous").font(SECTION_TITLE).color(k.c.text_base))
        .child(
            text("Let Meat Proxy act on GitHub for you, on your own pull requests only, so they keep moving without you. Each switch below turns one action on, and you get a notification every time it acts.")
                .wrap()
                .font(k.ty.small)
                .color(k.c.text_faint),
        )
        .child(switch(
            "Update branches and auto-merge",
            s.autonomy_branches,
            true,
            "option-autonomy-branches",
        ))
        .child(switch(
            "Re-request reviews after I push",
            s.autonomy_reviewers,
            false,
            "option-autonomy-reviewers",
        ))
}

pub(crate) fn settings_content(s: &App, k: &Kit, layer: &mut Vec<El>) -> El {
    let c = &k.c;
    let open_idx = match s.open_stale_hours {
        24 => 0,
        48 => 1,
        72 => 2,
        _ => 3,
    };
    let draft_idx = match s.draft_stale_hours {
        48 => 0,
        72 => 1,
        120 => 2,
        _ => 3,
    };

    let notifications_row = setup_row(
        k,
        "Show notifications",
        row().center_y().gap(10.0).child(
            Switch::new(s.native_notifications)
                .label("Show notifications")
                .hide_label()
                .on_toggle(|s: &mut App| {
                    s.native_notifications = !s.native_notifications;
                    if s.native_notifications {
                        s.send_welcome_notification();
                    }
                    s.save_flag("native_notifications", s.native_notifications);
                    s.next_fast_poll_at = 0.0;
                })
                .build(k),
        ),
    );

    let thresholds_section = col()
        .w_full()
        .gap(10.0)
        .child(text("Notifications").font(SECTION_TITLE).color(c.text_base))
        .child(notifications_row)
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("Nudge my open PRs if unreviewed after")
                        .font(k.ty.body)
                        .color(c.text_muted),
                )
                .child(
                    SegmentedControl::new(&["1d", "2d", "3d", "5d"], Some(open_idx))
                        .label("Open PR Stale")
                        .width(Some(200.0))
                        .on_pick(|s: &mut App, idx, _| {
                            s.open_stale_hours = match idx {
                                0 => 24,
                                1 => 48,
                                2 => 72,
                                _ => 120,
                            };
                            s.persist_thresholds();
                        })
                        .build(k)
                        .key("open-threshold-seg"),
                ),
        )
        .child(
            row()
                .w_full()
                .center_y()
                .justify_between()
                .child(
                    text("Nudge my draft PRs if untouched after")
                        .font(k.ty.body)
                        .color(c.text_muted),
                )
                .child(
                    SegmentedControl::new(&["2d", "3d", "5d", "7d"], Some(draft_idx))
                        .label("Draft PR Stale")
                        .width(Some(200.0))
                        .on_pick(|s: &mut App, idx, _| {
                            s.draft_stale_hours = match idx {
                                0 => 48,
                                1 => 72,
                                2 => 120,
                                _ => 168,
                            };
                            s.persist_thresholds();
                        })
                        .build(k)
                        .key("draft-threshold-seg"),
                ),
        );
    let ai_field = |label: &'static str, input: El| setup_row(k, label, input);
    let ai_section = col()
        .w_full()
        .gap(10.0)
        .child(text("AI").font(SECTION_TITLE).color(c.text_base))
        .child(
            text("When on, the description and changed file paths of every PR that asks for your review, private repositories included, are sent to the model at this URL. Off, only rules sort.")
                .wrap()
                .font(k.ty.small)
                .color(c.text_faint),
        )
        .child(setup_row(
            k,
            "Use AI sorting",
            Switch::new(s.ai.enabled)
                .label("Use AI sorting")
                .hide_label()
                .on_toggle(|s: &mut App| s.toggle_ai())
                .build(k)
                .key("option-ai-enabled"),
        ))
        .child(ai_field(
            "API URL",
            TextInput::new(&s.ai.url)
                .label("AI API URL")
                .disabled(!s.ai.enabled)
                .placeholder("https://openrouter.ai/api/alpha/decisions")
                .width(Some(360.0))
                .on_edit(|s: &mut App| &mut s.ai.url)
                .build(k)
                .key("option-ai-url"),
        ))
        .child(ai_field(
            "Model",
            TextInput::new(&s.ai.model)
                .label("AI model")
                .disabled(!s.ai.enabled)
                .placeholder("typesafe/jev-1.13")
                .width(Some(360.0))
                .on_edit(|s: &mut App| &mut s.ai.model)
                .build(k)
                .key("option-ai-model"),
        ))
        .child(ai_field(
            "API key",
            TextInput::new(&s.ai.key)
                .label("AI API key")
                .disabled(!s.ai.enabled)
                .placeholder("sk-…")
                .secure()
                .width(Some(360.0))
                .on_edit(|s: &mut App| &mut s.ai.key)
                .build(k)
                .key("option-ai-key"),
        ));

    let doc = col()
        .key("settings-column")
        .w_full()
        .max_w(740.0)
        .pb(16.0)
        .gap(12.0)
        .child(panel(k).child(default_filter_row(s, k)))
        .child(
            panel(k)
                .child(text("Pull Requests").font(SECTION_TITLE).color(c.text_base))
                .child(setup_row(
                    k,
                    "Show team review requests in the Inbox",
                    Switch::new(s.show_team_reviews)
                        .label("Show team review requests in the Inbox")
                        .hide_label()
                        .on_toggle(|s: &mut App| s.toggle_show_team_reviews())
                        .build(k)
                        .key("option-show-team-reviews"),
                ))
                .child(setup_row(
                    k,
                    "Show my drafts in the Inbox",
                    Switch::new(s.show_my_drafts)
                        .label("Show my drafts in the Inbox")
                        .hide_label()
                        .on_toggle(|s: &mut App| s.toggle_show_my_drafts())
                        .build(k)
                        .key("option-show-my-drafts"),
                ))
                .child(setup_row(
                    k,
                    "Show outside contributors in the Inbox",
                    Switch::new(!s.hide_external)
                        .label("Show outside contributors in the Inbox")
                        .hide_label()
                        .on_toggle(|s: &mut App| s.toggle_hide_external())
                        .build(k)
                        .key("option-hide-external"),
                ))
                .child(sync_option_row(
                    k,
                    "Show archived repositories",
                    !s.sync_options.hide_archived,
                    "hide_archived",
                    |o| &mut o.hide_archived,
                ))
                .child(setup_row(
                    k,
                    "Show PRs opened in the last",
                    row()
                        .center_y()
                        .gap(8.0)
                        .child(
                            text("days · 0 = no limit")
                                .font(k.ty.small)
                                .color(c.text_faint),
                        )
                        .child(
                            TextInput::new(&s.max_age_input)
                                .label("Show PRs opened in the last (days)")
                                .width(Some(64.0))
                                .on_edit(|s: &mut App| &mut s.max_age_input)
                                .build(k)
                                .key("option-max-age-days"),
                        ),
                )),
        )
        .child(panel(k).child(agent_section(s, k, layer)))
        .child(panel(k).child(review_settings(s, k)))
        .child(panel(k).child(autonomy_section(s, k)))
        .child(panel(k).child(pace_section(s, k)))
        .children(s.ai.feature.then(|| panel(k).child(ai_section)))
        .child(panel(k).child(thresholds_section));

    col()
        .key("settings-viewport")
        .w_full()
        .grow(1.0)
        .min_h(0.0)
        .px(16.0)
        .child(doc)
        .scroll(ScrollSpec {
            stick_bottom: false,
        })
}

/// The release this app was built as. A packaged app carries it in its Info.plist (the release tag,
/// which can be ahead of Cargo.toml); a `cargo run` build says so.
pub(crate) fn app_version() -> String {
    let from_bundle = std::env::current_exe().ok().and_then(|exe| {
        let plist = std::fs::read_to_string(exe.parent()?.parent()?.join("Info.plist")).ok()?;
        let after = plist
            .split("<key>CFBundleShortVersionString</key>")
            .nth(1)?;
        let value = after.split("<string>").nth(1)?.split("</string>").next()?;
        Some(value.trim().to_owned())
    });
    from_bundle.unwrap_or_else(|| format!("{} (dev build)", env!("CARGO_PKG_VERSION")))
}

pub(crate) fn settings_modal(s: &App, k: &Kit) -> El {
    let close = rune_kit::IconButton::new(k.glyph.close)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .label("Close settings")
        .help("Close (Esc)")
        .on_press(|s: &mut App| s.settings_open = false)
        .build(k)
        .key("close-settings");
    // Open dropdowns, drawn above the dialog.
    let mut layer = Vec::new();
    let dialog = col()
        .key("settings-dialog")
        .role("dialog")
        .label("Settings")
        .w_full()
        .max_w(740.0)
        .h_full()
        .max_h(550.0)
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_base)
        // The border is drawn under the content: inset it, or scrolled cards paint over it.
        .padding(1.0)
        .child(
            row()
                .w_full()
                .padding(16.0)
                .center_y()
                .justify_between()
                .child(
                    row()
                        .center_y()
                        .gap(10.0)
                        .child(
                            text("Settings")
                                .font(TextStyle::new(22.0, 650.0).lh(28.0))
                                .color(k.c.text_base),
                        )
                        .child(
                            // The same line height as the title, so both centre on one line.
                            text(format!("v{}", app_version()))
                                .font(TextStyle::new(11.0, 450.0).lh(28.0))
                                .color(k.c.text_faint)
                                .key("app-version"),
                        ),
                )
                .child(close),
        )
        .child(settings_content(s, k, &mut layer))
        .modal(true, |s: &mut App| s.settings_open = false)
        .modal_click_outside(true);
    el().key("settings-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(24.0)
        .backdrop_blur(SETTINGS_BACKDROP_BLUR)
        .fill(k.c.scrim)
        .center()
        .child(dialog)
        .children(layer)
}

/// How far the Inbox blurs behind the Settings dialog.
const SETTINGS_BACKDROP_BLUR: f32 = 12.0;

pub(crate) fn repositories_modal(s: &App, k: &Kit) -> El {
    let close = rune_kit::IconButton::new(k.glyph.close)
        .variant(rune_kit::IconButtonVariant::Ghost)
        .label("Close")
        .help("Close (Esc)")
        .on_press(|s: &mut App| s.add_repo_open = false)
        .build(k)
        .key("close-add-repo");
    let dialog = col()
        .key("add-repo-dialog")
        .role("dialog")
        .label("Add repositories")
        .w_full()
        .max_w(560.0)
        .h_full()
        .max_h(560.0)
        .min_h(0.0)
        .radius(12.0)
        .clip_rounded(12.0)
        .fill(k.c.bg_base)
        .border(1.0, k.c.border_base)
        // The border is drawn under the content: inset it, or scrolled cards paint over it.
        .padding(1.0)
        .child(
            row()
                .w_full()
                .padding(16.0)
                .center_y()
                .justify_between()
                .child(
                    text("Add repositories")
                        .font(TextStyle::new(22.0, 650.0))
                        .color(k.c.text_base),
                )
                .child(close),
        )
        .child(
            col()
                .w_full()
                .px(16.0)
                .pb(16.0)
                .grow(1.0)
                .min_h(0.0)
                .scroll(ScrollSpec {
                    stick_bottom: false,
                })
                .child(add_repository_panel(s, k, false)),
        )
        .modal(true, |s: &mut App| s.add_repo_open = false)
        .modal_click_outside(true);
    el().key("add-repo-overlay")
        .absolute(0.0, 0.0)
        .w_full()
        .h_full()
        .padding(24.0)
        .fill(k.c.scrim)
        .center()
        .child(dialog)
}

fn review_settings(s: &App, k: &Kit) -> El {
    let cfg = &s.history().settings;
    let switch = |label: &'static str, on: bool, field: fn(&mut triage::Settings) -> &mut bool| {
        setup_row(
            k,
            label,
            Switch::new(on)
                .label(label)
                .hide_label()
                .on_toggle(move |s: &mut App| {
                    *field(&mut s.desk.data.history.settings) ^= true;
                    let patch = s.history().settings.patch;
                    if let Some(cfg) = s.ai.config.as_mut()
                        && cfg.include_patch != patch
                    {
                        s.ai.stop.store(true, std::sync::atomic::Ordering::Relaxed);
                        cfg.include_patch = patch;
                        s.queue_judgments();
                    }
                    if s.save_workflow() {
                        s.plan_reviews()
                    }
                })
                .build(k)
                .key(label),
        )
    };
    let field = |label: &'static str, value: &TextEdit, edit: fn(&mut App) -> &mut TextEdit| {
        setup_row(
            k,
            label,
            TextInput::new(value)
                .width(Some(300.))
                .label(label)
                .on_edit(edit)
                .build(k)
                .key(label),
        )
    };
    col().w_full().gap(10.)
        .child(text("Review triage").font(SECTION_TITLE).color(k.c.text_base))
        .child(text("AI sorting can send small public patches to the configured scoring API. Deep reviews use the selected agent above, independently of Fix. They share the diff, nearby code, feedback and saved notes with that provider. Reviews never post on GitHub.").wrap().font(k.ty.small).color(k.c.text_muted))
        .child(switch("Include public patches in AI sorting",cfg.patch,|c|&mut c.patch))
        .child(switch("Investigate requests assigned to me",cfg.automatic,|c|&mut c.automatic))
        .child(switch("Investigate my own PRs",cfg.mine,|c|&mut c.mine))
        .child(switch("Allow deep reviews of private repositories",cfg.private,|c|&mut c.private))
        .child(switch("Also investigate routine changes",cfg.thorough,|c|&mut c.thorough))
        .child(switch("Run two reviews at once",cfg.parallel,|c|&mut c.parallel))
        .child(field("Always inspect paths (comma-separated)",&s.review_paths,|s|&mut s.review_paths))
        .child(field("Reviewer instructions",&s.review_instructions,|s|&mut s.review_instructions))
        .child(field("Daily agent calls including questions",&s.review_limit,|s|&mut s.review_limit))
        .child(Button::new("Save review preferences").on_press(|s:&mut App|{
            let Ok(limit @ 1..=100)=s.review_limit.text.trim().parse::<usize>()else{
                s.status_banner=Some(Notice::error("Invalid daily limit.","Choose a number from 1 to 100."));return
            };
            let cfg=&mut s.desk.data.history.settings;
            cfg.limit=limit;
            cfg.instructions=s.review_instructions.text.trim().into();
            cfg.paths=s.review_paths.text.trim().into();
            if s.save_workflow(){s.plan_reviews()}
        }).build(k))
}
