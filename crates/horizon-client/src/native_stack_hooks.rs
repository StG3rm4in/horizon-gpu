//! Engine-stack callbacks installed by the game at its API boundary.
use horizon_items::items::{ItemStack, Items};
use horizon_world::native_load_context::LoopContext;
use mod_api::{Identifier, ItemAttributeModifiers, ItemEnchantments};
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};

/// Stack-bearing hooks whose API snapshots are made by the game.
pub struct StackHooks {
    pub ingredient_test:
        fn(&LoopContext, &str, &horizon_core::nbt::Compound, &ItemStack, &mut bool),
    pub enchantments: fn(&ItemStack, Option<&Identifier>, &mut ItemEnchantments),
    pub attributes: fn(&ItemStack, &mut ItemAttributeModifiers),
}
static HOOKS: OnceLock<StackHooks> = OnceLock::new();
/// Install the game conversion callbacks once.
pub fn install(hooks: StackHooks) -> bool {
    HOOKS.set(hooks).is_ok()
}
pub(crate) fn ingredient_test(
    context: &LoopContext,
    kind: &str,
    data: &horizon_core::nbt::Compound,
    stack: &ItemStack,
    accept: &mut bool,
) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.ingredient_test)(context, kind, data, stack, accept);
    }
}
pub(crate) fn enchantments(
    stack: &ItemStack,
    target: Option<&Identifier>,
    value: &mut ItemEnchantments,
) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.enchantments)(stack, target, value);
    }
}
pub(crate) fn attributes(stack: &ItemStack, value: &mut ItemAttributeModifiers) {
    if let Some(hooks) = HOOKS.get() {
        (hooks.attributes)(stack, value);
    }
}

/// A listener's answer to `item_stack_merge`, converted back to engine stacks: the slot's new
/// stack and what stays of the incoming one (`None` when all of it moved).
pub type MergeAnswer = (ItemStack, Option<ItemStack>);
/// A listener's answer to `item_stack_split`, converted back to engine stacks: the part that
/// leaves and the part that stays.
pub type SplitAnswer = (ItemStack, ItemStack);
/// What a [`StackLotHooks`] callback gives back: `Ok(None)` when no listener answered, `Err`
/// with the reason when an answer could not become engine stacks.
pub type LotAnswer<T> = Result<Option<T>, String>;

/// The `item_stack_merge` and `item_stack_split` callbacks the game installs: each converts the
/// engine stacks to the mod API's, dispatches, and converts the answer back. The engine checks
/// the answer ([`merge`], [`split`]); without these callbacks, or without a listener, every join
/// and cut is vanilla's.
pub struct StackLotHooks {
    /// Whether a mod listens to `item_stack_merge`: asked before anything is copied.
    pub merge_listened: fn() -> bool,
    /// Ask the listeners to join `incoming` (the second stack) into `target` (the first) under
    /// `limit`: `Ok(None)` when none answered, `Err` with the reason when the answer could not
    /// become engine stacks.
    pub merge: fn(&Items, &ItemStack, &ItemStack, u32) -> LotAnswer<MergeAnswer>,
    /// Whether a mod listens to `item_stack_split`: asked before anything is copied.
    pub split_listened: fn() -> bool,
    /// Tell the listeners `original` (the first stack) was cut into `taken` and `remaining`:
    /// `Ok(None)` when they left both parts alone, `Err` with the reason when a changed part
    /// could not become an engine stack. A part a listener left alone comes back as the engine's.
    pub split: fn(&Items, &ItemStack, &ItemStack, &ItemStack) -> LotAnswer<SplitAnswer>,
}
static LOT_HOOKS: OnceLock<StackLotHooks> = OnceLock::new();
/// The first refused `item_stack_merge` answer was logged.
static MERGE_REFUSED: AtomicBool = AtomicBool::new(false);
/// The first refused `item_stack_split` answer was logged.
static SPLIT_REFUSED: AtomicBool = AtomicBool::new(false);

/// Install the `item_stack_merge` and `item_stack_split` callbacks once; a second installation
/// keeps the first and answers false.
pub fn install_lots(hooks: StackLotHooks) -> bool {
    LOT_HOOKS.set(hooks).is_ok()
}

/// Whether a mod listens to `item_stack_merge`: the one check a join site pays without one.
pub fn merge_listened() -> bool {
    LOT_HOOKS
        .get()
        .is_some_and(|hooks| (hooks.merge_listened)())
}

/// Whether a mod listens to `item_stack_split`: the one check a cut site pays without one.
pub fn split_listened() -> bool {
    LOT_HOOKS
        .get()
        .is_some_and(|hooks| (hooks.split_listened)())
}

/// Log the first refused answer of `hook`; later refusals are silent.
fn refused(logged: &AtomicBool, hook: &str, reason: &str) {
    if !logged.swap(true, Ordering::Relaxed) {
        log::warn!(
            "{hook}: a mod's answer was refused ({reason}); the stacks stay as vanilla leaves them. Later refusals are not logged."
        );
    }
}

