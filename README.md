https://github.com/user-attachments/assets/184cc8f9-1b30-4865-9424-a2166eb49900

# <img src="assets/logo.svg" alt="" width="40" height="40" align="top"> Meat Proxy

Keep up with the pace of LLM-generated code.

Meat Proxy is a native macOS inbox for your GitHub pull requests. It gathers the reviews requested of you and the pull requests you opened, then sorts them by what each one needs from you: merge, review, unblock, address feedback, find a reviewer, or finish a draft. Your own pull requests merge from the list once GitHub allows it, and what holds one up (a branch behind its base, failed checks, conflicts) has its button on the row. macOS notifications tap you on the shoulder when a review lands on you, when your pull request sits unreviewed, and when it gets stuck or becomes mergeable. It reads GitHub through the GitHub CLI, signed in as you, so there are no tokens to paste.

## Install

Install the [GitHub CLI](https://cli.github.com) (`brew install gh`), then:

```sh
curl -fsSL https://github.com/peelar/meat-proxy/releases/latest/download/install-mac.sh | sh
```

It checks for updates every few minutes while it runs. Add `sh -s -- --uninstall` to the same command to remove it.

## Work through the inbox

Press `J` or `K` to select a row and `/` to see its shortcuts. Use `Space` for context, `Enter` for GitHub and `C` for changes. When the row offers the action, `A` approves, `F` starts the configured agent and `M` twice within four seconds confirms a merge. Escape cancels a pending confirmation.

Use `D` for Done for now or `L` for Later. Both return a PR to the inbox on meaningful changes such as a push, a review request or a new check result. Later also expires on the first sync after an hour. Restore a row early from Activity. These choices are local and leave GitHub notifications unchanged.

### Triage review requests

**Needs you** gathers risks, blockers and open decisions. **Quick look** covers small changes that still need a read. **LGTM** collects routine changes. Press **G** to focus on those, **J** to select or skip, **Space** to inspect, **A** to approve one PR and **Esc** to return. **Reviewing** shows queued and running reviews. **Unclassified** covers unknown, failed or incomplete reviews. Your own PRs keep their merge and unblock actions.

Local rules recognize documentation and translation changes when GitHub supplies the complete file list. Sensitive paths and blockers take precedence. AI sorting is optional. It sends metadata including descriptions and paths for assigned reviews, including private repositories, to the configured scoring endpoint. Sharing public patches of up to 120 changed lines and 12,000 bytes requires its own opt-in. A mechanical change needs patch evidence to reach LGTM through the scorer.

In **Changes**, select the sparkle icon or a flagged concern to open **AI review**. Opening it does not start a review. Requesting a review or asking a question uses the selected Codex or Claude Code CLI with its existing sign-in and sends the full comparison up to 160,000 bytes, up to three small files, recent discussion, previous review context and matching notes to that provider. The reviewer has no checkout and runs without shell tools. It cannot run tests. You can ask a follow-up, request a walkthrough or save a local note for a file. Notes flag future changes to that repository and path until you choose **Forget**. Reports, follow-ups to a review and notes stay in the local database. Questions asked before a review remain in memory.

Under **Settings → Review triage**, enable automatic investigation separately for incoming requests and your own PRs. Private reviews require separate permission. Set path prefixes, reviewer instructions and a daily limit (10 by default, including questions and failed attempts). Queue entries are rebuilt from eligible PRs on sync. Results for outdated revisions are ignored. Reviews never submit comments or approvals. For your own PRs, **Send to Fix** starts the write-capable agent only after you confirm the push.

### Review changes

Click a row or press `Space` to read the author’s GitHub description. Press `C` or use the file icon on hover to open **Changes**. A current AI concern or decision appears there on one line. Select it to see the reviewing agent and evidence. Select a finding’s file and line to inspect it in context. **Discussion** loads the latest 12 review comments and filters them to the selected file when following a finding.

**Request changes** opens an editable draft on this Mac. **Copy and open GitHub** copies the text and opens the Files tab. Paste the draft into GitHub’s review form to submit it. Unsubmitted drafts last until the app quits.

**Changes** opens the comparison since your last review when available. Choose **View diff** for the full PR. Meat Proxy requests only the selected comparison from GitHub. If it cannot establish that the reviewed commit is an ancestor, it labels the fallback as the full PR. GitHub may omit patches or limit comparisons to 300 files. Check those files on GitHub.

Mark a file or hunk reviewed to filter it out of **Unreviewed**. Marks follow matching changes and surrounding context across line shifts. A modified hunk needs another look. Review marks stay on this Mac and do not submit a GitHub review.

### Check activity

Activity records manual and automatic actions before sending them. Failed actions can be retried while the revision and target still match and the action remains available. Interrupted actions are never automatically replayed. Check GitHub before discarding an uncertain result. Discarding a receipt does not undo an action.

After an agent run, open **Changes** and select **Show agent fix** to inspect the matching local and remote commit, the agent’s report and CI results. Local test results come from the agent. Activity, error details, agent reports and review fingerprints are saved in the local SQLite database. Diff text is held in memory.

### Advance a stack

Choose **Advance after parent…** on an eligible child you own, then confirm the commit and target. Meat Proxy waits for the parent to merge and the child to target the original default branch. It does not retarget branches itself. The child needs approval, passing CI, no unanswered threads and a clean merge status. A new head cancels enrollment. Cancel a waiting enrollment from Activity.

## Build from source

With Rust, Xcode Command Line Tools and the GitHub CLI installed:

```sh
./package.sh && ~/.cargo/bin/meat-proxy
```

## Recording a demo

`MEAT_PROXY_HIDE_PRIVATE=1` keeps private repositories out of the app: their pull requests, notifications and names. Start it from a terminal:

```sh
MEAT_PROXY_HIDE_PRIVATE=1 ~/.cargo/bin/meat-proxy
```
