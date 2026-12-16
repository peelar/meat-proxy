//! What happens between frames: workers landing, timers, notifications and animations.

use crate::*;

pub(crate) fn setup(s: &mut App, waker: rune::Waker) {
    let decoder = std::sync::Arc::new(rune::ImageCache::new(waker.clone()));
    let logo = decoder.load(&include_bytes!("../assets/logo.png")[..]);
    s.intro_art = vec![
        decoder.load(&include_bytes!("../assets/onboarding/button-base.png")[..]),
        decoder.load(&include_bytes!("../assets/onboarding/button-top.png")[..]),
        decoder.load(&include_bytes!("../assets/onboarding/finger.png")[..]),
    ];
    s.avatars.setup(decoder, waker.clone());
    if s.preview {
        let _ = logo.wait();
        for art in &s.intro_art {
            let _ = art.wait();
        }
    }
    s.logo = Some(logo);
    if s.preview {
        s.avatars.load_preview(&s.prs);
    }
    if s.preview {
        return;
    }
    if s.allow_os_side_effects {
        rune_mac::notify::on_click(|click| {
            if let Some(url) = click
                .get("url")
                .filter(|url| url.starts_with("https://github.com/"))
            {
                notify::open_url_in_browser(url, true);
            }
        });
    }
    s.desk.diff.set_waker(waker.clone());
    s.desk.comments.set_waker(waker.clone());
    s.boot_worker.set_waker(waker.clone());
    s.sync_worker.set_waker(waker.clone());
    s.ai.worker.set_waker(waker.clone());
    if s.ai.feature && !s.preview && s.allow_os_side_effects {
        let raw = judge::JudgeConfig::load_raw();
        s.ai.config = raw.clone().filter(judge::JudgeConfig::usable);
        let shown = raw.unwrap_or_else(judge::JudgeConfig::starting_point);
        s.set_ai_fields(shown.address(), &shown.model, &shown.api_key);
    }
    s.auth_worker.set_waker(waker.clone());
    s.fast_notif_worker.set_waker(waker.clone());
    s.discovery_worker.set_waker(waker.clone());
    s.verify_worker.set_waker(waker.clone());
    s.waker = Some(waker.clone());
    s.resolve_worker.set_waker(waker.clone());
    s.unblock_worker.set_waker(waker.clone());
    s.autonomy_worker.set_waker(waker.clone());
    s.agent_worker.set_waker(waker.clone());
    s.update.worker.set_waker(waker.clone());
    s.merge_worker.set_waker(waker);
    s.boot_worker.request((), |()| {
        Database::open_default().and_then(|db| db.load_snapshot())
    });
}

/// Records the events that are new and, unless `quiet`, shows each as a notification. Returns the
/// pull requests the new ones are about.
pub(crate) fn deliver_events(
    s: &mut App,
    events: Vec<NotificationEvent>,
    quiet: bool,
) -> Vec<String> {
    if !s.onboarded || !s.native_notifications || !s.allow_os_side_effects || events.is_empty() {
        return Vec::new();
    }
    let Some(db) = s.db() else {
        return Vec::new();
    };
    // Saving an event first is what makes it new: one already saved was shown before.
    let new: Vec<NotificationEvent> = events
        .into_iter()
        .filter(|e| {
            !s.prs
                .iter()
                .any(|p| p.url == e.pr_url && s.desk.data.done.contains_key(&p.id))
        })
        .filter(|event| db.insert_notification(event).unwrap_or(false))
        .collect();
    let mut delivered = Vec::new();
    if !quiet {
        for event in stacks::consolidate(&s.prs, &new) {
            notify::dispatch_system_notification(&event, true);
        }
    }
    for event in new {
        delivered.push(event.pr_url.clone());
        s.notifications.insert(0, event);
    }
    delivered
}

