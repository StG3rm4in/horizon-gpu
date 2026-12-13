//! The `craft_result` hook declaration (see `hooks/mod.rs`).

pub trait Hooks {
    /// On the authoritative server, after the recipe matcher and any `prepare_item_craft`
    /// fallback prepare a player's inventory or crafting-table result, including recipe placement
    /// and each shift-click repeat, or before a redstone crafter crafts. `player` is the UUID
    /// (None for a crafter), `pos` is the table or crafter position (None for an inventory grid),
    /// and `recipe` is the qualified matched recipe ID, if any. The read-only `grid` has
    /// `width` by `height` stacks in slot order, with None for each empty slot. `prepared`
    /// holds the original result, which may be empty. Return None to pass, Some(Some(stack)) to
    /// give that stack to the player or eject it from the crafter, or Some(None) to refuse. An
    /// empty result hides the output and prevents taking or consuming anything, and a crafter
    /// plays its usual failure event. Successful crafts keep the recipe's input consumption,
    /// remainders and `item_stack_split` notifications. The hook has a read-only host and may
    /// run repeatedly while a menu is computing its result.
    #[hook(
        side = "server",
        contract = "replace",
        out = "result",
        host = "read",
        target = "horizon_client::game::native_hooks::base::Game<'_>::native_craft_result"
    )]
    fn craft_result(
        player: Option<u128>,
        pos: Option<[i32; 3]>,
        recipe: Option<String>,
        width: usize,
        height: usize,
        grid: &[Option<ItemStack>],
        prepared: &Option<ItemStack>,
        result: &mut Option<Option<ItemStack>>,
    );
}
