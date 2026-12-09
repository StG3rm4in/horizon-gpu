//! The `item_stack_split` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The engine cut `original` into `taken`, the part that leaves, and `remaining`, the part
    /// that stays, each with `original`'s components, as vanilla copies them. Both parts hold at
    /// least one item, and their counts add up to `original`'s. Rewrite the components (damage
    /// included) of either part, and the engine keeps them; the item and the counts stay the
    /// engine's. An answer that changes a part's item or count, or that the stack boundary
    /// refuses, is refused as a whole: the first refusal is logged and both parts keep
    /// `original`'s components. Told on the server, at the cut, before the parts go anywhere:
    /// dragging a stack over slots (one cut for each slot it fills, the share leaving and the
    /// hand keeping the rest), throwing one item out of a slot or the hand, a number key or
    /// off-hand swap into a slot that holds fewer than the stack, taking half a stack, a hopper
    /// or hopper minecart taking one item, and the crafting grid and the crafter using up one
    /// item of each ingredient (the used item is `taken`). Not told for a whole stack moving,
    /// nor by commands, the anvil, trades, explosions or mod transactions, nor in a client's
    /// predicted menu: the server's parts reach it with the slot sync. Answer from the arguments
    /// alone and fast. Several listeners see each other's answer.
    #[notes = r#"## Cutting a stack in two

- **`item_stack_split(original, taken, remaining)`** follows a cut the engine made: `taken` and `remaining` arrive as copies of `original` with the engine's counts. A listener may rewrite either part's components, damage included; the item and both counts are the engine's.
- An answer that changes an item or a count, or whose stack the game refuses (an invalid component value, a count above the part's own stack size once rewritten), is refused as a whole: both parts keep `original`'s components and the first refusal is logged.
- Wired sites, in the menus (the host's, and the guests' crafting, station, trading and mount menus) and in a guest's container and inventory clicks: drag distribution (each filled slot is one cut, in slot order), throwing one item (`Q` on a slot, a right-click outside the window), number key and off-hand swaps into a slot that holds fewer, taking half a stack (the host's own inventory screen too). Elsewhere: a hopper or hopper minecart taking one item (a transfer that fails puts the source stack back whole), the crafting grid's take (the host's own inventory screen too) and the crafter using up its ingredients, where the used item is `taken`.
- Not told: a whole stack moving, placing one item with a right-click (`item_stacked_on_other`), a drag over armour slots that an equipment part watches, the stonecutter, loom, cartography and smithing inputs, the furnace, the anvil, trades, eating, commands, explosions and mod transactions.
- A predicting client does not tell it: the server's slots are sent with the slot sync."#]
    #[hook(
        side = "server",
        contract = "listen",
        neoforge = "none (Horizon's own; vanilla copies the components to both parts)",
        target = "mod_api::item::stack_merge::native_item_stack_split"
    )]
    fn item_stack_split();
}
