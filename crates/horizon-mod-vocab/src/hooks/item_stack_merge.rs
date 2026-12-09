//! The `item_stack_merge` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The engine would put `incoming` into a slot holding `target`, a stack of the same item,
    /// but vanilla's stacking test (`ItemStack.isSameItemSameComponents`) refuses them because
    /// their components differ. `limit` is the most the slot may hold of `target` (the slot's
    /// limit and the stack's own size, the lower; for a drag, the slot's count after the drag),
    /// and `target` holds fewer. Left alone, `merged` stays `None` and the two stacks stay apart,
    /// as in vanilla. To join them, set `merged` to the slot's new stack and `rest` to what is
    /// left of `incoming` (`None` when all of it moves). The engine applies an answer whose
    /// stacks are `target`'s item, that moves at least one item, makes and loses none (`merged`
    /// and `rest` count what `target` and `incoming` counted) and keeps `merged` within `limit`
    /// and its own stack size; it refuses any other answer, logs the first refusal, and keeps
    /// both stacks as vanilla would. Asked on the server where a stack goes next to its like: a
    /// shift-click (`moveItemStackTo`) in a menu or a guest's container, `Inventory.add` in the
    /// menus (a swap's displaced stack, what a closing menu gives back), an item picked up from
    /// the ground, a hopper or hopper minecart inserting into a container (a crafter's output
    /// too), and a drag's share joining a slot after `item_stack_split` changed it. Not asked
    /// for a pickup click (`item_stacked_on_other` takes that), nor by commands, the anvil,
    /// trades, explosions, item entities merging or mod transactions, nor in a client's
    /// predicted menu: the server's slots reach it with the slot sync. Answer from the arguments
    /// alone and fast: an inventory asks once for each candidate slot, and hoppers ask every few
    /// ticks. Several listeners see each other's answer.
    #[notes = r#"## Joining stacks whose components differ

- **`item_stack_merge(target, incoming, limit, merged, rest)`** is asked only where vanilla would have stacked `incoming` onto `target` but `isSameItemSameComponents` refused because the components differ. Leaving `merged` at `None` keeps vanilla's result: the stacks stay apart.
- The answer is checked as a whole: `merged` and `rest` must be `target`'s item; `merged` must hold more than `target` (at least one item moves) and no more than `limit` or its own stack size; `merged.count() + rest.count()` must equal `target.count() + incoming.count()`. An answer that fails is refused, the first refusal is logged, and the slot and `incoming` stay as vanilla leaves them.
- Wired sites: shift-click in the menus (the host's, and the guests' crafting, station, trading and mount menus) and in a guest's container and inventory clicks; `Inventory.add` in the menus (a swap's displaced stack, what a closing menu gives back); ground pick-up, for the host and the guests; hoppers and hopper minecarts inserting into a container, a crafter's output included; a drag's share joining a slot that holds the dragged stack once `item_stack_split` changed the share. In `Inventory.add`, slots of identical components are filled first, as vanilla does, then the slots `item_stack_merge` joins, then an empty slot.
- Not asked: pickup clicks (`item_stacked_on_other`), commands (`/give`), the anvil, trades, explosions, item entities merging on the ground, mod transactions, and the game's other `Inventory.add` callers.
- A predicting client does not ask it: the server's slots are sent with the slot sync."#]
    #[hook(
        side = "server",
        contract = "listen",
        neoforge = "none (Horizon's own; vanilla stacks only identical components)",
        target = "mod_api::item::stack_merge::native_item_stack_merge"
    )]
    fn item_stack_merge();
}
