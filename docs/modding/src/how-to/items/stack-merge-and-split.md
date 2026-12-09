# Per-item data across stack joins and cuts

Vanilla stacks two stacks only when their components are identical (`isSameItemSameComponents`),
and a stack cut in two copies its components to both parts. A mod that keeps data per item inside
a stack's components, such as one date per food item, needs a say in both moments. Two
server-side listen hooks give it: `item_stack_merge` and `item_stack_split`. Without a listener
neither is asked, and every site behaves as vanilla does.

## `item_stack_merge`: joining stacks whose components differ

`item_stack_merge(target, incoming, limit, merged, rest)` is asked where the engine would put
`incoming` into a slot holding `target`, a stack of the same item, and vanilla refuses only because
the components differ. `limit` is the most the slot may hold of `target`: the slot's limit and the
stack's own size, the lower (for a drag, the slot's count after the drag).

- Leave `merged` at `None` and the stacks stay apart, as in vanilla.
- To join them, set `merged` to the slot's new stack and `rest` to what stays of `incoming`
  (`None` when all of it moves).
- The engine checks the answer as a whole. Both stacks must be `target`'s item; at least one
  item must move; `merged.count() + rest.count()` must equal `target.count() + incoming.count()`;
  `merged` must stay within `limit` and its own stack size. Any other answer is refused, the first
  refusal is logged, and both stacks stay as vanilla leaves them.

It is asked on the server at these sites:

- a shift-click (`moveItemStackTo`), in the host's menus, the guests' crafting, station, trading and
  mount menus, and a guest's container and inventory clicks;
- `Inventory.add` in the menus: a swap's displaced stack, what a closing menu gives back;
- an item picked up from the ground, by the host or a guest;
- a hopper or hopper minecart inserting into a container, a crafter's output included;
- a drag's share joining a slot that already holds the dragged stack, once `item_stack_split`
  changed the share's components.

In `Inventory.add` the slots of identical components are filled first, as vanilla does, then the
slots a listener joins, then an empty slot. Each slot is asked once per add.

## `item_stack_split`: cutting a stack in two

`item_stack_split(original, taken, remaining)` is told right after the engine cut `original` into
`taken`, the part that leaves, and `remaining`, the part that stays. Both arrive as copies of
`original` with the engine's counts, and both hold at least one item. A listener may rewrite either
part's components, damage included; the items and the counts stay the engine's. An answer that
changes an item or a count, or whose stack the game refuses, is refused as a whole: both parts
keep `original`'s components and the first refusal is logged.

It is told on the server at these cuts:

- dragging a stack over slots: one cut for each slot the drag fills, in slot order, the share
  leaving and the hand keeping the rest;
- throwing one item (`Q` on a slot, a right-click outside the window);
- a number key or off-hand swap into a slot that holds fewer than the stack;
- taking half a stack;
- a hopper or hopper minecart taking one item from a container (a transfer that fails puts the
  source stack back whole, as it was before the cut);
- the crafting grid's take and the crafter using up one item of each ingredient: the used item is
  `taken`.

The click sites are wired in the host's menus, the guests' menus and the host's own inventory
screen.

## What neither hook sees

Pickup clicks (taking a stack, placing one, swapping with the cursor) stay with
`item_stacked_on_other`, which already lets a mod take the click over. Commands (`/give`), the
anvil, trades, explosions, item entities merging on the ground, eating, the stonecutter, loom,
cartography, smithing and furnace inputs, the game's other `Inventory.add` callers and mod
transactions keep vanilla's rule. A drag over armour slots that an equipment part watches is not
told either.

## Prediction and the slot sync

Both hooks run where the authoritative inventory is: the integrated, LAN or dedicated server. A
client's predicted menu never asks them, so it predicts vanilla's copies. The server's answer to a
guest's click compares the client's claim by item and count only; while a mod listens to either
hook, it sends back every slot the click touched and the cursor (the whole menu for the crafting
table), so the client holds the server's components in the same tick. Station, trading and mount
menus send their whole content after each click anyway.

## Example: one date per item

The nutrition mod keeps a sorted list of dates in `minecraft:custom_data`, one per item, oldest
first. A join puts the incoming stack's oldest items into the slot and unions the lists; a cut hands
the oldest dates to the part that leaves. No date is ever invented or averaged, and the sum of the
lists stays the stack's count.

```rust,ignore
use mod_api::{Compound, Hooks, ItemStack, ItemStackMergeEvent, ItemStackSplitEvent, Tag};

/// The stack's dates, oldest first: `minecraft:custom_data`'s `lots`.
fn lots(stack: &ItemStack) -> Vec<i32> {
    let patch = stack.components().map(|c| c.as_nbt());
    match patch.and_then(|patch| patch.get(&"minecraft:custom_data".into())) {
        Some(Tag::Compound(data)) => match data.get(&"lots".into()) {
            Some(Tag::IntArray(dates)) => dates.clone(),
            _ => Vec::new(),
        },
        _ => Vec::new(),
    }
}

/// `stack` with `count` items and `dates`.
fn with_lots(stack: &ItemStack, count: u32, dates: &[i32]) -> ItemStack {
    let mut out = stack.clone();
    out.set_count(count).expect("a nonempty part");
    let mut patch: Compound = out.components().map(|c| c.as_nbt().clone()).unwrap_or_default();
    let data = Tag::compound([("lots", Tag::IntArray(dates.to_vec()))]);
    patch.insert("minecraft:custom_data".into(), data);
    out.set_components(patch).expect("a valid patch");
    out
}

struct Pantry;

#[mod_api::horizon_mod]
impl Hooks for Pantry {
    fn item_stack_merge(&self, event: &mut ItemStackMergeEvent<'_>) {
        // A mod that keeps other per-stack fields (how a food was preserved) answers only when
        // those agree, and leaves `merged` at `None` otherwise.
        let moved = event.incoming.count().min(event.limit - event.target.count());
        let incoming = lots(event.incoming);
        let (going, staying) = incoming.split_at((moved as usize).min(incoming.len()));
        let mut joined = lots(event.target);
        joined.extend_from_slice(going);
        joined.sort_unstable();
        let count = event.target.count() + moved;
        *event.merged = Some(with_lots(event.target, count, &joined));
        let left = event.incoming.count() - moved;
        *event.rest = (left > 0).then(|| with_lots(event.incoming, left, staying));
    }

    fn item_stack_split(&self, event: &mut ItemStackSplitEvent<'_>) {
        let all = lots(event.original);
        let cut = (event.taken.count() as usize).min(all.len());
        let (oldest, youngest) = all.split_at(cut);
        let (taken, remaining) = (event.taken.count(), event.remaining.count());
        *event.taken = with_lots(event.taken, taken, oldest);
        *event.remaining = with_lots(event.remaining, remaining, youngest);
    }
}
```

Eating is not a cut: a mod that wants the oldest item eaten reads the stack in
`living_entity_use_item_finish` and removes that date from the result it leaves.
