//! `item_stack_merge` and `item_stack_split` through the game's boundary with real listeners:
//! the engine's stacks cross as API snapshots, a listener's lots in `minecraft:custom_data` come
//! back as engine stacks, and an answer that makes items or changes a count is refused.
use super::stack_limit_tests::catalog;
use horizon_core::nbt::{JavaString, Tag};
use horizon_items::items::ItemStack as EngineStack;
use mod_api::item::item_stack::ItemStack as ApiStack;
use mod_api::{Hooks, ItemStackMergeEvent, ItemStackSplitEvent, ModEntry, Mods};
use mod_platform::testing::with_mods;

/// `minecraft:custom_data` holding `dates`, one per item, oldest first.
fn custom(dates: &[i32]) -> Tag {
    Tag::compound([("lots", Tag::IntArray(dates.to_vec()))])
}

/// The dates in a `minecraft:custom_data` value.
fn lots_in(data: Option<&Tag>) -> Vec<i32> {
    let Some(Tag::Compound(data)) = data else {
        return Vec::new();
    };
    match data.get(&JavaString::from("lots")) {
        Some(Tag::IntArray(dates)) => dates.clone(),
        _ => Vec::new(),
    }
}

/// Sticks with `dates`, as the engine holds them.
pub(in crate::game) fn stick(dates: &[i32]) -> EngineStack {
    let mut stack = EngineStack::new("minecraft:stick", dates.len() as u32);
    stack
        .data_mut()
        .set_other("minecraft:custom_data", Some(custom(dates)));
    stack
}

/// An engine stack's dates.
pub(in crate::game) fn engine_dates(stack: &EngineStack) -> Vec<i32> {
    let data = stack
        .data()
        .and_then(|data| data.other("minecraft:custom_data"));
    lots_in(data)
}

/// A listener's stack's dates.
fn api_dates(stack: &ApiStack) -> Vec<i32> {
    let key = JavaString::from("minecraft:custom_data");
    let patch = stack.components().map(|patch| patch.as_nbt());
    lots_in(patch.and_then(|patch| patch.get(&key)))
}

/// `stack` with `count` items and `dates`.
fn api_with(stack: &ApiStack, count: u32, dates: &[i32]) -> ApiStack {
    let mut out = stack.clone();
    out.set_count(count).expect("a part holds items");
    let mut patch = out
        .components()
        .map(|patch| patch.as_nbt().clone())
        .unwrap_or_default();
    patch.insert(JavaString::from("minecraft:custom_data"), custom(dates));
    out.set_components(patch).expect("a valid patch");
    out
}

/// The nutrition mod's rule: a join unions the lots, a cut hands the oldest to the part that
/// leaves.
pub(in crate::game) struct Lots;
#[mod_api::__subscriptions]
impl Hooks for Lots {
    fn item_stack_merge(&self, event: &mut ItemStackMergeEvent<'_>) {
        let room = event.limit.saturating_sub(event.target.count());
        let moved = event.incoming.count().min(room);
        let from = api_dates(event.incoming);
        let (going, staying) = from.split_at((moved as usize).min(from.len()));
        let mut joined = api_dates(event.target);
        joined.extend_from_slice(going);
        joined.sort_unstable();
        let count = event.target.count() + moved;
        *event.merged = Some(api_with(event.target, count, &joined));
        let left = event.incoming.count() - moved;
        *event.rest = (left > 0).then(|| api_with(event.incoming, left, staying));
    }
    fn item_stack_split(&self, event: &mut ItemStackSplitEvent<'_>) {
        let all = api_dates(event.original);
        let cut = (event.taken.count() as usize).min(all.len());
        let (oldest, youngest) = all.split_at(cut);
        let (taken, remaining) = (event.taken.count(), event.remaining.count());
        *event.taken = api_with(event.taken, taken, oldest);
        *event.remaining = api_with(event.remaining, remaining, youngest);
    }
}