pub(crate) fn poll(s: &mut App, clock: f64, tx: &mut Tx) -> bool {
    if s.preview {
        return false;
    }
    let mut changed = false;
    if let Some((id, range, result)) = s.desk.diff.take()
        && let Some(viewer) = s.desk.viewer.as_mut()
        && viewer.id == id
        && viewer.range == range
    {
        viewer.result = Some(result);
        changed = true;
    }
    if let Some(thread) = s.desk.comments.take()
        && s.desk
            .viewer
            .as_ref()
            .is_some_and(|v| v.id == thread.id && v.range.head == thread.head)
    {
        s.desk.discussion = Some(thread);
        changed = true;
    }
    changed |= apply_typed(s, tx);
    changed |= on_boot(s);
    changed |= on_setup(s, tx);
    changed |= on_sync(s, clock);
    changed |= tick_intro(s, tx);
    changed |= on_judgments(s);
    changed |= s.poll_reviews();
    on_notifications(s, clock);
    run_timers(s, clock);
    changed |= on_update(s, clock);
    changed |= on_autonomy(s);
    changed |= on_actions(s);
    changed |= tick_buttons(s, tx);
    let label = s.sync_label();
    if label != s.sync_label_shown {
        s.sync_label_shown = label;
        changed = true;
    }
    if s.onboarded {
        // Wake each second at most, so "Synced 12s ago" keeps counting.
        tx.wake_after(std::time::Duration::from_secs_f64(
            (s.next_fast_poll_at.min(s.next_full_sync_at) - clock).clamp(0.01, 1.0),
        ));
    }

    if s.page == Page::Inbox {
        changed |= s.avatars.poll(&s.prs);
    }
    changed
}

/// Applies what was typed in Settings once the typing has paused.
fn apply_typed(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    let typed = [&s.max_age_input, &s.ai.url, &s.ai.model, &s.ai.key]
        .map(|field| field.text.as_str())
        .join("\u{1f}");
    if s.typed.as_ref().is_none_or(|(seen, _)| *seen != typed) {
        s.typed = Some((typed, std::time::Instant::now()));
        tx.wake_after(TYPING_SETTLES);
    } else if s
        .typed
        .as_ref()
        .is_some_and(|(_, at)| at.elapsed() >= TYPING_SETTLES)
    {
        // The age limit applies once it parses as a number.
        if let Ok(days) = s.max_age_input.text.trim().parse::<u32>()
            && days != s.sync_options.max_age_days
        {
            s.set_max_age_days(days);
            changed = true;
        }
        changed |= s.apply_ai_fields();
    }
    changed
}

/// The saved data, read at launch.
fn on_boot(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(snapshot) = s.boot_worker.take() {
        s.loading = false;
        match snapshot {
            Ok(snap) => s.apply_snapshot(snap),
            Err(error) => {
                s.boot_failed = true;
                s.status_banner = Some(Notice::error(
                    "Could not read saved settings, so nothing will be saved over them. Quit and open Meat Proxy again.",
                    error.to_string(),
                ));
            }
        }
        if !s.onboarded {
            s.intro = Some(std::time::Instant::now());
        }
        // Setup can't be finished over unreadable data, so there is nothing to fetch for.
        if !s.boot_failed {
            s.trigger_sync();
            s.trigger_discovery();
        }
        changed = true;
    }
    changed
}

