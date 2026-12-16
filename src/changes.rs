//! Comparisons use immutable revisions. Never present a three-dot comparison
//! across a rebase as the delta from a previously reviewed tree.
use crate::{github::RunGh, *};
use serde_json::Value;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Range {
    pub head: String,
    pub base: String,
    pub since: Option<String>,
}
impl Range {
    pub fn current(p: &PullRequest, since: Option<String>) -> Self {
        Self {
            head: p.head_oid.clone(),
            base: p.base_oid.clone(),
            since,
        }
    }
    pub fn valid(&self, p: &PullRequest) -> bool {
        self.head == p.head_oid && self.base == p.base_oid
    }
}
#[derive(Default, Copy, Clone, PartialEq, Eq)]
pub enum Filter {
    #[default]
    All,
    Unreviewed,
    Reviewed,
}

pub struct Hunk {
    pub key: String,
    pub patch: String,
}
pub struct File {
    pub path: String,
    pub hunks: Vec<Hunk>,
    pub incomplete: bool,
}
pub struct Diff {
    pub title: String,
    pub files: Vec<File>,
    pub limited: bool,
}
pub struct Viewer {
    pub id: String,
    pub range: Range,
    pub result: Option<Result<Diff, String>>,
    pub filter: Filter,
    /// A finding cites a path and a one-based line on the head, not the base.
    pub focus: Option<(String, u32)>,
    pub limit: usize,
}

impl Hunk {
    /// Locate an actual new-side line. The header alone could claim lines
    /// that GitHub omitted from a partial patch.
    fn offset(&self, line: u32) -> Option<usize> {
        if line == 0 {
            return None;
        }
        let mut lines = self.patch.lines();
        let range = lines
            .next()?
            .split_ascii_whitespace()
            .nth(2)?
            .strip_prefix('+')?;
        let (start, length) = range.split_once(',').unwrap_or((range, "1"));
        let start = start.parse::<u32>().ok()?;
        let mut remaining = line.checked_sub(start)?;
        if remaining >= length.parse::<u32>().ok()? {
            return None;
        }
        for (index, row) in lines.enumerate() {
            match row.as_bytes().first() {
                Some(b'-' | b'\\') => continue,
                Some(b'+' | b' ') if remaining == 0 => return Some(index),
                Some(b'+' | b' ') => remaining -= 1,
                _ => return None,
            }
        }
        None
    }
}
impl Diff {
    /// Return the matching hunk and body offset, never a guess at a nearby line.
    pub fn locate(&self, path: &str, line: u32) -> Option<(&Hunk, usize)> {
        self.files
            .iter()
            .find(|f| f.path == path)?
            .hunks
            .iter()
            .find_map(|h| h.offset(line).map(|offset| (h, offset)))
    }
}

pub(crate) fn compare(repo: &str, from: &str, to: &str) -> Result<Value, String> {
    if [from, to]
        .iter()
        .any(|s| s.len() != 40 || !s.bytes().all(|b| b.is_ascii_hexdigit()))
    {
        return Err("Missing commit information. Refresh the inbox.".into());
    }
    let out = github::gh_command()
        .args([
            "api",
            "--hostname",
            "github.com",
            &format!("repos/{repo}/compare/{from}...{to}?per_page=1"),
        ])
        .run_gh()?;
    if !out.status.success() {
        return Err(String::from_utf8_lossy(&out.stderr).trim().to_owned());
    }
    serde_json::from_slice(&out.stdout).map_err(|e| e.to_string())
}

fn fetch(
    id: &str,
    r: &Range,
    get: impl Fn(&str, &str) -> Result<Value, String>,
) -> Result<Diff, String> {
    if let Some(prev) = &r.since {
        if prev == &r.head {
            return Ok(Diff {
                title: "No commits since this revision".into(),
                files: vec![],
                limited: false,
            });
        }
        if !prev.is_empty()
            && let Ok(v) = get(prev, &r.head)
            && v["merge_base_commit"]["sha"].as_str() == Some(prev)
            && v["status"] == "ahead"
        {
            return parse(
                id,
                &v,
                &format!("Since {}", prev.chars().take(8).collect::<String>()),
            );
        }
    }
    let v = get(&r.base, &r.head)?;
    parse(
        id,
        &v,
        if r.since.is_some() {
            "History unavailable or rewritten · full PR"
        } else {
            "Full PR"
        },
    )
}

