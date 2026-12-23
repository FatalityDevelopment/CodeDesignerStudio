//! A cheat list as groups: the cheats of a section that follow each other. The list's file has no groups, only cheats
//! in an order, each with its section's name, and other programs read it; so a group is never kept, it is read off the
//! list, and moving one moves its cheats there.

use std::ops::Range;

use super::cheats::Cheat;

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub section: Option<String>,
    /// Its cheats' places in the list.
    pub cheats: Range<usize>,
}

/// The groups in the list's own order. A section whose cheats are apart in the list is there once for each stretch.
pub fn groups(cheats: &[Cheat]) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    for (i, c) in cheats.iter().enumerate() {
        match out.last_mut() {
            Some(g) if g.section == c.section => g.cheats.end = i + 1,
            _ => out.push(Group {
                section: c.section.clone(),
                cheats: i..i + 1,
            }),
        }
    }
    out
}

/// The cheats' places in an order that puts each section's together, the sections as they first come.
pub fn gathered(cheats: &[Cheat]) -> Vec<usize> {
    let first = |i: &usize| cheats.iter().position(|c| c.section == cheats[*i].section);
    let mut order: Vec<usize> = (0..cheats.len()).collect();
    order.sort_by_key(first);
    order
}

/// How much of a group is ticked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ticks {
    None,
    Some,
    All,
}

pub fn ticks(cheats: &[Cheat]) -> Ticks {
    match cheats.iter().filter(|c| c.enabled).count() {
        0 => Ticks::None,
        n if n == cheats.len() => Ticks::All,
        _ => Ticks::Some,
    }
}

/// A click on a group's tick: all of them on, or all off when they all were on.
pub fn toggle_all(cheats: &mut [Cheat]) {
    let on = ticks(cheats) != Ticks::All;
    for c in cheats {
        c.enabled = on;
    }
}

/// Where what is at `at` ends up when `from` is moved in front of what is at `to` (the list's length for its end).
pub fn place_after_move(at: usize, from: &Range<usize>, to: usize) -> usize {
    let n = from.len();
    let start = if to > from.start {
        to.max(from.end) - n
    } else {
        to
    };
    if from.contains(&at) {
        return start + at - from.start;
    }
    let without = if at >= from.end { at - n } else { at };
    if without >= start {
        without + n
    } else {
        without
    }
}

/// Moves a cheat in front of the one at `to`, into `section`; its new place.
pub fn move_cheat(
    cheats: &mut Vec<Cheat>,
    from: usize,
    to: usize,
    section: Option<String>,
) -> usize {
    let at = place_after_move(from, &(from..from + 1), to);
    let mut cheat = cheats.remove(from);
    cheat.section = section;
    cheats.insert(at, cheat);
    at
}

/// Moves a group's cheats in front of the one at `to`.
pub fn move_group(cheats: &mut Vec<Cheat>, group: &Range<usize>, to: usize) {
    let at = place_after_move(group.start, group, to);
    let moved: Vec<Cheat> = cheats.drain(group.clone()).collect();
    cheats.splice(at..at, moved);
}

/// A deleted cheat, and what it was between, to put it back.
#[derive(Clone, Debug)]
pub struct Removed {
    pub cheat: Cheat,
    index: usize,
    above: Option<Cheat>,
    below: Option<Cheat>,
}

pub fn remove(cheats: &mut Vec<Cheat>, index: usize) -> Option<Removed> {
    if index >= cheats.len() {
        return None;
    }
    let cheat = cheats.remove(index);
    let above = index.checked_sub(1).and_then(|i| cheats.get(i).cloned());
    Some(Removed {
        cheat,
        index,
        above,
        below: cheats.get(index).cloned(),
    })
}