/// Setup's workers: repositories found, one added by name, and signing in.
fn on_setup(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(result) = s.discovery_worker.take() {
        match result {
            Ok(found) => {
                for repo in &mut s.repos {
                    if let Some(hit) = found.repos.iter().find(|r| r.name == repo.name) {
                        repo.activity = hit.activity();
                    }
                }
                if s.organization.text.trim().is_empty() && found.organizations.len() == 1 {
                    s.organization = TextEdit::new(&found.organizations[0]);
                }
                s.discovery = Some(found);
                if s.onboarded {
                    s.persist_repos_now();
                }
            }
            Err(error) => s.discovery_error = Some(error),
        }
        changed = true;
    }

    if let Some(result) = s.verify_worker.take() {
        match result {
            Ok(name) => {
                s.new_repo = TextEdit::new("");
                s.add_repo(&name);
            }
            Err(error) => s.status_banner = Some(Notice::error(error, "")),
        }
        changed = true;
    }

    if let Some(result) = s.auth_worker.take() {
        match result {
            Ok(()) => {
                s.status_banner = None;
                s.trigger_sync();
            }
            Err(error) => s.status_banner = Some(Notice::error("Could not sign in.", error)),
        }
        changed = true;
    } else if s.auth_worker.is_pending() {
        // Show what gh prints while it waits for the browser.
        tx.wake_after(std::time::Duration::from_millis(150));
        let printed = s.auth_lines.lock().map_or(0, |lines| lines.len());
        changed |= printed != std::mem::replace(&mut s.auth_lines_shown, printed);
    }
    changed
}

/// A sync landed: the new lists, what they notify, and what is saved.
fn on_sync(s: &mut App, clock: f64) -> bool {
    let mut changed = false;
    if let Some(result) = s.sync_worker.take() {
        match result {
            Ok(mut out) => {
                if !out.failed_rules.is_empty() {
                    s.status_banner = Some(Notice::error(
                        "Some rules did not sync.",
                        out.failed_rules.join("\n"),
                    ));
                }
                out.prs.retain(|pr| !s.is_removed(&pr.repo));
                if profile::hide_private() {
                    s.private_repos.extend(
                        out.prs
                            .iter()
                            .filter(|pr| pr.private_repo)
                            .map(|pr| pr.repo.clone()),
                    );
                    out.prs.retain(|pr| !pr.private_repo);
                    let hidden = &s.private_repos;
                    s.repos.retain(|r| !hidden.contains(&r.name));
                }
                for pr in &mut out.prs {
                    if let Some(previous) = s.prs.iter().find(|p| p.id == pr.id) {
                        pr.snoozed_until_hour = previous.snoozed_until_hour;
                    }
                }
                let events = notify::evaluate_inbox_notifications(
                    &s.prs,
                    &out.prs,
                    &s.notifications,
                    s.draft_stale_hours,
                    s.open_stale_hours,
                    current_epoch_hour(),
                );
                if !matches!(s.sync_status, SyncStatus::Connected { .. }) {
                    s.next_fast_poll_at = clock;
                }
                s.sync_status = out.status;
                s.last_synced = Some(std::time::Instant::now());
                // The list now says what GitHub thinks of each approval, so an approval made here
                // stops holding its button once its wash is over: a push that dismissed it can
                // be approved again.
                s.approved
                    .retain(|(_, at)| at.elapsed().as_secs_f32() < INK_WASH_SECS);
                s.repos = github::infer_repos_from_prs(&out.prs, &s.repos);
                s.note_arrivals(&out.prs);
                s.prs = out.prs;
                s.reconcile_work();
                if s.rank_refresh_pending {
                    s.refresh_ranks();
                }
                s.queue_judgments();
                s.plan_reviews();
                s.after_sync_track();
                s.run_autonomy();
                let events: Vec<_> = events
                    .into_iter()
                    .filter(|e| !s.is_ignored_url(&e.pr_url))
                    .collect();
                if s.onboarded {
                    // A request the notifications feed announced a moment ago looks like a second
                    // round to the sync when the user had reviewed before: it is the same one.
                    s.heard
                        .retain(|(_, at)| at.elapsed().as_secs() < HEARD_SECS);
                    let (heard, events): (Vec<_>, Vec<_>) = events.into_iter().partition(|e| {
                        e.id.starts_with("asked-again-")
                            && s.heard.iter().any(|(url, _)| *url == e.pr_url)
                    });
                    deliver_events(s, heard, true);
                    deliver_events(s, events, false);
                    if let Some(db) = s.db() {
                        let _ = db.save_prs(&s.prs);
                        let _ = db.save_repos(&s.repos);
                        let _ = db.prune();
                    }
                }
            }
            Err(reason) => s.sync_status = SyncStatus::NeedsAuth { reason },
        }
        if s.sync_again {
            s.trigger_sync();
        }
        changed = true;
    }
    changed
}