pub fn parse(id: &str, v: &Value, label: &str) -> Result<Diff, String> {
    let list = v["files"]
        .as_array()
        .ok_or("GitHub omitted the file list")?;
    let mut files = vec![];
    let (mut adds, mut dels) = (0, 0);
    for f in list {
        let path = f["filename"].as_str().ok_or("Missing file path")?;
        let a = f["additions"].as_u64().unwrap_or_default();
        let d = f["deletions"].as_u64().unwrap_or_default();
        adds += a;
        dels += d;
        let patch = f["patch"].as_str().unwrap_or_default();
        let mut hunks = Vec::<Hunk>::new();
        let mut counts = (0u64, 0u64);
        for line in patch.lines() {
            if line.starts_with("@@ ") {
                hunks.push(Hunk {
                    key: String::new(),
                    patch: String::new(),
                })
            }
            if let Some(h) = hunks.last_mut() {
                h.patch.push_str(line);
                h.patch.push('\n');
                counts.0 += u64::from(line.starts_with('+'));
                counts.1 += u64::from(line.starts_with('-'));
            }
        }
        // Ignore line number drift, retain context and the occurrence of identical hunks.
        let mut seen = std::collections::HashMap::new();
        for h in &mut hunks {
            let body = h.patch.split_once('\n').map_or("", |(_, b)| b);
            let digest = blake3::hash(
                format!("{id}\0{path}\0{}\0{body}", f["previous_filename"]).as_bytes(),
            );
            let n = seen.entry(digest).or_insert(0);
            h.key = format!("{digest}-{n}");
            *n += 1;
        }
        files.push(File {
            path: path.into(),
            incomplete: hunks.is_empty() || counts != (a, d),
            hunks,
        });
    }
    let limited = list.len() >= 300;
    Ok(Diff {
        title: format!(
            "{label}  ·  +{adds} −{dels}  ·  {} {}{}",
            files.len(),
            if files.len() == 1 { "file" } else { "files" },
            if limited {
                " shown · may be partial"
            } else {
                ""
            }
        ),
        files,
        limited,
    })
}
impl App {
    pub fn open_diff(&mut self, p: &PullRequest, since: Option<String>) {
        self.desk.show_comments = false;
        self.desk.discussion = None;
        let range = Range::current(p, since);
        self.expanded.insert(p.id.clone());
        self.desk.viewer = Some(Viewer {
            id: p.id.clone(),
            range: range.clone(),
            result: None,
            filter: Filter::All,
            focus: None,
            limit: 160,
        });
        if self.preview || p.head_oid.is_empty() {
            self.desk.viewer.as_mut().unwrap().result =
                Some(Err("Refresh to load the latest changes.".into()));
            return;
        }
        let repo = p.repo.clone();
        let id = p.id.clone();
        self.desk.diff.request((), move |()| {
            let result = fetch(&id, &range, |a, b| compare(&repo, a, b));
            (id, range, result)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    fn patch(body: &str) -> Value {
        json!({"files":[{"filename":"src/a.rs","patch":body,"additions":1,"deletions":1}]})
    }
    #[test]
    fn only_a_proven_ancestor_gets_a_delta() {
        let mut r = Range {
            base: "base".into(),
            head: "head".into(),
            since: Some("prior".into()),
        };
        let fake = |a: &str, _: &str| {
            let mut v = patch("@@ -1 +1 @@\n-a\n+b");
            v["merge_base_commit"] = json!({"sha":"prior"});
            v["status"] = json!("ahead");
            if a == "missing" {
                return Err("404".into());
            }
            Ok(v)
        };
        let d = fetch("p", &r, fake).unwrap();
        assert!(d.title.starts_with("Since prior"));
        assert!(d.title.contains("1 file") && !d.title.contains("files"));
        for from in ["missing", "rebased", ""] {
            r.since = Some(from.into());
            assert!(fetch("p", &r, fake).unwrap().title.contains("full PR"));
        }
        r.since = Some("head".into());
        assert!(
            fetch("p", &r, |_, _| panic!("unnecessary fetch"))
                .unwrap()
                .files
                .is_empty()
        );
    }
    #[test]
    fn progress_survives_line_shifts_but_never_changed_content_or_another_pr() {
        let key = |id: &str, body: &str| {
            parse(id, &patch(body), "").unwrap().files[0].hunks[0]
                .key
                .clone()
        };
        let k = key("a", "@@ -1 +1 @@\n-a\n+b");
        assert_eq!(k, key("a", "@@ -10 +10 @@\n-a\n+b"));
        assert_ne!(k, key("a", "@@ -1 +1 @@\n-a\n+c"));
        assert_ne!(k, key("b", "@@ -1 +1 @@\n-a\n+b"));
        let d = parse(
            "a",
            &patch("@@ -1 +1 @@\n-a\n+b\n@@ -12 +12 @@\n-a\n+b"),
            "",
        )
        .unwrap();
        assert_ne!(d.files[0].hunks[0].key, d.files[0].hunks[1].key);
    }
    #[test]
    fn missing_and_cut_off_files_cannot_be_marked_complete() {
        for body in ["", "@@ -1 +1 @@\n-a"] {
            assert!(parse("a", &patch(body), "").unwrap().files[0].incomplete)
        }
        assert!(parse("a", &json!({}), "").is_err());
    }
    #[test]
    fn finding_targets_an_actual_line_of_the_right_file_on_the_head() {
        let d=parse("id",&patch("@@ -5,2 +5,2 @@ fn sample()\n context\n-before\n+after\n@@ -70,2 +72 @@\n-removed\n-removed again\n+added"),"").unwrap();
        let (first, offset) = d.locate("src/a.rs", 6).unwrap();
        assert_eq!(offset, 2);
        let (second, offset) = d.locate("src/a.rs", 72).unwrap();
        assert_eq!(offset, 2);
        assert_ne!(first.key, second.key);
        for n in [0, 4, 7, 70, 71, 73] {
            assert!(d.locate("src/a.rs", n).is_none());
        }
        assert!(d.locate("src/b.rs", 6).is_none());
    }
    #[test]
    fn missing_lines_and_deleted_lines_are_not_valid_destinations() {
        for body in [
            "@@ -1 +2,0 @@\n-removed",
            "@@ -1 +1,3 @@\n-replaced\n+one\n\\ No newline at end of file",
        ] {
            let d = parse("id", &patch(body), "").unwrap();
            assert!(d.locate("src/a.rs", 2).is_none());
        }
    }
}
