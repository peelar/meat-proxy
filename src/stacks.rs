use crate::model::PullRequest;
use std::collections::{HashMap, HashSet};

pub struct StackRow<'a> {
    pub pr: &'a PullRequest,
    pub depth: usize,
    pub parent: Option<u64>,
}

/// Input is visible PRs in inbox priority order, from one repository or several.
pub fn rows<'a>(visible: &[&'a PullRequest], inbox: &[PullRequest]) -> Vec<StackRow<'a>> {
    let mut heads = HashMap::new();
    for pr in inbox {
        if pr
            .head_repo
            .as_deref()
            .is_some_and(|repo| repo.eq_ignore_ascii_case(&pr.repo))
            && !pr.head_ref.is_empty()
        {
            // A branch with two open PRs has no unique parent, even if one is filtered out.
            heads
                .entry((pr.repo.as_str(), pr.head_ref.as_str()))
                .and_modify(|id| *id = None)
                .or_insert(Some(pr.number));
        }
    }
    let positions: HashMap<_, _> = visible
        .iter()
        .enumerate()
        .map(|(i, pr)| ((pr.repo.as_str(), pr.number), i))
        .collect();
    let parents: Vec<_> = visible
        .iter()
        .map(|pr| {
            let base = pr.stack_base.as_deref()?;
            let number = heads.get(&(pr.repo.as_str(), base))?.as_ref()?;
            positions
                .get(&(pr.repo.as_str(), *number))
                .copied()
                .filter(|_| *number != pr.number)
        })
        .collect();
    let mut children = vec![Vec::new(); visible.len()];
    for (i, parent) in parents.iter().enumerate() {
        if let Some(parent) = parent {
            children[*parent].push(i);
        }
    }

    let mut seen = HashSet::new();
    let mut result = Vec::with_capacity(visible.len());
    for i in 0..visible.len() {
        if seen.contains(&i) {
            continue;
        }
        let mut root = i;
        let mut ancestors = HashSet::new();
        while let Some(parent) = parents[root] {
            if !ancestors.insert(root) {
                break;
            }
            root = parent;
        }
        if parents[root].is_some() {
            // Mutually targeted branches are not a stack.
            seen.insert(i);
            result.push(StackRow {
                pr: visible[i],
                depth: 0,
                parent: None,
            });
            continue;
        }
        let mut pending = vec![(root, 0)];
        while let Some((index, depth)) = pending.pop() {
            if !seen.insert(index) {
                continue;
            }
            result.push(StackRow {
                pr: visible[index],
                depth,
                parent: parents[index].map(|p| visible[p].number),
            });
            pending.extend(
                children[index]
                    .iter()
                    .rev()
                    .map(|child| (*child, depth + 1)),
            );
        }
    }
    result
}

/// Resolve dependencies against the entire sync, including parents in other sections.
pub fn family<'a>(prs: &'a [PullRequest], id: &str) -> Vec<StackRow<'a>> {
    let mut group = Vec::new();
    for row in rows(&prs.iter().collect::<Vec<_>>(), prs) {
        if row.depth == 0 {
            if group.iter().any(|r: &StackRow| r.pr.id == id) {
                break;
            }
            group.clear();
        }
        group.push(row);
    }
    if group.len() > 1 && group.iter().any(|r| r.pr.id == id) {
        group
    } else {
        vec![]
    }
}

pub fn enrollment(prs: &[PullRequest], id: &str) -> Option<crate::workflow::Advance> {
    let group = family(prs, id);
    let root = group.first()?.pr;
    let item = group.iter().find(|r| r.pr.id == id)?;
    let parent = group.iter().find(|r| Some(r.pr.number) == item.parent)?.pr;
    let p = item.pr;
    if root.base_name.is_empty()
        || root.stack_base.is_some()
        || p.head_oid.is_empty()
        || p.is_draft
        || p.ownership != crate::Ownership::Mine
        || p.head_repo.as_deref() != Some(&p.repo)
        || p.auto_merge == crate::model::AutoMerge::On
    {
        return None;
    }
    Some(crate::workflow::Advance {
        head: p.head_oid.clone(),
        parent: parent.url.clone(),
        target: root.base_name.clone(),
    })
}

