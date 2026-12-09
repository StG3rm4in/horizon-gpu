//! A stand-in for the game's `item_stack_merge` and `item_stack_split` callbacks, for the
//! library's tests. A `test:lots` component holds one date per item, oldest first: the stand-in
//! joins two stacks' dates and hands a cut's dates out oldest first, as the nutrition mod's lots
//! do. It answers only on a thread a test set a [`Mode`] on; every other test sees no listener.
use super::{MergeAnswer, SplitAnswer, StackLotHooks, install_lots};
use crate::items::{ItemStack, Items};
use horizon_core::nbt::Tag;
use std::cell::Cell;

/// The component that holds a stack's dates, one per item, oldest first.
pub(crate) const LOTS: &str = "test:lots";

/// How the stand-in answers on this thread.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    /// No listener: neither hook is asked.
    Off,
    /// Joins and partitions the dates, keeping every item and every date.
    Lots,
    /// Answers with one item more than there was.
    MakesItems,
    /// Answers with another item.
    OtherItem,
    /// Joins past the slot's limit; cuts with a count changed.
    PastLimit,
}

thread_local! {
    static MODE: Cell<Mode> = const { Cell::new(Mode::Off) };
    static ASKED: Cell<usize> = const { Cell::new(0) };
}

/// Puts the stand-in back to no listener, even when a test fails.
struct Reset;
impl Drop for Reset {
    fn drop(&mut self) {
        MODE.set(Mode::Off);
    }
}

/// Run `test` with the stand-in answering as `mode` on this thread: how many times it was
/// asked.
pub(crate) fn with_mode(mode: Mode, test: impl FnOnce()) -> usize {
    install();
    let _reset = Reset;
    MODE.set(mode);
    ASKED.set(0);
    test();
    ASKED.get()
}

/// Install the stand-in, once for the process.
fn install() {
    static ONCE: std::sync::Once = std::sync::Once::new();
    ONCE.call_once(|| {
        let installed = install_lots(StackLotHooks {
            merge_listened: || MODE.get() != Mode::Off,
            merge: |_, target, incoming, limit| Ok(Some(merge_answer(target, incoming, limit))),
            split_listened: || MODE.get() != Mode::Off,
            split: |_, original, taken, remaining| {
                Ok(Some(split_answer(original, taken, remaining)))
            },
        });
        assert!(
            installed,
            "the stack hooks are installed only here in the library's tests"
        );
    });
}

/// `count` of `minecraft:<item>`, whose dates are `dates`, one per item.
pub(crate) fn lots(item: &str, dates: &[i32]) -> ItemStack {
    let mut stack = ItemStack::new(&format!("minecraft:{item}"), dates.len() as u32);
    stack
        .data_mut()
        .set_other(LOTS, Some(Tag::IntArray(dates.to_vec())));
    stack
}

/// A stack's dates (none without the component).
pub(crate) fn dates(stack: &ItemStack) -> Vec<i32> {
    match stack.data().and_then(|data| data.other(LOTS)) {
        Some(Tag::IntArray(dates)) => dates.clone(),
        _ => Vec::new(),
    }
}

/// Every date in `held` (where, count, dates) is one of `all`'s, each kept once, and every
/// place holds one date per item.
pub(crate) fn assert_conserved(held: &[(String, u32, Vec<i32>)], all: &[i32]) {
    let mut seen: Vec<i32> = held
        .iter()
        .flat_map(|(_, _, dates)| dates.iter().copied())
        .collect();
    seen.sort_unstable();
    let mut want = all.to_vec();
    want.sort_unstable();
    assert_eq!(seen, want, "every date is kept once: {held:?}");
    for (at, count, dates) in held {
        let per_item = *count as usize == dates.len();
        assert!(per_item, "one date per item at {at}: {held:?}");
    }
}

/// `stack` with `count` items and `dates`.
fn with_dates(stack: &ItemStack, count: u32, dates: Vec<i32>) -> ItemStack {
    let mut out = stack.clone();
    out.count = count;
    out.data_mut().set_other(LOTS, Some(Tag::IntArray(dates)));
    out
}

/// The stand-in's join: as much of `incoming` as the slot takes, its oldest dates first.
fn merge_answer(target: &ItemStack, incoming: &ItemStack, limit: u32) -> MergeAnswer {
    ASKED.set(ASKED.get() + 1);
    let mode = MODE.get();
    let room = limit.saturating_sub(target.count);
    let moved = match mode {
        Mode::PastLimit => incoming.count,
        _ => incoming.count.min(room),
    };
    let from = dates(incoming);
    let (going, staying) = from.split_at((moved as usize).min(from.len()));
    let mut joined = dates(target);
    joined.extend_from_slice(going);
    joined.sort_unstable();
    let mut merged = with_dates(target, target.count + moved, joined);
    if mode == Mode::OtherItem {
        merged.item = "minecraft:dirt".into();
    }
    let left = incoming.count - moved + u32::from(mode == Mode::MakesItems);
    let rest = (left > 0).then(|| with_dates(incoming, left, staying.to_vec()));
    (merged, rest)
}