/// The intro and rows sliding in, a frame at a time.
fn tick_intro(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if let Some(at) = s.intro {
        if at.elapsed().as_secs_f32() >= INTRO_SECS {
            s.intro = None;
        } else {
            tx.wake_after(std::time::Duration::from_millis(16));
        }
        changed = true;
    }

    if !s.arrivals.is_empty() {
        let now = std::time::Instant::now();
        s.arrivals.retain(|(_, at)| {
            now.saturating_duration_since(*at).as_secs_f32() < ARRIVAL_GLOW_SECS || *at > now
        });
        // Redraw every frame while rows slide in and their tint fades.
        tx.wake_after(std::time::Duration::from_millis(16));
        changed = true;
    }
    changed
}

/// The model's verdicts landed.
fn on_judgments(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(batch) = s.ai.worker.take() {
        s.ai.spent += batch.usage.cost_usd;
        s.ai.off |= batch.fatal;
        for error in batch.errors.iter().take(3) {
            eprintln!("meat-proxy judge: {error}");
        }
        // Verdicts that land after AI sorting was switched off are not used.
        if s.ai.enabled {
            s.store_judgments(batch.judged);
        }
        s.plan_reviews();
        changed = true;
    }
    changed
}

/// GitHub's notifications feed answered.
fn on_notifications(s: &mut App, clock: f64) {
    if let Some(Ok(notifications)) = s.fast_notif_worker.take() {
        s.notification_interval = notifications.interval;
        s.next_fast_poll_at = clock + s.notification_interval as f64;
        let events: Vec<_> = notifications
            .events
            .into_iter()
            .filter(|e| {
                !s.repos.iter().any(|r| {
                    r.removed
                        && e.pr_url
                            .starts_with(&format!("https://github.com/{}/", r.name))
                })
            })
            .filter(|e| !s.is_ignored_url(&e.pr_url))
            .collect();
        let has_events = !events.is_empty();
        let announced = deliver_events(s, events, false);
        if has_events && !s.sync_worker.is_pending() {
            s.trigger_sync();
        }
        let now = std::time::Instant::now();
        s.heard.extend(announced.into_iter().map(|url| (url, now)));
        if let Some(modified) = notifications.modified
            && s.last_notif_modified.as_ref() != Some(&modified)
        {
            if let Some(db) = s.db() {
                let _ = db.set_setting("last_notif_modified", &modified);
            }
            s.last_notif_modified = Some(modified);
        }
    }
}

/// Starts the notifications poll and the full sync when they are due.
fn run_timers(s: &mut App, clock: f64) {
    if clock >= s.next_fast_poll_at {
        s.next_fast_poll_at = clock + s.notification_interval as f64;
        if s.onboarded
            && s.native_notifications
            && s.allow_os_side_effects
            && matches!(s.sync_status, SyncStatus::Connected { .. })
            && !s.fast_notif_worker.is_pending()
        {
            let lm = s.last_notif_modified.clone();
            s.fast_notif_worker
                .request((), move |()| github::check_notifications(lm.as_deref()));
        }
    }
    if clock >= s.next_full_sync_at {
        s.next_full_sync_at = clock + 60.0;
        if s.onboarded && !s.sync_worker.is_pending() {
            s.trigger_sync();
        }
    }
}

/// Looks for a newer release, and installs a downloaded one at a quiet moment.
fn on_update(s: &mut App, clock: f64) -> bool {
    let mut changed = false;
    if let Some(result) = s.update.worker.take() {
        match result {
            Ok(tag) => {
                changed = tag != s.update.ready;
                s.update.ready = tag;
            }
            Err(e) => eprintln!("meat-proxy update: {e}"),
        }
    }
    if s.allow_os_side_effects && update::running_bundle().is_some() {
        if clock >= s.update.next_check_at && !s.update.worker.is_pending() {
            s.update.next_check_at = clock + update::CHECK_EVERY_SECS;
            let current = app_version();
            s.update
                .worker
                .request((), move |()| update::check_and_stage(&current));
        }
        if s.update.ready.is_some()
            && update::quiet_moment(
                s.update.unfocused_since.map(|at| at.elapsed()),
                s.is_working(),
            )
        {
            s.install_update();
        }
    }
    changed
}

