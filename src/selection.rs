//! Which bulbs in a room are selected. Pure logic, so the rules are unit tested.

use std::collections::HashSet;

/// What happens when a bulb is tapped.
///
/// - When everything is selected (the default), tapping a bulb picks just that one, because
///   that is almost always what you want.
/// - Otherwise a tap adds the bulb to the selection or removes it.
/// - The selection is never left empty: removing the last bulb selects them all again.
pub fn tap(selected: &mut HashSet<u32>, all: &[u32], tapped: u32) {
    if !all.contains(&tapped) {
        return;
    }
    if selected.len() == all.len() && all.iter().all(|id| selected.contains(id)) {
        selected.clear();
        selected.insert(tapped);
        return;
    }
    if !selected.remove(&tapped) {
        selected.insert(tapped);
    }
    if selected.is_empty() {
        select_all(selected, all);
    }
}

pub fn select_all(selected: &mut HashSet<u32>, all: &[u32]) {
    selected.clear();
    selected.extend(all.iter().copied());
}

/// Drops ids that are no longer in the room; if nothing is left, selects everything.
pub fn prune(selected: &mut HashSet<u32>, all: &[u32]) {
    selected.retain(|id| all.contains(id));
    if selected.is_empty() {
        select_all(selected, all);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn set(ids: &[u32]) -> HashSet<u32> {
        ids.iter().copied().collect()
    }

    #[test]
    fn tapping_when_all_are_selected_picks_one() {
        let all = [1, 2, 3];
        let mut sel = set(&all);
        tap(&mut sel, &all, 2);
        assert_eq!(sel, set(&[2]));
    }

    #[test]
    fn taps_then_add_and_remove() {
        let all = [1, 2, 3];
        let mut sel = set(&[2]);
        tap(&mut sel, &all, 3);
        assert_eq!(sel, set(&[2, 3]));
        tap(&mut sel, &all, 2);
        assert_eq!(sel, set(&[3]));
    }

    #[test]
    fn selecting_the_last_missing_bulb_means_all_selected() {
        let all = [1, 2, 3];
        let mut sel = set(&[1, 2]);
        tap(&mut sel, &all, 3);
        assert_eq!(sel, set(&all));
        // ...and the next tap narrows it down again.
        tap(&mut sel, &all, 1);
        assert_eq!(sel, set(&[1]));
    }

    #[test]
    fn never_ends_up_empty() {
        let all = [1, 2, 3];
        let mut sel = set(&[2]);
        tap(&mut sel, &all, 2);
        assert_eq!(sel, set(&all));
    }

    #[test]
    fn single_bulb_room_stays_selected() {
        let all = [5];
        let mut sel = set(&all);
        tap(&mut sel, &all, 5);
        assert_eq!(sel, set(&[5]));
    }

    #[test]
    fn unknown_bulbs_are_ignored_and_prune_works() {
        let all = [1, 2];
        let mut sel = set(&[1]);
        tap(&mut sel, &all, 99);
        assert_eq!(sel, set(&[1]));
        prune(&mut sel, &[2, 3]);
        assert_eq!(sel, set(&[2, 3]));
    }
}
