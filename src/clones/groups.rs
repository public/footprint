//! Clone groups: functions that resemble each other, summarised.
//!
//! Resemblance doesn't chain, so a group isn't a connected set of pairs. A group holds
//! functions that each resemble at least half of the others in it; the pairs stay as they are.

use std::collections::BTreeMap;

use super::{FnRef, Pair};

/// The groups of `pairs`, each with two or more members, largest first. A function in more
/// than one group stays in the first that takes it.
pub fn groups(pairs: &[Pair]) -> Vec<Vec<FnRef>> {
    let mut ids: BTreeMap<FnRef, usize> = BTreeMap::new();
    for p in pairs {
        let n = ids.len();
        ids.entry(p.a).or_insert(n);
        let n = ids.len();
        ids.entry(p.b).or_insert(n);
    }
    let mut names = vec![
        FnRef {
            file: 0,
            function: 0
        };
        ids.len()
    ];
    for (f, i) in &ids {
        names[*i] = *f;
    }
    let mut adj: Vec<Vec<usize>> = vec![Vec::new(); ids.len()];
    for p in pairs {
        let (a, b) = (ids[&p.a], ids[&p.b]);
        adj[a].push(b);
        adj[b].push(a);
    }
    let n = adj.len();
    let mut placed = vec![false; n];
    // Partners not yet placed in a group.
    let mut free: Vec<usize> = adj.iter().map(Vec::len).collect();
    let mut out: Vec<Vec<usize>> = Vec::new();
    let mut in_group = vec![false; n];
    for _ in 0..n {
        // The function with most free partners starts the next group.
        let Some(seed) = (0..n)
            .filter(|&i| !placed[i])
            .max_by_key(|&i| (free[i], std::cmp::Reverse(names[i])))
        else {
            break;
        };
        let mut group: Vec<usize> = adj[seed].iter().copied().filter(|&g| !placed[g]).collect();
        group.push(seed);
        group.sort_unstable();
        for &m in &group {
            in_group[m] = true;
        }
        // Each member's partners inside the group.
        let mut inside: BTreeMap<usize, usize> = group
            .iter()
            .map(|&m| (m, adj[m].iter().filter(|&&o| in_group[o]).count()))
            .collect();
        // Drop the member that resembles the fewest of the others, until each resembles more
        // than half of them.
        while inside.len() > 2 {
            let others = inside.len() - 1;
            let (&weakest, &degree) = inside
                .iter()
                .min_by_key(|&(&m, &d)| (d, std::cmp::Reverse(names[m])))
                .expect("not empty");
            if degree * 2 > others {
                break;
            }
            inside.remove(&weakest);
            in_group[weakest] = false;
            for &o in &adj[weakest] {
                if let Some(d) = inside.get_mut(&o) {
                    *d -= 1;
                }
            }
        }
        for &m in inside.keys() {
            in_group[m] = false;
        }
        if inside.len() < 2 {
            placed[seed] = true;
            for &o in &adj[seed] {
                free[o] = free[o].saturating_sub(1);
            }
            continue;
        }
        let members: Vec<usize> = inside.keys().copied().collect();
        for &m in &members {
            placed[m] = true;
        }
        for &m in &members {
            for &o in &adj[m] {
                free[o] = free[o].saturating_sub(1);
            }
        }
        out.push(members);
    }
    let mut out: Vec<Vec<FnRef>> = out
        .into_iter()
        .map(|g| {
            let mut v: Vec<FnRef> = g.into_iter().map(|i| names[i]).collect();
            v.sort_unstable();
            v
        })
        .collect();
    out.sort_by(|a, b| b.len().cmp(&a.len()).then(a.cmp(b)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: u32) -> FnRef {
        FnRef {
            file: 0,
            function: n,
        }
    }

    fn p(a: u32, b: u32) -> Pair {
        Pair {
            a: f(a),
            b: f(b),
            lcs: 0,
            similarity: 1.0,
            tokens: 0,
            longer: 0,
            shared: Vec::new(),
        }
    }

    #[test]
    fn a_chain_is_not_a_group_but_a_clique_is() {
        // 0-1-2-3-4 chain: no member resembles half of a group of five.
        let chain = groups(&[p(0, 1), p(1, 2), p(2, 3), p(3, 4)]);
        assert!(chain.iter().all(|g| g.len() <= 2), "{chain:?}");
        // Four mutually alike functions are one group.
        let clique = groups(&[p(0, 1), p(0, 2), p(0, 3), p(1, 2), p(1, 3), p(2, 3)]);
        assert_eq!(clique, vec![vec![f(0), f(1), f(2), f(3)]]);
    }
}