/// The stand-in's cut: the part that leaves takes the oldest dates.
fn split_answer(original: &ItemStack, taken: &ItemStack, remaining: &ItemStack) -> SplitAnswer {
    ASKED.set(ASKED.get() + 1);
    let all = dates(original);
    let (oldest, youngest) = all.split_at((taken.count as usize).min(all.len()));
    let mut left = with_dates(taken, taken.count, oldest.to_vec());
    let kept = with_dates(remaining, remaining.count, youngest.to_vec());
    match MODE.get() {
        Mode::OtherItem => left.item = "minecraft:dirt".into(),
        Mode::MakesItems | Mode::PastLimit => left.count += 1,
        Mode::Off | Mode::Lots => {}
    }
    (left, kept)
}

fn items() -> Items {
    Items::for_tests(Default::default())
}

#[test]
fn a_join_unions_the_lots_and_moves_what_the_slot_takes() {
    let items = items();
    let (target, incoming) = (lots("bread", &[5, 6]), lots("bread", &[1, 2, 3]));
    let mut joined = None;
    let asked = with_mode(Mode::Lots, || {
        joined = super::merge(&items, &target, &incoming, 4);
    });
    assert_eq!(asked, 1);
    let (merged, rest) = joined.expect("the stand-in joins them");
    assert_eq!((merged.count, dates(&merged)), (4, vec![1, 2, 5, 6]));
    let rest = rest.expect("one does not fit");
    assert_eq!((rest.count, dates(&rest)), (1, vec![3]));
}

#[test]
fn a_join_is_asked_only_where_vanilla_refuses_for_the_components() {
    let items = items();
    let bread = lots("bread", &[5, 6]);
    let (carrot, one) = (lots("carrot", &[1]), lots("bread", &[1]));
    let asked = with_mode(Mode::Lots, || {
        // Vanilla stacks equal components itself.
        assert_eq!(super::merge(&items, &bread, &bread, 64), None);
        // Another item, or a full slot, never joins.
        assert_eq!(super::merge(&items, &bread, &carrot, 64), None);
        assert_eq!(super::merge(&items, &bread, &one, 2), None);
    });
    assert_eq!(asked, 0);
}

#[test]
fn a_refused_join_keeps_the_stacks_apart() {
    let items = items();
    let (target, incoming) = (lots("bread", &[5, 6]), lots("bread", &[1, 2, 3]));
    for mode in [
        Mode::OtherItem,
        Mode::MakesItems,
        Mode::PastLimit,
        Mode::Off,
    ] {
        let mut joined = Some((target.clone(), None));
        with_mode(mode, || {
            joined = super::merge(&items, &target, &incoming, 4);
        });
        assert!(joined.is_none(), "{mode:?}");
    }
}

#[test]
fn a_cut_hands_the_oldest_lots_to_the_part_that_leaves() {
    let items = items();
    let mut stack = lots("bread", &[1, 2, 3, 4, 5]);
    let mut taken = None;
    with_mode(Mode::Lots, || {
        taken = Some(super::cut(&items, &mut stack, 2, true));
    });
    let taken = taken.unwrap();
    assert_eq!((taken.count, dates(&taken)), (2, vec![1, 2]));
    assert_eq!((stack.count, dates(&stack)), (3, vec![3, 4, 5]));
}

#[test]
fn a_refused_or_untold_cut_copies_the_components_as_vanilla_does() {
    let items = items();
    let all = [1, 2, 3, 4, 5];
    for (mode, tell) in [
        (Mode::Off, true),
        (Mode::Lots, false),
        (Mode::OtherItem, true),
        (Mode::MakesItems, true),
        (Mode::PastLimit, true),
    ] {
        let mut stack = lots("bread", &all);
        let mut taken = None;
        with_mode(mode, || {
            taken = Some(super::cut(&items, &mut stack, 2, tell));
        });
        let taken = taken.unwrap();
        assert_eq!((taken.count, stack.count), (2, 3), "{mode:?}");
        assert_eq!(dates(&taken), all, "{mode:?}");
        assert_eq!(dates(&stack), all, "{mode:?}");
    }
}

#[test]
fn a_whole_stack_moving_is_no_cut() {
    let items = items();
    let mut stack = lots("bread", &[1, 2]);
    let asked = with_mode(Mode::Lots, || {
        let taken = super::cut(&items, &mut stack, 5, true);
        assert_eq!((taken.count, dates(&taken)), (2, vec![1, 2]));
    });
    assert_eq!((stack.count, asked), (0, 0));
}

#[test]
fn a_drag_share_joins_a_slot_that_holds_the_dragged_stack() {
    let items = items();
    // The slot holds a stack equal to the dragged one: the share of two that joins it is cut
    // from the hand, then joined with `item_stack_merge` since the cut changed its lots.
    let dragged = lots("bread", &[1, 2, 3, 4]);
    let mut vanilla = dragged.clone();
    vanilla.count = 6;
    let mut rest = dragged.clone();
    let mut placed = None;
    with_mode(Mode::Lots, || {
        let share = super::drag_share(&items, Some(&dragged), &mut rest, vanilla.clone());
        placed = Some(share);
    });
    let placed = placed.unwrap();
    assert_eq!(placed.count, 6);
    assert_eq!(dates(&placed), [1, 1, 2, 2, 3, 4]);
    assert_eq!((rest.count, dates(&rest)), (2, vec![3, 4]));
}
