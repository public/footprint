//! Clone history across versions: links a pair of copies from one version to the next,
//! through functions that moved, were renamed or were edited, and records when one of them
//! is deleted.
//!
//! The tracker is given, for each change, the links from functions of the parent to their
//! versions in the result (`change::Links`), plus the pairs a change left out. A pair is
//! watched from the change that left its copy out; every later change that edits, renames,
//! moves or deletes either of its functions appends an event under the pair's id.

use std::collections::{BTreeSet, HashMap};

use serde::Serialize;

/// A function, as a path in the measured project and its index among the file's functions.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub path: String,
    pub function: usize,
}

/// A change to one function of a watched pair.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Edited,
    Moved,
    Renamed,
    Deleted,
}

/// How one function went from the parent to the result. `to` is `None` when it is gone.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Link {
    pub from: Key,
    pub to: Option<Key>,
    pub edited: bool,
    pub moved: bool,
    pub renamed: bool,
    /// The function still exists in the result but is no longer a clone entry (too large,
    /// too plain or a test): the pair stops without a deleted event.
    pub unfollowed: bool,
}

/// Where a function is in the result.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Place {
    pub path: String,
    pub function: String,
    /// Its first line.
    pub line: usize,
}

/// What happened to a watched pair in one change.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Event {
    /// The pair's id, from the change that left it out.
    pub pair: u32,
    /// True for the event of the change that left the copy out, at the pair's result places.
    #[serde(skip_serializing_if = "is_false")]
    pub left_out: bool,
    /// The copy as it stands in the result, or `null` when it was deleted.
    pub copy: Option<Place>,
    /// The edited function as it stands in the result, or `null` when it was deleted.
    pub edited: Option<Place>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub copy_changes: Vec<Change>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub edited_changes: Vec<Change>,
}

fn is_false(b: &bool) -> bool {
    !*b
}

struct Watched {
    id: u32,
    edited: Option<Key>,
    copy: Option<Key>,
}

/// Watches pairs of copies across changes.
#[derive(Default)]
pub struct Tracker {
    watched: Vec<Watched>,
    next: u32,
}

impl Tracker {
    pub fn new() -> Tracker {
        Tracker::default()
    }

    /// Drop the pairs being watched, keeping the pair id counter so ids stay distinct across
    /// gaps in the dump.
    pub fn forget(&mut self) {
        self.watched.clear();
    }

    /// One change: `links` from parent functions to result functions, `seeds` new pairs the
    /// change left out (result functions of the edited function and its copy), and `place`
    /// gives a result function's place, or `None` when it is not there.
    pub fn step(
        &mut self,
        links: &[Link],
        seeds: &[(Key, Key)],
        place: impl Fn(&Key) -> Option<Place>,
    ) -> Vec<Event> {
        let by_from: HashMap<&Key, &Link> = links.iter().map(|l| (&l.from, l)).collect();
        let mut events: Vec<Event> = Vec::new();
        let mut keep: Vec<Watched> = Vec::new();
        for mut w in self.watched.drain(..) {
            let mut copy_changes = Vec::new();
            let mut edited_changes = Vec::new();
            let mut live = true;
            let mut unfollowed = false;
            for (end, changes) in [
                (w.copy.as_ref(), &mut copy_changes),
                (w.edited.as_ref(), &mut edited_changes),
            ] {
                let Some(key) = end else {
                    live = false;
                    continue;
                };
                let Some(link) = by_from.get(key) else {
                    continue;
                };
                if link.unfollowed {
                    unfollowed = true;
                    continue;
                }
                match &link.to {
                    Some(_next) => {
                        if link.edited {
                            changes.push(Change::Edited);
                        }
                        if link.moved {
                            changes.push(Change::Moved);
                        }
                        if link.renamed {
                            changes.push(Change::Renamed);
                        }
                    }
                    None => {
                        changes.push(Change::Deleted);
                    }
                }
            }
            if unfollowed {
                continue;
            }
            // Apply the links to the stored keys.
            w.copy = w.copy.as_ref().and_then(|k| {
                by_from
                    .get(k)
                    .map_or_else(|| Some(k.clone()), |l| l.to.clone())
            });
            w.edited = w.edited.as_ref().and_then(|k| {
                by_from
                    .get(k)
                    .map_or_else(|| Some(k.clone()), |l| l.to.clone())
            });
            if w.copy.is_none() || w.edited.is_none() {
                live = false;
            }
            if !copy_changes.is_empty() || !edited_changes.is_empty() {
                events.push(Event {
                    pair: w.id,
                    left_out: false,
                    copy: w.copy.as_ref().and_then(&place),
                    edited: w.edited.as_ref().and_then(&place),
                    copy_changes,
                    edited_changes,
                });
            }
            if live {
                keep.push(w);
            }
        }
        self.watched = keep;
        let mut seen: BTreeSet<(Key, Key)> = BTreeSet::new();
        for (edited, copy) in seeds {
            let pair = (edited.clone(), copy.clone());
            if !seen.insert(pair.clone()) {
                continue;
            }
            if let Some(w) = self
                .watched
                .iter()
                .find(|w| w.edited.as_ref() == Some(edited) && w.copy.as_ref() == Some(copy))
            {
                events.push(Event {
                    pair: w.id,
                    left_out: true,
                    copy: place(copy),
                    edited: place(edited),
                    copy_changes: Vec::new(),
                    edited_changes: Vec::new(),
                });
                continue;
            }
            let id = self.next;
            self.next += 1;
            self.watched.push(Watched {
                id,
                edited: Some(edited.clone()),
                copy: Some(copy.clone()),
            });
            events.push(Event {
                pair: id,
                left_out: true,
                copy: place(copy),
                edited: place(edited),
                copy_changes: Vec::new(),
                edited_changes: Vec::new(),
            });
        }
        events.sort_by_key(|e| e.pair);
        events
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(path: &str, function: usize) -> Key {
        Key {
            path: path.to_owned(),
            function,
        }
    }

    fn place(key: &Key) -> Option<Place> {
        Some(Place {
            path: key.path.clone(),
            function: format!("f{}", key.function),
            line: key.function + 1,
        })
    }

    #[test]
    fn follows_a_pair_through_edit_rename_move_and_deletion() {
        let mut t = Tracker::new();
        let (a, p) = (key("a.py", 0), key("b.py", 0));
        let ev = t.step(&[], &[(a.clone(), p.clone())], place);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].pair, 0);
        assert!(ev[0].left_out);
        assert_eq!(ev[0].copy, place(&p));
        assert_eq!(ev[0].edited, place(&a));