/// What the Autonomous switches did on GitHub.
fn on_autonomy(s: &mut App) -> bool {
    let mut changed = false;
    if let Some(results) = s.autonomy_worker.take() {
        let mut errors = Vec::new();
        let mut notices = Vec::new();
        let now = chrono::Utc::now().timestamp();
        // Each is keyed by the commit it ran on, which a sync that landed meanwhile may have moved.
        for (pr, action, result) in results {
            s.finish(&pr.id, &result);
            let pr = &pr;
            // Done or failed, once per commit: a failure would fail the same way every minute.
            s.autonomy_done.insert(autonomy::key(pr, &action), now);
            match result {
                Ok(()) => {
                    notices.push(NotificationEvent {
                        id: format!("autonomy-{}", autonomy::key(pr, &action)),
                        title: action.announce(pr),
                        body: pr.title.clone(),
                        pr_url: pr.url.clone(),
                        kind: model::NotificationKind::ReviewActivity,
                        timestamp_label: "just now".into(),
                        unread: true,
                    });
                }
                Err(error) => errors.push(format!("{}#{}: {error}", pr.repo, pr.number)),
            }
        }
        deliver_events(s, notices, false);
        s.autonomy_done
            .retain(|_, at| now - *at < autonomy::DONE_KEPT_SECS);
        if let Some(db) = s.db() {
            let mut done: Vec<String> = s
                .autonomy_done
                .iter()
                .map(|(k, at)| format!("{k}\t{at}"))
                .collect();
            done.sort_unstable();
            let _ = db.set_setting("autonomy_done", &done.join("\n"));
        }
        if !errors.is_empty() {
            s.status_banner = Some(Notice::error(
                "Autonomous actions failed.",
                errors.join("\n"),
            ));
        }
        s.trigger_sync();
        changed = true;
    }
    changed
}

