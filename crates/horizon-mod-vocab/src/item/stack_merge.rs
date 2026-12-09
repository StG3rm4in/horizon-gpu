//! The targets of `item_stack_merge` and `item_stack_split`: the engine joining two stacks of
//! one item whose components differ, and cutting a stack in two.
use crate::item::item_stack::ItemStack;
#[allow(unused_imports)]
use crate::*;

/// `item_stack_merge`: `incoming` would go into a slot holding `target`, a stack of the same
/// item whose components differ, and the slot may hold up to `limit`. `merged` and `rest`
/// arrive `None`; a listener that joins the stacks sets `merged` to the slot's new stack and
/// `rest` to what stays of `incoming`. The game checks the answer before applying it.
#[inline(never)]
pub fn native_item_stack_merge(
    target: &ItemStack,
    incoming: &ItemStack,
    limit: u32,
    merged: &mut Option<ItemStack>,
    rest: &mut Option<ItemStack>,
) {
    crate::dispatch_item_stack_merge(target, incoming, limit, merged, rest);
}

/// `item_stack_split`: the game cut `original` into `taken` and `remaining`, both arriving as
/// copies of `original` with the game's counts. A listener may rewrite either part's
/// components; the game checks that items and counts are unchanged before keeping them.
#[inline(never)]
pub fn native_item_stack_split(
    original: &ItemStack,
    taken: &mut ItemStack,
    remaining: &mut ItemStack,
) {
    crate::dispatch_item_stack_split(original, taken, remaining);
}