        // Edit the copy.
        let link = Link {
            from: p.clone(),
            to: Some(key("b.py", 0)),
            edited: true,
            moved: false,
            renamed: false,
            unfollowed: false,
        };
        let ev = t.step(&[link], &[], place);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].copy_changes, vec![Change::Edited]);

        // Rename the edited function, move the copy to another file.
        let links = vec![
            Link {
                from: a.clone(),
                to: Some(key("a.py", 0)),
                edited: false,
                moved: false,
                renamed: true,
                unfollowed: false,
            },
            Link {
                from: p.clone(),
                to: Some(key("c.py", 0)),
                edited: false,
                moved: true,
                renamed: false,
                unfollowed: false,
            },
        ];
        let ev = t.step(&links, &[], place);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].edited_changes, vec![Change::Renamed]);
        assert_eq!(ev[0].copy_changes, vec![Change::Moved]);
        assert_eq!(ev[0].copy.as_ref().unwrap().path, "c.py");

        // Delete the copy at its new key.
        let link = Link {
            from: key("c.py", 0),
            to: None,
            edited: false,
            moved: false,
            renamed: false,
            unfollowed: false,
        };
        let ev = t.step(&[link], &[], place);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].copy_changes, vec![Change::Deleted]);
        assert_eq!(ev[0].copy, None);
        assert_eq!(ev[0].edited, place(&a));

        // The pair is over: later changes report nothing.
        assert!(t.step(&[], &[], place).is_empty());
    }

    #[test]
    fn a_moved_and_edited_function_reports_both() {
        let mut t = Tracker::new();
        let (a, p) = (key("a.py", 0), key("b.py", 0));
        t.step(&[], &[(a.clone(), p.clone())], place);
        let link = Link {
            from: a.clone(),
            to: Some(key("c.py", 2)),
            edited: true,
            moved: true,
            renamed: true,
            unfollowed: false,
        };
        let ev = t.step(&[link], &[], place);
        assert_eq!(
            ev[0].edited_changes,
            vec![Change::Edited, Change::Moved, Change::Renamed]
        );
        assert_eq!(ev[0].edited.as_ref().unwrap().line, 3);
    }

    #[test]
    fn forgetting_pairs_keeps_later_ids_distinct() {
        let mut t = Tracker::new();
        let (a, p) = (key("a.py", 0), key("b.py", 0));
        assert_eq!(t.step(&[], &[(a.clone(), p.clone())], place)[0].pair, 0);
        t.forget();
        let (c, q) = (key("c.py", 0), key("d.py", 0));
        let ev = t.step(&[], &[(c.clone(), q.clone())], place);
        assert_eq!(ev.len(), 1);
        assert_eq!(ev[0].pair, 1);
        assert!(
            t.step(
                &[Link {
                    from: a,
                    to: Some(key("a.py", 1)),
                    edited: true,
                    moved: false,
                    renamed: false,
                    unfollowed: false,
                }],
                &[],
                place
            )
            .is_empty()
        );
    }

    #[test]
    fn a_function_no_longer_in_the_clone_search_drops_the_pair_without_deleted() {
        let mut t = Tracker::new();
        let (a, p) = (key("a.py", 0), key("b.py", 0));
        t.step(&[], &[(a.clone(), p.clone())], place);
        let ev = t.step(
            &[Link {
                from: p.clone(),
                to: None,
                edited: false,
                moved: false,
                renamed: false,
                unfollowed: true,
            }],
            &[],
            place,
        );
        assert!(ev.is_empty());
        let ev = t.step(
            &[Link {
                from: a.clone(),
                to: Some(key("a.py", 0)),
                edited: true,
                moved: false,
                renamed: false,
                unfollowed: false,
            }],
            &[],
            place,
        );
        assert!(ev.is_empty());
    }

    #[test]
    fn unrelated_links_leave_a_pair_untouched() {
        let mut t = Tracker::new();
        let (a, p) = (key("a.py", 0), key("b.py", 0));
        t.step(&[], &[(a.clone(), p.clone())], place);
        let link = Link {
            from: key("other.py", 0),
            to: Some(key("other.py", 1)),
            edited: true,
            moved: false,
            renamed: false,
            unfollowed: false,
        };
        assert!(t.step(&[link], &[], place).is_empty());
    }
}
