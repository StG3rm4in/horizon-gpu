//! The slots a mod adds to the survival inventory menu (window 0) after vanilla's 46: what one
//! takes, and where each player's slot keeps its stack (`Registrar::inventory_slot`).
use crate::MenuSlotPlace;

/// One slot a mod adds to the survival inventory menu (window 0), after vanilla's 46 slots and
/// those of the mods registered before it (`Registrar::inventory_slot`). A server and its client
/// use the mods' slots only when both register the same ones (key, tag, size, shift-click, in the
/// same order); else both keep vanilla's 46. The slot takes a click and a shift-click; number
/// keys, drags, double clicks, throws and creative copies do nothing on it.
#[derive(Clone, Debug, PartialEq, Eq, horizon_mod_api_macros::Wire)]
#[non_exhaustive]
pub struct InventorySlot {
    /// Its key: a namespaced id in the registering mod's own namespace
    /// (`bodyhealth:clothing/head`), unique among every mod's slots. The screen names the slot
    /// by it (`ScreensClientHost::set_inventory_slot_layout`).
    pub key: String,
    /// The item tag it takes, without `#` (`bodyhealth:clothing/head`), as each side's tags
    /// have it; None takes every item. On the server the storage behind it has the last word.
    pub accepts: Option<String>,
    /// The most items it holds, 1 to 99 (1 by default).
    pub max_stack: u8,
    /// Whether a shift-click on a stack of the inventory or the hotbar tries this slot first,
    /// while it is empty and takes the stack (true by default).
    pub quick_move: bool,
}

impl InventorySlot {
    /// The most slots the mods may add together.
    pub const MAX_SLOTS: usize = 64;

    /// Slot `key`, holding one item of any kind, which a shift-click tries first.
    pub fn new(key: impl Into<String>) -> Self {
        Self {
            key: key.into(),
            accepts: None,
            max_stack: 1,
            quick_move: true,
        }
    }

    /// The same slot, taking only the items of tag `tag` (without `#`).
    pub fn with_tag(mut self, tag: impl Into<String>) -> Self {
        self.accepts = Some(tag.into());
        self
    }

    /// The same slot, holding at most `max` items (1 to 99).
    pub fn with_max_stack(mut self, max: u8) -> Self {
        self.max_stack = max;
        self
    }

    /// The same slot, tried first by a shift-click from the inventory, or never.
    pub fn with_quick_move(mut self, quick_move: bool) -> Self {
        self.quick_move = quick_move;
        self
    }
}

/// Where each player's inventory slot keeps its stack: the storage it shows, read and written
/// through that storage's own handler, in the click's transaction, as a mod menu's backed slot is
/// (`PlayerRef::back_mod_menu_slots`). A closure `Fn(u128) -> Option<MenuSlotPlace>` is one. Asked
/// on the server for a player online there, before each click on their inventory menu, once a
/// second, and when the mod asks (`PlayerRef::refresh_inventory_slots`).
pub trait InventorySlotSource: Send + Sync + 'static {
    /// The storage `player`'s slot shows: in this version a `MenuSlotPlace::ModItem` (slot `slot`
    /// of the `ITEM_ITEMS` handler of the stack at the mod place `provider`/`key`); any other
    /// place, or None, leaves the slot showing nothing and taking nothing for that player.
    fn place(&self, player: u128) -> Option<MenuSlotPlace>;
}

impl<F> InventorySlotSource for F
where
    F: Fn(u128) -> Option<MenuSlotPlace> + Send + Sync + 'static,
{
    fn place(&self, player: u128) -> Option<MenuSlotPlace> {
        self(player)
    }
}