/// `item_stack_merge`, where the engine would put `incoming` into a slot holding `target` and
/// vanilla's stacking test refuses only because their components differ. `limit` is the most
/// the slot may hold of `target`. The listeners' answer when one joined them and it holds: the
/// same item, at least one item moved, none made or lost, the slot's stack within `limit` and
/// its own size. None keeps vanilla's result: the stacks stay apart. Asks nothing for stacks of
/// different items, stacks vanilla stacks anyway, or a full slot.
pub fn merge(
    items: &Items,
    target: &ItemStack,
    incoming: &ItemStack,
    limit: u32,
) -> Option<MergeAnswer> {
    if target.item != incoming.item
        || target.count == 0
        || incoming.count == 0
        || target.count >= limit
        || target.same_item_same_components(incoming)
    {
        return None;
    }
    let hooks = LOT_HOOKS.get()?;
    if !(hooks.merge_listened)() {
        return None;
    }
    let answer = match (hooks.merge)(items, target, incoming, limit) {
        Ok(answer) => answer?,
        Err(reason) => {
            refused(&MERGE_REFUSED, "item_stack_merge", &reason);
            return None;
        }
    };
    match check_merge(items, target, incoming, limit, &answer) {
        Ok(()) => Some(answer),
        Err(reason) => {
            refused(&MERGE_REFUSED, "item_stack_merge", reason);
            None
        }
    }
}

/// Why a merge answer is refused, if it is.
fn check_merge(
    items: &Items,
    target: &ItemStack,
    incoming: &ItemStack,
    limit: u32,
    (merged, rest): &MergeAnswer,
) -> Result<(), &'static str> {
    if merged.item != target.item || rest.as_ref().is_some_and(|rest| rest.item != target.item) {
        return Err("it changes the item");
    }
    if rest.as_ref().is_some_and(|rest| rest.count == 0) {
        return Err("its rest is an empty stack");
    }
    let before = u64::from(target.count) + u64::from(incoming.count);
    let after = u64::from(merged.count) + rest.as_ref().map_or(0, |rest| u64::from(rest.count));
    if after != before {
        return Err("it makes or loses items");
    }
    if merged.count <= target.count {
        return Err("it moves no item");
    }
    if merged.count > limit || merged.count > crate::menu::item_max_stack(items, merged) {
        return Err("the slot's stack passes its limit");
    }
    Ok(())
}

/// `item_stack_split`, where the engine just cut a stack into `taken` and `remaining`, both
/// still copies of it with their counts. The listeners may rewrite both parts' components; an
/// answer that changes an item or a count is refused as a whole, and both parts keep the
/// original's components. Tells nothing for a part with no items.
pub fn split(items: &Items, taken: &mut ItemStack, remaining: &mut ItemStack) {
    if taken.count == 0 || remaining.count == 0 {
        return;
    }
    let Some(hooks) = LOT_HOOKS.get() else {
        return;
    };
    if !(hooks.split_listened)() {
        return;
    }
    debug_assert!(
        taken.same_item_same_components(remaining),
        "item_stack_split is told at the cut, while both parts are copies"
    );
    let Some(count) = taken.count.checked_add(remaining.count) else {
        return;
    };
    let mut original = remaining.clone();
    original.count = count;
    let (left, kept) = match (hooks.split)(items, &original, taken, remaining) {
        Ok(Some(answer)) => answer,
        Ok(None) => return,
        Err(reason) => {
            refused(&SPLIT_REFUSED, "item_stack_split", &reason);
            return;
        }
    };
    if left.item != original.item || kept.item != original.item {
        refused(&SPLIT_REFUSED, "item_stack_split", "it changes the item");
        return;
    }
    if left.count != taken.count || kept.count != remaining.count {
        refused(&SPLIT_REFUSED, "item_stack_split", "it changes a count");
        return;
    }
    *taken = left;
    *remaining = kept;
}

/// Cut `count` items off `stack` as vanilla's `ItemStack.split` does, telling `item_stack_split`
/// when `tell` and the cut leaves items on both sides; the part cut off.
pub fn cut(items: &Items, stack: &mut ItemStack, count: u32, tell: bool) -> ItemStack {
    let real = count.min(stack.count);
    let mut taken = stack.clone();
    taken.count = real;
    stack.count -= real;
    if tell {
        split(items, &mut taken, stack);
    }
    taken
}

/// A drag's share for one slot, cut from what the hand still holds (`rest`) and told to
/// `item_stack_split`: the slot's new stack. `existing` is what the slot holds (nothing, or the
/// dragged stack's components) and `vanilla` what it gets without a listener: the dragged stack
/// with the slot's new count. A share that joins the stack the slot already holds goes through
/// [`merge`] when the cut changed its components, with the slot's new count as the limit; a
/// join no listener makes whole keeps vanilla's stack. The counts are always vanilla's.
pub fn drag_share(
    items: &Items,
    existing: Option<&ItemStack>,
    rest: &mut ItemStack,
    vanilla: ItemStack,
) -> ItemStack {
    let have = existing.map_or(0, |existing| existing.count);
    let share = vanilla.count.saturating_sub(have);
    if share == 0 || share > rest.count {
        return vanilla;
    }
    let taken = if share == rest.count {
        // The hand's last items move whole: no cut.
        let all = rest.clone();
        rest.count = 0;
        all
    } else {
        cut(items, rest, share, true)
    };
    match existing {
        None => taken,
        Some(existing) if existing.same_item_same_components(&taken) => vanilla,
        Some(existing) => match merge(items, existing, &taken, vanilla.count) {
            Some((merged, None)) => merged,
            _ => vanilla,
        },
    }
}

#[cfg(test)]
#[path = "native_stack_hooks_tests.rs"]
pub(crate) mod lot_tests;