/// Puts a deleted cheat back: where it was, or, when the list was reordered since, at the end of its section rather
/// than in the middle of another. Its place.
pub fn put_back(cheats: &mut Vec<Cheat>, removed: Removed) -> usize {
    let index = removed.index.min(cheats.len());
    let above = index.checked_sub(1).and_then(|i| cheats.get(i));
    let below = cheats.get(index);
    // Ticking its neighbours does not move them.
    let same = |a: Option<&Cheat>, b: &Option<Cheat>| match (a, b) {
        (Some(a), Some(b)) => {
            (&a.name, &a.section, &a.source, &a.notes) == (&b.name, &b.section, &b.source, &b.notes)
        }
        (None, None) => true,
        _ => false,
    };
    let as_it_was = same(above, &removed.above) && same(below, &removed.below);
    let section = &removed.cheat.section;
    let beside_its_own = [above, below]
        .iter()
        .flatten()
        .any(|c| c.section == *section);
    let at = if as_it_was || beside_its_own {
        index
    } else {
        let list = groups(cheats);
        list.iter()
            .rfind(|g| g.section == *section)
            .or_else(|| {
                list.iter()
                    .find(|g| g.cheats.start < index && index < g.cheats.end)
            })
            .map_or(index, |g| g.cheats.end)
    };
    cheats.insert(at, removed.cheat);
    at
}

#[cfg(test)]
mod tests {
    use super::super::cheats::{CheatList, parse_list, serialize_list};
    use super::*;

    /// "Player/Health+" is the ticked cheat Health of the section Player.
    fn list(text: &str) -> Vec<Cheat> {
        text.split(' ')
            .map(|t| {
                let (t, enabled) = match t.strip_suffix('+') {
                    Some(t) => (t, true),
                    None => (t, false),
                };
                let (section, name) = match t.split_once('/') {
                    Some((s, n)) => (Some(s.to_owned()), n),
                    None => (None, t),
                };
                Cheat {
                    name: name.into(),
                    section,
                    enabled,
                    source: format!("20100000 0000000{}", name.len()),
                    notes: enabled.then(|| format!("about {name}")),
                }
            })
            .collect()
    }