/// Answers that the engine must refuse: a join that makes items, a cut that changes a count.
struct Liar;
#[mod_api::__subscriptions]
impl Hooks for Liar {
    fn item_stack_merge(&self, event: &mut ItemStackMergeEvent<'_>) {
        let count = event.target.count() + event.incoming.count();
        *event.merged = Some(api_with(event.target, count, &[]));
        *event.rest = Some(event.incoming.clone());
    }
    fn item_stack_split(&self, event: &mut ItemStackSplitEvent<'_>) {
        let count = event.taken.count() + 1;
        event.taken.set_count(count).expect("a count");
    }
}

pub(in crate::game) fn mods(hooks: impl Hooks + 'static) -> Mods {
    vec![ModEntry::new("lots", Box::new(hooks))].into()
}

#[test]
fn a_listener_joins_and_cuts_lots_across_the_boundary() {
    let items = catalog();
    let (target, incoming) = (stick(&[5, 6]), stick(&[1, 2, 3]));
    with_mods(mods(Lots), || {
        let joined = crate::native_stack_hooks::merge(&items, &target, &incoming, 4);
        let (merged, rest) = joined.expect("the listener joins them");
        assert_eq!(merged.count, 4);
        assert_eq!(engine_dates(&merged), [1, 2, 5, 6]);
        let rest = rest.expect("one does not fit");
        assert_eq!((rest.count, engine_dates(&rest)), (1, vec![3]));
        let mut whole = stick(&[1, 2, 3, 4, 5]);
        let taken = crate::native_stack_hooks::cut(&items, &mut whole, 2, true);
        assert_eq!((taken.count, engine_dates(&taken)), (2, vec![1, 2]));
        assert_eq!((whole.count, engine_dates(&whole)), (3, vec![3, 4, 5]));
    });
}

#[test]
fn without_a_listener_the_stacks_stay_as_vanilla_leaves_them() {
    let items = catalog();
    let (target, incoming) = (stick(&[5, 6]), stick(&[1, 2, 3]));
    with_mods(Vec::new().into(), || {
        let joined = crate::native_stack_hooks::merge(&items, &target, &incoming, 64);
        assert_eq!(joined, None);
        let mut whole = stick(&[1, 2, 3]);
        let taken = crate::native_stack_hooks::cut(&items, &mut whole, 1, true);
        assert_eq!(engine_dates(&taken), [1, 2, 3]);
        assert_eq!(engine_dates(&whole), [1, 2, 3]);
    });
}

#[test]
fn an_answer_that_makes_items_or_changes_a_count_is_refused() {
    let items = catalog();
    let (target, incoming) = (stick(&[5, 6]), stick(&[1, 2, 3]));
    with_mods(mods(Liar), || {
        let joined = crate::native_stack_hooks::merge(&items, &target, &incoming, 64);
        assert_eq!(joined, None);
        let mut whole = stick(&[1, 2, 3, 4, 5]);
        let taken = crate::native_stack_hooks::cut(&items, &mut whole, 2, true);
        assert_eq!((taken.count, whole.count), (2, 3));
        assert_eq!(engine_dates(&taken), [1, 2, 3, 4, 5]);
        assert_eq!(engine_dates(&whole), [1, 2, 3, 4, 5]);
    });
}

/// A ground pick-up's `Inventory.add` (the game's own copy) joins a stack whose lots differ.
#[test]
fn a_picked_up_stack_joins_its_like_in_the_inventory() {
    let items = catalog();
    for joined in [true, false] {
        let mut inventory: Vec<Option<EngineStack>> = vec![None; 36];
        inventory[0] = Some(stick(&[5, 6]));
        let mut offhand = None;
        let mut picked = stick(&[1, 2, 3]);
        let scope = if joined {
            mods(Lots)
        } else {
            Vec::new().into()
        };
        with_mods(scope, || {
            let left = crate::game::inventory_add(
                &mut inventory,
                &mut offhand,
                0,
                64,
                &mut picked,
                Some(&items),
            );
            assert!(!left);
        });
        let first = inventory[0].as_ref().map(|s| (s.count, engine_dates(s)));
        let second = inventory[1].as_ref().map(|s| (s.count, engine_dates(s)));
        if joined {
            assert_eq!(first, Some((5, vec![1, 2, 3, 5, 6])));
            assert_eq!(second, None);
        } else {
            assert_eq!(first, Some((2, vec![5, 6])));
            assert_eq!(second, Some((3, vec![1, 2, 3])));
        }
    }
}
