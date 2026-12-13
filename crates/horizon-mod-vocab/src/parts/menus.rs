use super::*;

// no wire: frozen registration storage; each boundary value has its own Wire derive.
#[derive(Clone)]
pub(crate) struct MenuBookDeclaration {
    pub(crate) owner: &'static str,
    pub(crate) book: crate::RecipeBookTypeKey,
    pub(crate) recipe_type: String,
    pub(crate) layout: crate::RecipeBookLayout,
    pub(crate) screen: crate::Screen,
}

impl HookParts {
    pub(crate) fn menu<'k>(
        &self,
        id: impl FnOnce() -> Option<&'k str>,
    ) -> &[Attached<dyn MenuPart>] {
        attached(&self.menus, id)
    }
}

/// Whether the Parts attached to the menu type `menu` subscribe to `hook`; the game
/// asks once when a menu opens, so a menu with none skips the hook while it is open.
pub fn menu_listens(hook: HookId, menu: &str) -> bool {
    if !has_part_hook(hook) {
        return false;
    }
    parts(hook, "menu routing")
        .for_hook(hook)
        .is_some_and(|table| !table.menu(|| Some(menu)).is_empty())
}

// no wire: process-local registration storage holds a trait object and the owning mod's identity.
/// An inventory slot a mod registered, as the game reads it ([`inventory_slots`]).
#[derive(Clone)]
// exhaustive: its fields are private, so mods cannot build or destructure it
pub struct InventorySlotPart {
    pub(crate) mod_id: &'static str,
    pub(crate) mod_index: usize,
    pub(crate) slot: crate::InventorySlot,
    pub(crate) source: Arc<dyn crate::InventorySlotSource>,
}

impl InventorySlotPart {
    /// The registrar's record of `slot` for mod `mod_id` (the `mod_index`-th in dispatch order).
    #[doc(hidden)]
    pub fn new(
        mod_id: &'static str,
        mod_index: usize,
        slot: crate::InventorySlot,
        source: Arc<dyn crate::InventorySlotSource>,
    ) -> Self {
        Self {
            mod_id,
            mod_index,
            slot,
            source,
        }
    }
    /// The slot, as its mod registered it.
    pub fn slot(&self) -> &crate::InventorySlot {
        &self.slot
    }
    /// Where each player's slot keeps its stack.
    pub fn source(&self) -> &dyn crate::InventorySlotSource {
        &*self.source
    }
    /// The mod that registered it.
    pub fn mod_id(&self) -> &'static str {
        self.mod_id
    }
    /// Whether its mod is enabled: a disabled mod's slot shows nothing and takes nothing.
    pub fn enabled(&self) -> bool {
        crate::mod_index_on(self.mod_index)
    }
}

/// The survival inventory's slots the mods registered, in the menu's order: after vanilla's 46,
/// the mods in their dispatch order, each mod's slots in its registration order.
pub fn inventory_slots() -> &'static [InventorySlotPart] {
    installed().map_or(&[], |installed| &installed.keys.inventory_slots)
}

impl dyn Registrar + '_ {
    /// Add `slot` to the survival inventory menu (window 0), after vanilla's 46 slots and those of
    /// the mods registered before; `source` says where each player's slot keeps its stack
    /// (`InventorySlotSource`). Refused, and the game's loading with it, for a key outside the
    /// mod's namespace or given twice, a size outside 1 to 99, a tag that is not a namespaced
    /// name, or more than `InventorySlot::MAX_SLOTS` slots in all.
    pub fn inventory_slot(
        &mut self,
        slot: crate::InventorySlot,
        source: impl crate::InventorySlotSource,
    ) -> Result<(), String> {
        self.register_inventory_slot(slot, Arc::new(source))
    }
    /// Attach `part` to the mod menu type `menu`.
    pub fn menu_part<P: MenuPart>(&mut self, menu: &str, part: P) {
        self.attach_menu_part(menu, type_name::<P>(), Arc::new(part));
    }
}

/// Registrar operations for menus.
pub trait MenusRegistrar {
    /// Declare this menu's book, authoritative recipe type and destination roles.
    /// The menu remains content-owned; loading checks these roles against its
    /// actual container slots and crafting declaration. `screen` is the existing
    /// typed screen value, frozen here: mapped slots need finite coordinates and
    /// its book must equal `book`. This screen owns client geometry and server
    /// hidden-slot policy; these menus do not call the dynamic screen hook.
    /// This does not turn display candidates into ingredient predicates.
    /// Invalid ownership, unknown books, duplicate menus or malformed screen
    /// geometry refuse installation, even when the caller ignores the error.
    fn menu_recipe_book(
        &mut self,
        menu: &str,
        book: &crate::RecipeBookTypeKey,
        recipe_type: &str,
        layout: crate::RecipeBookLayout,
        screen: crate::Screen,
    ) -> Result<(), String>;
    /// Attach `part`, of kind `kind`, to the mod menu type `menu`.
    fn attach_menu_part(&mut self, menu: &str, kind: &'static str, part: Arc<dyn MenuPart>);
    /// Add `slot` to the survival inventory menu (window 0), its stack kept where `source` says
    /// for each player (`Registrar::inventory_slot`).
    ///
    /// Not on wasm: InventorySlotSource is a native trait object; a wasm mod does not register
    /// inventory slots in this version.
    fn register_inventory_slot(
        &mut self,
        slot: crate::InventorySlot,
        source: Arc<dyn crate::InventorySlotSource>,
    ) -> Result<(), String>;
}