/// The row buttons' jobs landed: auto-merge, resolve, merge, unblock and approve.
fn on_actions(s: &mut App) -> bool {
    let (landed, mut changed) = s.auto_merge_jobs.take_landed();
    for (id, enable, result) in landed {
        s.finish(&id, &result);
        match result {
            Ok(()) => {
                if let Some(pr) = s.prs.iter_mut().find(|p| p.id == id) {
                    pr.auto_merge = if enable {
                        model::AutoMerge::On
                    } else {
                        model::AutoMerge::Available
                    };
                }
                s.after_sync_track();
                s.trigger_sync();
            }
            Err(error) => {
                s.status_banner = Some(Notice::error(
                    format!(
                        "Could not turn auto-merge {}.",
                        if enable { "on" } else { "off" }
                    ),
                    error,
                ));
            }
        }
        changed = true;
    }

    if let Some(results) = s.resolve_worker.take() {
        for (id, state) in results {
            let Ok(state) = state else { continue };
            let finished = match state.as_str() {
                "MERGED" => model::TrackedState::Merged,
                "CLOSED" => model::TrackedState::Closed,
                _ => continue,
            };
            if let Some(t) = s.tracked.iter_mut().find(|t| t.pr.id == id) {
                t.state = finished;
                let t = t.clone();
                s.save_tracked_row(&t);
                if finished == model::TrackedState::Merged {
                    notify::post(
                        &format!("auto-merged-{id}"),
                        "Auto-merged",
                        &format!("{}#{}: {}", t.pr.repo, t.pr.number, t.pr.title),
                        Some(&t.pr.url),
                        s.allow_os_side_effects,
                    );
                }
            }
        }
        changed = true;
    }

    if let Some((id, result)) = s.merge_worker.take() {
        s.finish(&id, &result);
        s.merging.retain(|m| *m != id);
        match result {
            Ok(()) => {
                notify::play_sound("Hero", s.allow_os_side_effects);
                s.record_pace(pace::Kind::Merge, &id);
                s.celebrations.push((id, std::time::Instant::now()));
            }
            Err(error) => s.status_banner = Some(Notice::error("Could not merge.", error)),
        }
        changed = true;
    }
    if let Some((id, what, result)) = s.unblock_worker.take() {
        s.finish(&id, &result);
        s.unblocking.retain(|u| *u != id);
        match result {
            Ok(()) => {
                // GitHub starts the checks over; until the next sync says how they went, the
                // pull request is no longer blocked by what the button cleared.
                if let Some(pr) = s.prs.iter_mut().find(|p| p.id == id) {
                    pr.ci_status = CiStatus::Pending;
                    pr.failing_checks.clear();
                    if what == Unblock::UpdateBranch {
                        pr.can_update_branch = false;
                        if pr.merge_readiness == model::MergeReadiness::Behind {
                            pr.merge_readiness = model::MergeReadiness::Unknown;
                        }
                    }
                }
            }
            Err(error) => {
                s.status_banner = Some(Notice::error(
                    format!(
                        "Could not {}.",
                        match what {
                            Unblock::UpdateBranch => "update the branch",
                        }
                    ),
                    error,
                ));
            }
        }
        changed = true;
    }
    if let Some((pr, result)) = s.agent_worker.take() {
        s.agent_running = None;
        let receipt = match &result {
            Ok(agent::Outcome::Pushed(fix)) => {
                s.desk.data.fixes.insert(pr.id.clone(), fix.clone());
                Ok(())
            }
            Ok(agent::Outcome::NothingPushed { said, folder }) => {
                Err(format!("No push. {said} · {}", folder.display()))
            }
            Err(e) => Err(e.clone()),
        };
        s.finish(&pr.id, &receipt);
        let sound_on = s.native_notifications && s.allow_os_side_effects;
        let id = pr.id.clone();
        match result {
            Ok(outcome) => {
                notify::post(
                    &format!("agent-{id}"),
                    crate::profile::app_name(),
                    &outcome.announce(&pr),
                    Some(&pr.url),
                    sound_on,
                );
                match outcome {
                    agent::Outcome::Pushed(_) => {
                        s.agent_fixed.retain(|(f, _)| *f != id);
                        s.agent_fixed.push((id, std::time::Instant::now()));
                        s.trigger_sync();
                    }
                    agent::Outcome::NothingPushed { said, folder } => {
                        s.status_banner = Some(Notice::info(
                            format!("The agent pushed nothing to {}#{}.", pr.repo, pr.number),
                            format!("{said}\n(clone kept in {})", folder.display()),
                        ));
                    }
                }
            }
            Err(error) => {
                let at = format!(" on {}#{}", pr.repo, pr.number);
                notify::post(
                    &format!("agent-{id}"),
                    crate::profile::app_name(),
                    &format!("The agent failed{at}"),
                    Some(&pr.url),
                    sound_on,
                );
                s.status_banner = Some(Notice::error(format!("Fix failed{at}."), error));
            }
        }
        changed = true;
    }
    let (approvals, landed) = s.approve_jobs.take_landed();
    changed |= landed;
    for (id, (), result) in approvals {
        s.finish(&id, &result);
        match result {
            Ok(()) => {
                s.record_pace(pace::Kind::Approve, &id);
                s.approved.push((id, std::time::Instant::now()));
                s.trigger_sync();
            }
            Err(error) => s.status_banner = Some(Notice::error("Could not approve.", error)),
        }
        changed = true;
    }
    // A job that panicked settles with nothing to land; its button must not stay busy for good.
    for (pending, busy) in [
        (s.merge_worker.is_pending(), &mut s.merging),
        (s.unblock_worker.is_pending(), &mut s.unblocking),
    ] {
        if !pending && !busy.is_empty() {
            busy.clear();
            changed = true;
        }
    }
    changed
}