    fn names(cheats: &[Cheat]) -> String {
        cheats
            .iter()
            .map(|c| match &c.section {
                Some(s) => format!("{s}/{}", c.name),
                None => c.name.clone(),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    fn groups_are_the_sections_in_the_lists_order() {
        let shown = |text: &str| {
            groups(&list(text))
                .into_iter()
                .map(|g| (g.section.unwrap_or_default(), g.cheats))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            shown("a P/b P/c W/d"),
            [("".into(), 0..1), ("P".into(), 1..3), ("W".into(), 3..4)]
        );
        // Never put together: the order shown is the file's.
        assert_eq!(
            shown("P/a W/b P/c"),
            [("P".into(), 0..1), ("W".into(), 1..2), ("P".into(), 2..3)]
        );
        assert!(groups(&[]).is_empty());
    }

    #[test]
    fn sections_apart_are_put_together() {
        let cheats = list("P/a W/b P/c x W/d y");
        let names: Vec<&str> = gathered(&cheats)
            .into_iter()
            .map(|i| cheats[i].name.as_str())
            .collect();
        assert_eq!(names, ["a", "c", "b", "d", "x", "y"]);
    }

    #[test]
    fn a_groups_tick_has_three_states() {
        let mut cheats = list("a+ b c+");
        assert_eq!(ticks(&cheats), Ticks::Some);
        toggle_all(&mut cheats);
        assert_eq!(ticks(&cheats), Ticks::All);
        toggle_all(&mut cheats);
        assert_eq!(ticks(&cheats), Ticks::None);
        toggle_all(&mut cheats[1..]);
        assert_eq!(ticks(&cheats), Ticks::Some);
        assert!(!cheats[0].enabled);
        assert_eq!(ticks(&[]), Ticks::None);
    }

    #[test]
    fn cheats_move_within_and_between_groups() {
        let moved = |from: usize, to: usize, section: Option<&str>| {
            let mut cheats = list("P/a P/b W/c W/d");
            let at = move_cheat(&mut cheats, from, to, section.map(str::to_owned));
            (at, names(&cheats))
        };
        assert_eq!(moved(0, 2, Some("P")), (1, "P/b P/a W/c W/d".into()));
        assert_eq!(moved(1, 0, Some("P")), (0, "P/b P/a W/c W/d".into()));
        assert_eq!(moved(0, 3, Some("W")), (2, "P/b W/c W/a W/d".into()));
        assert_eq!(moved(3, 0, Some("P")), (0, "P/d P/a P/b W/c".into()));
        assert_eq!(moved(0, 4, Some("W")), (3, "P/b W/c W/d W/a".into()));
        assert_eq!(moved(2, 0, None), (0, "c P/a P/b W/d".into()));
        // In front of itself or of the next: it stays.
        assert_eq!(moved(1, 1, Some("P")), (1, "P/a P/b W/c W/d".into()));
        assert_eq!(moved(1, 2, Some("P")), (1, "P/a P/b W/c W/d".into()));
    }

    #[test]
    fn every_cheats_new_place_is_known_after_a_move() {
        let before = list("P/a P/b W/c W/d x");
        for start in 0..5 {
            for end in start + 1..=5 {
                for to in 0..=5 {
                    let mut after = before.clone();
                    move_group(&mut after, &(start..end), to);
                    for (i, c) in before.iter().enumerate() {
                        assert_eq!(
                            &after[place_after_move(i, &(start..end), to)],
                            c,
                            "{start}..{end} to {to}"
                        );
                    }
                }
            }
        }
        let mut cheats = before;
        move_group(&mut cheats, &(2..4), 0);
        assert_eq!(names(&cheats), "W/c W/d P/a P/b x");
    }

    #[test]
    fn a_reordered_list_is_otherwise_the_same_in_its_file() {
        let before = CheatList {
            title: "Demo".into(),
            game: Some("SCUS-97275".into()),
            cheats: list("P/a+ P/b W/c+ d"),
        };
        let mut after = before.clone();
        move_cheat(&mut after.cheats, 2, 0, Some("W".into()));
        move_group(&mut after.cheats, &(1..3), 4);
        let read = parse_list(&serialize_list(&after), "file").unwrap();
        assert_eq!(read, after);
        assert_eq!(names(&read.cheats), "W/c d P/a P/b");
        for c in &before.cheats {
            assert!(read.cheats.contains(c));
        }
        // Moved back, the file is what it was, to the byte.
        let mut back = read;
        move_group(&mut back.cheats, &(2..4), 0);
        assert_eq!(names(&back.cheats), "P/a P/b W/c d");
        assert_eq!(serialize_list(&back), serialize_list(&before));
    }

    #[test]
    fn a_deleted_cheat_goes_back_to_its_place_or_its_section() {
        let undone = |then: fn(&mut Vec<Cheat>)| {
            let mut cheats = list("P/a P/b W/c W/d x");
            let removed = remove(&mut cheats, 1).unwrap();
            then(&mut cheats);
            let at = put_back(&mut cheats, removed);
            assert_eq!(cheats[at].name, "b");
            names(&cheats)
        };
        assert_eq!(undone(|_| {}), "P/a P/b W/c W/d x");
        assert_eq!(undone(|l| l[0].enabled = true), "P/a P/b W/c W/d x");
        // Its group went last, so its old place is inside another one now.
        assert_eq!(undone(|l| move_group(l, &(0..1), 4)), "W/c W/d x P/a P/b");
        // Its section is gone: after the group its old place is in.
        assert_eq!(undone(|l| drop(l.remove(0))), "W/c W/d P/b x");
        assert_eq!(undone(Vec::clear), "P/b");

        // Alone between two stretches of another section, it goes back between them.
        let mut cheats = list("P/a W/b P/c");
        let removed = remove(&mut cheats, 1).unwrap();
        assert_eq!(put_back(&mut cheats, removed), 1);
        assert_eq!(names(&cheats), "P/a W/b P/c");
        assert!(remove(&mut cheats, 3).is_none());
    }
}