pub fn consolidate(
    prs: &[PullRequest],
    events: &[crate::NotificationEvent],
) -> Vec<crate::NotificationEvent> {
    let mut groups = std::collections::BTreeMap::<String, Vec<&crate::NotificationEvent>>::new();
    for e in events {
        let root = prs
            .iter()
            .find(|p| p.url == e.pr_url)
            .and_then(|p| family(prs, &p.id).first().map(|r| r.pr.id.clone()));
        groups
            .entry(root.unwrap_or_else(|| e.id.clone()))
            .or_default()
            .push(e);
    }
    groups
        .into_iter()
        .map(|(root, batch)| {
            let mut event = batch[0].clone();
            if batch.len() > 1 {
                event.title = format!("{} updates in the {root} stack", batch.len());
                event.body = batch
                    .iter()
                    .map(|e| e.title.as_str())
                    .collect::<Vec<_>>()
                    .join(" · ");
            }
            event
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urgent_child_brings_its_stack_forward_and_hidden_parent_stays_hidden() {
        let all = crate::scenes::demo_prs();
        let by_number = |id| all.iter().find(|p| p.number == id).unwrap().clone();
        let owned = [
            by_number(421),
            by_number(397),
            by_number(418),
            by_number(412),
        ];
        let visible: Vec<_> = owned.iter().collect();
        let layout = |prs: &[&PullRequest]| {
            rows(prs, &all)
                .iter()
                .map(|r| (r.pr.number, r.depth))
                .collect::<Vec<_>>()
        };
        assert_eq!(layout(&visible), [(418, 0), (412, 1), (421, 2), (397, 0)]);
        assert_eq!(layout(&visible[..3]), [(421, 0), (397, 0), (418, 0)]);
    }

    #[test]
    fn fork_heads_ambiguous_branches_and_cycles_do_not_create_false_stacks() {
        let all = crate::scenes::demo_prs();
        let mut prs: Vec<_> = all
            .into_iter()
            .filter(|p| matches!(p.number, 412 | 418))
            .collect();
        let depths = |visible: &[PullRequest], inbox: &[PullRequest]| {
            let refs: Vec<_> = visible.iter().collect();
            rows(&refs, inbox)
                .iter()
                .map(|r| r.depth)
                .collect::<Vec<_>>()
        };
        prs[0].head_repo = Some("fork/rune".into());
        assert_eq!(depths(&prs, &prs), [0, 0]);
        prs[0].head_repo = Some(prs[0].repo.clone());
        let mut ambiguous = prs.clone();
        let mut duplicate = prs[0].clone();
        duplicate.number = 999;
        ambiguous.push(duplicate);
        assert_eq!(depths(&prs, &ambiguous), [0, 0]);
        prs[0].stack_base = Some(prs[1].head_ref.clone());
        assert_eq!(depths(&prs, &prs), [0, 0]);
    }

    #[test]
    fn a_section_mixing_repositories_still_shows_each_stack() {
        let all = crate::scenes::demo_prs();
        let mut prs: Vec<_> = all
            .into_iter()
            .filter(|p| matches!(p.number, 412 | 418))
            .collect();
        // Same number and base branch in another repository, whose base has no open PR there.
        let mut elsewhere = prs.iter().find(|p| p.number == 412).unwrap().clone();
        elsewhere.repo = "acme/other".into();
        elsewhere.head_repo = Some(elsewhere.repo.clone());
        prs.insert(0, elsewhere);
        let refs: Vec<_> = prs.iter().collect();
        let layout: Vec<_> = rows(&refs, &prs)
            .iter()
            .map(|r| (r.pr.repo.as_str(), r.pr.number, r.depth))
            .collect();
        assert_eq!(
            layout,
            [
                ("acme/other", 412, 0),
                ("acme/engine", 418, 0),
                ("acme/engine", 412, 1)
            ]
        );
    }
}