/// Armed buttons, washes, pace flashes and celebrations, a frame at a time.
fn tick_buttons(s: &mut App, tx: &mut Tx) -> bool {
    let mut changed = false;
    if s.merge_armed
        .as_ref()
        .is_some_and(|(_, at)| at.elapsed().as_secs_f32() > ARMED_SECS)
    {
        s.merge_armed = None;
        changed = true;
    }
    if s.copied
        .as_ref()
        .is_some_and(|(_, at)| at.elapsed().as_secs_f32() > COPIED_SECS)
    {
        s.copied = None;
        changed = true;
    }
    let flashes = s.pace_flash.len();
    s.pace_flash
        .retain(|(_, at)| at.elapsed().as_secs_f32() < PACE_FLASH_SECS);
    changed |= flashes != s.pace_flash.len();
    // Redraw every frame while an armed button's bar drains or a fresh approval's row washes.
    if !s.pace_flash.is_empty()
        || s.merge_armed.is_some()
        || s.copied.is_some()
        || s.approved
            .iter()
            .any(|(_, at)| at.elapsed().as_secs_f32() < INK_WASH_SECS)
    {
        tx.wake_after(std::time::Duration::from_millis(16));
        changed = true;
    }
    if !s.celebrations.is_empty() {
        // Redraw every frame while the confetti flies, then let the merged PR go.
        let done: Vec<String> = s
            .celebrations
            .iter()
            .filter(|(_, at)| at.elapsed().as_secs_f32() > CELEBRATION_SECS)
            .map(|(id, _)| id.clone())
            .collect();
        if !done.is_empty() {
            s.celebrations.retain(|(id, _)| !done.contains(id));
            s.prs.retain(|pr| !done.contains(&pr.id));
            if let Some(db) = s.db() {
                let _ = db.save_prs(&s.prs);
            }
            s.trigger_sync();
        }
        tx.wake_after(std::time::Duration::from_millis(16));
        changed = true;
    }
    changed
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_merge_jobs_started_together_each_land() {
        let mut s = init();
        s.preview = true;
        s.prs = scenes::demo_prs();
        let ids: Vec<String> = s.prs.iter().take(3).map(|pr| pr.id.clone()).collect();
        for (n, id) in ids.iter().enumerate() {
            // The first fails and the others succeed, in whatever order they finish.
            s.auto_merge_jobs.start(id, true, None, move || {
                if n == 0 { Err("no".to_owned()) } else { Ok(()) }
            });
        }
        assert!(ids.iter().all(|id| s.is_auto_merging(id)));
        for _ in 0..200 {
            on_actions(&mut s);
            if s.auto_merge_jobs.is_empty() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(
            s.auto_merge_jobs.is_empty(),
            "every job landed, none was dropped for a newer one"
        );
        assert!(
            s.status_banner
                .as_ref()
                .is_some_and(|b| b.error && b.headline.contains("Could not turn auto-merge on"))
        );
    }

    #[test]
    fn approvals_pressed_back_to_back_each_show_busy_and_land() {
        let mut s = init();
        s.prs = scenes::demo_prs();
        let ids: Vec<String> = s.prs.iter().take(3).map(|pr| pr.id.clone()).collect();
        let slow = |_: &str, _: u64, _: &str| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            Ok(())
        };
        for id in &ids {
            s.approve_with(id, slow);
        }
        assert!(
            ids.iter().all(|id| s.is_approving(id)),
            "every press shows Approving… at once"
        );
        for _ in 0..200 {
            on_actions(&mut s);
            if !s.is_working() {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        on_actions(&mut s);
        for id in &ids {
            assert!(!s.is_approving(id));
            assert!(
                s.approved.iter().any(|(a, _)| a == id),
                "{id} landed as Approved"
            );
        }
    }
}
