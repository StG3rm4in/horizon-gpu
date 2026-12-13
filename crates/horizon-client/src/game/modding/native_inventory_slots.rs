//! The slots mods add to the survival inventory after vanilla's 46 (`Registrar::inventory_slot`,
//! `horizon_client::menu::extra`), on the game's side (the study's UI-4 A). Their stacks live
//! where each mod keeps them (`InventorySlotSource`, a `MenuSlotPlace::ModItem`), read and written
//! through that storage's own handler:
//! - a server (dedicated, or a LAN host for its guests) mirrors each guest's slots on the guest
//!   (`Guest::extra_slots`), which the inventory menu's sync sends; it reads them again before
//!   each click on the inventory menu, once a second, and when a mod asks
//!   (`player_refresh_inventory_slots`), and writes what a click changed there in one
//!   transaction, or undoes the whole click and sends the inventory menu again;
//! - a client of a server keeps what the server sent (`InventorySlots::stacks`), and its menu
//!   engine predicts a click on them as the server runs it (`menu_session`);
//! - a world of the window's own (single player, a LAN host's own player) reads them from their
//!   storage each tick its survival inventory is open, and writes a click's changes the same way.
//!
//! The mods place the slots on the survival inventory's screen (`set_inventory_slot_layout`):
//! the same rectangles are drawn, hovered, clicked and kept out of the outside-click test, with the
//! mod's panel around them. A game whose mods add no slot leaves every path at its first check.
use super::Game;
use super::api_values::{TryIntoApi, TryIntoEngine};
use horizon_client::items::ItemStack;
use horizon_client::lan::guest::Guest;
use horizon_client::menu::extra::{self as extra_slots, ExtraSlot, FIRST};
use horizon_client::menu::{Kind, Menu};
use mod_api::{
    HostTransaction, ItemPlace, ItemResource, MenuSlotBacking, MenuSlotPlace, ServerHost,
};
use std::cell::RefCell;
use std::collections::HashSet;
use std::sync::Arc;

/// The client's screen slot of the first slot a mod added (`slot_mut`, `slot_view`): past every
/// other range (the creative tab's display slots end at 945).
pub(in crate::game) const EXTRA_SLOT_BASE: usize = 1000;
/// A guest's slots are read again once every this many server ticks.
const SWEEP_TICKS: u32 = 20;

/// Where a mod shows one of the slots on the survival inventory's screen.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shown {
    /// The top left of its 16 x 16 box, from the inventory panel's corner; None hides it.
    at: Option<[f32; 2]>,
    /// The mod's panel around it, `[x, y, width, height]` from the same corner.
    panel: Option<[f32; 4]>,
}

/// The game's own state of the slots the mods added.
#[derive(Default)]
pub(in crate::game) struct InventorySlots {
    /// What the slots hold on this client, by index: the server's sync, or their storage's.
    stacks: Vec<Option<ItemStack>>,
    /// Where the mods show each slot, by index; set from the screen hooks, whose host is shared.
    layout: RefCell<Vec<Shown>>,
    /// The server ticks counted for the guests' sweep.
    sweep: u32,
    /// The guests whose slots were read since they joined.
    read: HashSet<u32>,
}

/// Where the slots `layout` shows are on the window, from an inventory panel whose top left is
/// `origin`: each shown slot's 18 x 18 frame, then the mod's panel around it the first time it
/// comes (a mod's slots share theirs), in the slots' order.
fn shown_areas(layout: &[Shown], (ox, oy): (f32, f32)) -> Vec<[f32; 4]> {
    let mut areas: Vec<[f32; 4]> = Vec::new();
    for shown in layout {
        let Some([x, y]) = shown.at else {
            continue;
        };
        let frame = [x - 1.0, y - 1.0, 18.0, 18.0];
        for [dx, dy, w, h] in std::iter::once(frame).chain(shown.panel) {
            let area = [ox + dx, oy + dy, w, h];
            if !areas.contains(&area) {
                areas.push(area);
            }
        }
    }
    areas
}

/// The storage `uuid`'s slot `k` shows, as an item place: slot `slot` of the container of the
/// stack at the mod place, that slot only. None while the slot's mod is disabled, gives no place
/// for them, or names a kind of place the inventory slots do not take in this version.
fn slot_place(uuid: u128, k: usize) -> Option<ItemPlace> {
    let part = mod_api::__private::inventory_slots().get(k)?;
    if !part.enabled() {
        return None;
    }
    match part.source().place(uuid)? {
        MenuSlotPlace::ModItem {
            provider,
            key,
            slot,
        } => Some(ItemPlace::Strict(Box::new(ItemPlace::Nested {
            parent: Box::new(ItemPlace::Mod { provider, key }),
            slot,
        }))),
        _ => None,
    }
}

/// A guest's player state before a click on their inventory menu, to undo it.
struct Saved {
    inventory: Vec<Option<ItemStack>>,
    armor: [Option<ItemStack>; 4],
    offhand: Option<ItemStack>,
    carried: Option<ItemStack>,
    craft_grid: [Option<ItemStack>; 4],
    craft_result: Option<ItemStack>,
}

/// A click on a guest's inventory menu that has slots the mods added: their stacks as read just
/// before it, their rules, and the guest as they were.
pub(in crate::game) struct GuestSlotsClick {
    rules: Arc<[ExtraSlot]>,
    stacks: Vec<Option<ItemStack>>,
    saved: Saved,
}

impl GuestSlotsClick {
    /// The slots' stacks into the click's menu.
    pub(in crate::game) fn load(&self, menu: &mut Menu) {
        for (k, stack) in self.stacks.iter().enumerate() {
            menu.load_slot(FIRST + k, stack.clone());
        }
    }

    /// The slots' stacks as the click left them.
    pub(in crate::game) fn read(&self, menu: &Menu) -> Vec<Option<ItemStack>> {
        (0..self.stacks.len())
            .map(|k| menu.slot(FIRST + k).cloned())
            .collect()
    }
}

/// The inventory menu a guest's click runs on: vanilla's 46 slots, then those of `click`.
pub(in crate::game) fn inventory_menu(click: Option<&GuestSlotsClick>) -> Menu {
    match click {
        Some(click) => Menu::inventory(click.rules.clone()),
        None => Menu::new(Kind::Inventory),
    }
}

/// How many slots [`inventory_menu`] has.
pub(in crate::game) fn menu_size(click: Option<&GuestSlotsClick>) -> usize {
    FIRST + click.map_or(0, |click| click.stacks.len())
}

impl Game<'_> {
    // ---- the slots this game's own screen shows ----

    /// How many slots the mods added this game's survival inventory has: as many as the client
    /// and its server agreed on, every registered one in a world of the window's own.
    pub(in crate::game) fn inventory_extra_count(&self) -> usize {
        match &self.remote {
            Some(remote) => usize::from(remote.registries.inventory_slots),
            None => mod_api::__private::inventory_slots().len(),
        }
    }

    /// The rules of this game's slots, None with none.
    pub(in crate::game) fn inventory_extra_rules(&self) -> Option<Arc<[ExtraSlot]>> {
        let count = self.inventory_extra_count();
        (count > 0).then(|| extra_slots::rules(count))
    }

    /// The screen slots of this game's slots, in the menu's order.
    pub(in crate::game) fn inventory_extra_game_slots(&self) -> Vec<usize> {
        (0..self.inventory_extra_count())
            .map(|k| EXTRA_SLOT_BASE + k)
            .collect()
    }

    /// The screen slot of the inventory menu's wire slot `slot`, for a slot a mod added.
    pub(in crate::game) fn inventory_extra_screen_slot(
        &self,
        menu: &str,
        slot: i32,
    ) -> Option<usize> {
        (menu == "inventory").then_some(())?;
        let k = usize::try_from(slot).ok()?.checked_sub(FIRST)?;
        (k < self.inventory_extra_count()).then_some(EXTRA_SLOT_BASE + k)
    }

    /// [`Self::inventory_extra_screen_slot`] back.
    pub(in crate::game) fn inventory_extra_slot_index(
        &self,
        menu: &str,
        internal: usize,
    ) -> Option<usize> {
        (menu == "inventory").then_some(())?;
        let k = internal.checked_sub(EXTRA_SLOT_BASE)?;
        (k < self.inventory_extra_count()).then_some(FIRST + k)
    }

    /// What screen slot `i`, a slot a mod added, holds on this client.
    pub(in crate::game) fn inventory_extra_stack(&self, i: usize) -> Option<ItemStack> {
        let k = i.checked_sub(EXTRA_SLOT_BASE)?;
        self.inventory_slots.stacks.get(k).cloned().flatten()
    }

    /// Screen slot `i`'s place in this client's copy, made when it is not there yet.
    pub(in crate::game) fn inventory_extra_stack_mut(
        &mut self,
        i: usize,
    ) -> &mut Option<ItemStack> {
        let k = i.saturating_sub(EXTRA_SLOT_BASE);
        let stacks = &mut self.inventory_slots.stacks;
        if stacks.len() <= k {
            stacks.resize(k + 1, None);
        }
        &mut stacks[k]
    }

    /// Whether the open screen is the survival inventory, the one screen that shows the slots.
    pub(in crate::game) fn inventory_extras_on_screen(&self) -> bool {
        self.screen == super::Screen::Inventory
            && self.container.is_none()
            && self.craft_size == 2
            && self.station.is_none()
            && !self.mount_active()
            && self.native_screen_slots().is_none()
    }

    /// The screen slots of the slots shown now, for `slots`.
    pub(in crate::game) fn inventory_extra_shown(&self) -> Vec<usize> {
        if !self.inventory_extras_on_screen() {
            return Vec::new();
        }
        let count = self.inventory_extra_count();
        self.inventory_slots
            .layout
            .borrow()
            .iter()
            .take(count)
            .enumerate()
            .filter(|(_, shown)| shown.at.is_some())
            .map(|(k, _)| EXTRA_SLOT_BASE + k)
            .collect()
    }

    /// How many [`Self::inventory_extra_shown`] lists, counted without building the list.
    pub(in crate::game) fn inventory_extra_shown_count(&self) -> usize {
        if !self.inventory_extras_on_screen() {
            return 0;
        }
        let count = self.inventory_extra_count();
        self.inventory_slots
            .layout
            .borrow()
            .iter()
            .take(count)
            .filter(|shown| shown.at.is_some())
            .count()
    }

    /// Where screen slot `i`, a slot a mod added, is from the inventory panel's corner; far off
    /// the screen while it is hidden.
    pub(in crate::game) fn inventory_extra_position(&self, i: usize) -> (f32, f32) {
        let k = i.saturating_sub(EXTRA_SLOT_BASE);
        let at = self
            .inventory_slots
            .layout
            .borrow()
            .get(k)
            .and_then(|shown| shown.at);
        at.map_or((-10_000.0, -10_000.0), |[x, y]| (x, y))
    }

    /// Whether `at` (GUI pixels) is over a slot shown now, or over the mod's panel around one: a
    /// click there is inside the window (`clicked_outside`).
    pub(in crate::game) fn inventory_extra_contains(
        &self,
        batch: &super::HudBatch,
        at: (f32, f32),
    ) -> bool {
        if !self.inventory_extras_on_screen() {
            return false;
        }
        let (ox, oy) = self.inventory_origin(batch);
        let inside = |[x, y, w, h]: [f32; 4]| {
            at.0 >= ox + x && at.0 < ox + x + w && at.1 >= oy + y && at.1 < oy + y + h
        };
        let count = self.inventory_extra_count();
        self.inventory_slots
            .layout
            .borrow()
            .iter()
            .take(count)
            .any(|shown| match shown.at {
                Some([x, y]) => {
                    inside([x - 1.0, y - 1.0, 18.0, 18.0]) || shown.panel.is_some_and(inside)
                }
                None => false,
            })
    }

    /// Where the slots shown now are on the window, in GUI pixels (`[x, y, width, height]`): each
    /// slot's 18 x 18 frame, then the mod's panel around it, the same rectangles
    /// [`Self::inventory_extra_contains`] counts inside the window; none off the survival
    /// inventory. The screen's extra areas (`screen_extra_areas`), which a recipe viewer keeps
    /// clear of.
    pub(in crate::game) fn inventory_extra_areas(&self, batch: &super::HudBatch) -> Vec<[f32; 4]> {
        if !self.inventory_extras_on_screen() {
            return Vec::new();
        }
        let origin = self.inventory_origin(batch);
        let count = self.inventory_extra_count();
        let layout = self.inventory_slots.layout.borrow();
        shown_areas(&layout[..count.min(layout.len())], origin)
    }

    /// A digest of where the slots are shown, for the screen build to see them move.
    pub(in crate::game) fn inventory_extra_layout_revision(&self) -> u64 {
        use std::hash::{Hash, Hasher};
        let count = self.inventory_extra_count();
        if count == 0 {
            return 0;
        }
        let mut hash = std::collections::hash_map::DefaultHasher::new();
        self.inventory_extras_on_screen().hash(&mut hash);
        for shown in self.inventory_slots.layout.borrow().iter().take(count) {
            shown.at.is_some().hash(&mut hash);
            for value in shown
                .at
                .iter()
                .flatten()
                .chain(shown.panel.iter().flatten())
            {
                value.to_bits().hash(&mut hash);
            }
        }
        hash.finish()
    }

    /// `set_inventory_slot_layout`: slot `key` shown at `at` (or hidden), with the mod's `panel`
    /// around it. False, and nothing kept, for a key no slot of this game has or non-finite
    /// numbers.
    pub(in crate::game) fn set_inventory_slot_layout(
        &self,
        key: &str,
        at: Option<[f32; 2]>,
        panel: Option<[f32; 4]>,
    ) -> bool {
        let count = self.inventory_extra_count();
        let Some(k) = mod_api::__private::inventory_slots()
            .iter()
            .take(count)
            .position(|part| part.slot().key == key)
        else {
            return false;
        };
        let finite = |values: &[f32]| values.iter().all(|value| value.is_finite());
        if at.is_some_and(|at| !finite(&at))
            || panel.is_some_and(|panel| !finite(&panel) || panel[2] < 0.0 || panel[3] < 0.0)
        {
            return false;
        }
        let Ok(mut layout) = self.inventory_slots.layout.try_borrow_mut() else {
            return false;
        };
        if layout.len() <= k {
            layout.resize(k + 1, Shown::default());
        }
        layout[k] = Shown { at, panel };
        true
    }

    // ---- the storage ----

    /// `uuid`'s first `count` slots, as their storage holds them now.
    fn read_inventory_slots(&mut self, uuid: u128, count: usize) -> Vec<Option<ItemStack>> {
        let mut stacks = Vec::with_capacity(count);
        for k in 0..count {
            let stack = match slot_place(uuid, k) {
                Some(place) => {
                    let host: &mut dyn ServerHost = self;
                    place.stack(host)
                }
                None => None,
            };
            stacks.push(stack.and_then(|stack| stack.try_into_engine(self.items()).ok()));
        }
        stacks
    }

    /// Writes what changed in `uuid`'s slots (`(index, was, now)`) through their storage, in one
    /// transaction: true when all of it went, false, and nothing changed, when the storage
    /// refused any of it.
    fn write_inventory_slots(
        &mut self,
        uuid: u128,
        changes: &[(usize, Option<ItemStack>, Option<ItemStack>)],
    ) -> bool {
        type Write = (
            ItemPlace,
            Option<mod_api::ItemStack>,
            Option<mod_api::ItemStack>,
        );
        let mut writes: Vec<Write> = Vec::with_capacity(changes.len());
        for (k, was, now) in changes {
            let Some(place) = slot_place(uuid, *k) else {
                return false;
            };
            let was = match was.as_ref().map(TryIntoApi::try_into_api).transpose() {
                Ok(was) => was,
                Err(_) => return false,
            };
            let now = match now.as_ref().map(TryIntoApi::try_into_api).transpose() {
                Ok(now) => now,
                Err(_) => return false,
            };
            writes.push((place, was, now));
        }
        let host: &mut dyn ServerHost = self;
        host.transaction(|host, tx| {
            for (place, was, now) in &writes {
                if let Some(was) = was {
                    let count = was.count();
                    if place.extract(host, tx, &ItemResource::of(was), count) != count {
                        return Err(());
                    }
                }
                if let Some(now) = now {
                    let count = now.count();
                    if place.insert(host, tx, &ItemResource::of(now), count) != count {
                        return Err(());
                    }
                }
            }
            Ok(())
        })
        .is_ok()
    }

    // ---- a server's guests ----

    /// Reads guest `conn`'s slots from their storage into the guest (`Guest::extra_slots`); the
    /// inventory menu's sync sends what changed. Their stacks, None for a guest without slots.
    pub(in crate::game) fn refresh_guest_inventory_slots(
        &mut self,
        conn: u32,
    ) -> Option<Vec<Option<ItemStack>>> {
        let (uuid, count) = {
            let guest = self.lan.as_ref()?.hub.guest(conn)?;
            (guest.uuid, guest.extra_slots.len())
        };
        if count == 0 {
            return None;
        }
        let stacks = self.read_inventory_slots(uuid, count);
        self.lan.as_mut()?.hub.update_guest(conn, |guest| {
            for (shown, stack) in guest.extra_slots.iter_mut().zip(&stacks) {
                if *shown != *stack {
                    shown.clone_from(stack);
                }
            }
        });
        self.inventory_slots.read.insert(conn);
        Some(stacks)
    }

    /// The start of a click on guest `conn`'s inventory menu (`lan_inventory_click`): their slots
    /// read from their storage, and the guest as they are. None for a guest without slots (no mod
    /// adds one, or their client did not agree), whose click is vanilla's.
    pub(in crate::game) fn guest_slots_click_start(
        &mut self,
        conn: u32,
    ) -> Option<GuestSlotsClick> {
        if mod_api::__private::inventory_slots().is_empty() {
            return None;
        }
        let stacks = self.refresh_guest_inventory_slots(conn)?;
        let guest = self.lan.as_ref()?.hub.guest(conn)?;
        Some(GuestSlotsClick {
            rules: extra_slots::rules(stacks.len()),
            stacks,
            saved: Saved {
                inventory: guest.inventory.clone(),
                armor: guest.armor.clone(),
                offhand: guest.offhand.clone(),
                carried: guest.carried.clone(),
                craft_grid: guest.craft_grid.clone(),
                craft_result: guest.craft_result.clone(),
            },
        })
    }

    /// The end of such a click, its menu's slots `after` it: what it changed there written
    /// through their storage in one transaction. When the storage refuses, the whole click is
    /// undone (the guest's inventory, armour, off hand, crafting grid and cursor as they were,
    /// their slots read again) and the client is sent the inventory menu again: false.
    pub(in crate::game) fn guest_slots_click_end(
        &mut self,
        conn: u32,
        click: GuestSlotsClick,
        after: Vec<Option<ItemStack>>,
    ) -> bool {
        let Some(uuid) = self
            .lan
            .as_ref()
            .and_then(|lan| Some(lan.hub.guest(conn)?.uuid))
        else {
            return false;
        };
        let changes: Vec<_> = click
            .stacks
            .iter()
            .zip(&after)
            .enumerate()
            .filter(|(_, (was, now))| was != now)
            .map(|(k, (was, now))| (k, was.clone(), now.clone()))
            .collect();
        if changes.is_empty() || self.write_inventory_slots(uuid, &changes) {
            if let Some(lan) = self.lan.as_mut() {
                lan.hub
                    .update_guest(conn, |guest| guest.extra_slots = after);
            }
            return true;
        }
        let Saved {
            inventory,
            armor,
            offhand,
            carried,
            craft_grid,
            craft_result,
        } = click.saved;
        if let Some(lan) = self.lan.as_mut() {
            lan.hub.update_guest(conn, |guest| {
                guest.inventory = inventory;
                guest.armor = armor;
                guest.offhand = offhand;
                guest.carried = carried;
                guest.craft_grid = craft_grid;
                guest.craft_result = craft_result;
            });
        }
        self.refresh_guest_inventory_slots(conn);
        if let Some(lan) = self.lan.as_mut()
            && let Some(gi) = lan.hub.guests.connection_index(conn)
        {
            lan.hub.send_inventory(gi);
        }
        false
    }

    /// Each server tick (`tick_guests`): the slots of a guest not read since they joined at once,
    /// and every guest's once a second, spread over the ticks.
    pub(in crate::game) fn lan_inventory_slots_tick(&mut self) {
        if mod_api::__private::inventory_slots().is_empty() {
            return;
        }
        self.inventory_slots.sweep = self.inventory_slots.sweep.wrapping_add(1);
        let tick = self.inventory_slots.sweep;
        let Some(lan) = self.lan.as_ref() else {
            return;
        };
        let read = &self.inventory_slots.read;
        let due: Vec<u32> = lan
            .hub
            .guests
            .iter()
            .filter(|guest| {
                !guest.extra_slots.is_empty()
                    && (!read.contains(&guest.conn)
                        || guest.conn.wrapping_add(tick) % SWEEP_TICKS == 0)
            })
            .map(|guest| guest.conn)
            .collect();
        let present: HashSet<u32> = lan.hub.guests.iter().map(|guest| guest.conn).collect();
        self.inventory_slots
            .read
            .retain(|conn| present.contains(conn));
        for conn in due {
            self.refresh_guest_inventory_slots(conn);
        }
    }

    /// The storage inventory menu slot `slot` of `guest` shows, for a slot a mod added
    /// (`menu_slot_backing`).
    pub(in crate::game) fn inventory_slot_backing(
        guest: &Guest,
        slot: usize,
    ) -> Option<MenuSlotBacking> {
        let k = slot.checked_sub(FIRST)?;
        (k < guest.extra_slots.len()).then_some(())?;
        let part = mod_api::__private::inventory_slots().get(k)?;
        part.enabled().then_some(())?;
        Some(MenuSlotBacking::Place(part.source().place(guest.uuid)?))
    }

    /// `player_refresh_inventory_slots`: the player's slots read from their storage now.
    pub(in crate::game) fn player_refresh_inventory_slots(
        &mut self,
        player: mod_api::PlayerRef,
    ) -> bool {
        let uuid = player.uuid();
        if let Some(conn) = self.native_conn(uuid)
            && self.refresh_guest_inventory_slots(conn).is_some()
        {
            return true;
        }
        if self.remote.is_none() && self.own_uuid() == uuid && self.inventory_extra_count() > 0 {
            self.local_inventory_slots_refresh();
            return true;
        }
        false
    }

    // ---- a world of the window's own ----

    /// The window's own player's slots read from their storage (single player, a LAN host's own
    /// player); not on a client of a server, nor while a guest's turn is swapped in.
    pub(in crate::game) fn local_inventory_slots_refresh(&mut self) {
        if self.remote.is_some() || self.lan_acting_uuid.is_some() {
            return;
        }
        let count = self.inventory_extra_count();
        if count == 0 {
            return;
        }
        let uuid = self.own_uuid();
        if uuid == 0 {
            return;
        }
        let stacks = self.read_inventory_slots(uuid, count);
        self.inventory_slots.stacks = stacks;
    }

    /// Each client tick: while the survival inventory is open, the window's own player's slots.
    pub(in crate::game) fn tick_local_inventory_slots(&mut self) {
        if self.inventory_extras_on_screen() {
            self.local_inventory_slots_refresh();
        }
    }

    /// After a click the menu engine ran on the window's own survival inventory (`menu_session`):
    /// what it changed in the slots the mods added (screen slots `game_of`, which held `before`)
    /// written through their storage; when the storage refuses, every slot of the click and the
    /// cursor (`carried_before`) as they were, and the slots read again.
    pub(in crate::game) fn commit_local_inventory_slots(
        &mut self,
        game_of: &[Option<usize>],
        before: &[Option<ItemStack>],
        carried_before: Option<ItemStack>,
    ) {
        if self.remote.is_some() || self.lan_acting_uuid.is_some() {
            return;
        }
        let changes: Vec<_> = game_of
            .iter()
            .zip(before)
            .filter_map(|(g, was)| {
                let k = (*g)?.checked_sub(EXTRA_SLOT_BASE)?;
                let now = self.inventory_slots.stacks.get(k).cloned().flatten();
                (now != *was).then(|| (k, was.clone(), now))
            })
            .collect();
        if changes.is_empty() {
            return;
        }
        let uuid = self.own_uuid();
        if uuid != 0 && self.write_inventory_slots(uuid, &changes) {
            return;
        }
        for (g, was) in game_of.iter().zip(before) {
            if let Some(g) = g {
                *self.slot_mut(*g) = was.clone();
            }
        }
        self.carried = carried_before;
        self.local_inventory_slots_refresh();
    }
}

#[cfg(test)]
mod tests {
    use super::super::native_entity_refs::tests::with_game as with_base_game;
    use super::super::native_item_places::tests::{guest, open_to_lan};
    use super::*;
    use horizon_protocol::packets::play;

    /// A wardrobe of one slot a player: slot 0 of the shulker box the fixture keeps in the
    /// player's inventory slot 20 (`ItemPlace::Mod`, provider [`BACK`]).
    struct Wardrobe;
    #[mod_api::__subscriptions]
    impl mod_api::Hooks for Wardrobe {
        fn register(&self, r: &mut dyn mod_api::Registrar, _: &mod_api::RegistrationContext) {
            let item = r.item_key("minecraft:shulker_box");
            r.item_container(&item, |_: &dyn mod_api::Host| Some(27));
            r.place_provider(BACK, Arc::new(BackSlot));
            let slot =
                mod_api::InventorySlot::new("wardrobe_fixture:cap").with_tag("minecraft:wool");
            let place = |_: u128| -> Option<MenuSlotPlace> {
                Some(MenuSlotPlace::ModItem {
                    provider: BACK,
                    key: 0,
                    slot: 0,
                })
            };
            r.inventory_slot(slot, place).unwrap();
        }
    }

    const BACK: &str = "wardrobe_fixture:back";
    fn back_slot(key: u64) -> ItemPlace {
        ItemPlace::PlayerSlot {
            player: 123,
            slot: 20 + key as i32,
        }
    }
    struct BackSlot;
    impl mod_api::PlaceProvider for BackSlot {
        fn stack(&self, host: &mut dyn ServerHost, key: u64) -> Option<mod_api::ItemStack> {
            back_slot(key).stack(host)
        }
        fn insert(
            &self,
            host: &mut dyn ServerHost,
            tx: &mod_api::Transaction,
            key: u64,
            resource: &mod_api::ItemResource,
            amount: u32,
        ) -> u32 {
            back_slot(key).insert(host, tx, resource, amount)
        }
        fn extract(
            &self,
            host: &mut dyn ServerHost,
            tx: &mod_api::Transaction,
            key: u64,
            resource: &mod_api::ItemResource,
            amount: u32,
        ) -> u32 {
            back_slot(key).extract(host, tx, resource, amount)
        }
    }

    fn with_game(test: impl FnOnce(&mut Game<'_>)) {
        let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
            "wardrobe_fixture",
            Box::new(Wardrobe),
        )]
        .into();
        crate::game::api_values::install_parts(&mods).unwrap();
        mod_platform::testing::with_mods(mods, || with_base_game(test));
    }

    /// Guest 1 (UUID 123), whose client agreed on the one slot, with `wool` in inventory slot 9
    /// and the box in slot 20 when `boxed`.
    fn wardrobe_guest(game: &mut Game<'_>, wool: u32, boxed: bool) {
        open_to_lan(game);
        let mut player = guest(1);
        if boxed {
            player.inventory[20] = Some(ItemStack::new("minecraft:shulker_box", 1));
        }
        player.inventory[9] = Some(ItemStack::new("minecraft:white_wool", wool));
        player.extra_slots = vec![None];
        player.menu_sent.resize(FIRST + 1, None);
        game.lan.as_mut().unwrap().hub.guests.push(player);
    }

    fn shift_click(slot: i16) -> play::ContainerClick {
        play::ContainerClick {
            container: 0,
            state: 0,
            slot,
            button: 0,
            input: 1,
            changed: Vec::new(),
            carried: None,
        }
    }

    #[test]
    #[ignore = "daily"]
    fn a_guests_click_writes_the_slot_through_its_storage_and_a_refresh_reads_it_back() {
        with_game(|game| {
            wardrobe_guest(game, 3, true);
            // A shift-click on the wool tries the added slot first: one piece goes into the box.
            assert!(game.lan_inventory_click(1, &shift_click(9)));
            let in_box = ItemPlace::Nested {
                parent: Box::new(back_slot(0)),
                slot: 0,
            };
            let host: &mut dyn ServerHost = game;
            assert_eq!(in_box.amount(host), 1);
            let shown = |game: &Game<'_>| {
                let guest = game.lan.as_ref().unwrap().hub.guest(1).unwrap();
                (
                    guest.menu_slot_count(),
                    guest.extra_slots[0].as_ref().map(|s| s.count),
                )
            };
            assert_eq!(shown(game), (FIRST + 1, Some(1)));
            // Taken out by the mod's own means: a refresh shows it at once.
            let host: &mut dyn ServerHost = game;
            let wool = in_box.resource(host).unwrap();
            let taken =
                host.transaction(|host, tx| Ok::<_, ()>(in_box.extract(host, tx, &wool, 1)));
            assert_eq!(taken, Ok(1));
            let host: &mut dyn ServerHost = game;
            let player = host.player(123).unwrap();
            assert!(game.player_refresh_inventory_slots(player));
            assert_eq!(shown(game), (FIRST + 1, None));
        });
    }

    #[test]
    #[ignore = "daily"]
    fn a_write_the_storage_refuses_undoes_the_whole_click() {
        with_game(|game| {
            // No box where the slot's storage is: it takes nothing.
            wardrobe_guest(game, 3, false);
            assert!(game.lan_inventory_click(1, &shift_click(9)));
            let guest = game.lan.as_ref().unwrap().hub.guest(1).unwrap();
            assert_eq!(guest.inventory[9].as_ref().map(|s| s.count), Some(3));
            assert_eq!(guest.extra_slots, vec![None]);
            assert!(guest.carried.is_none());
        });
    }

    /// Body Health's clothing slots (`inventory_panel.rs`): four, 18 apart, in a column attached
    /// to the left of the inventory's panel, or in a compact row inside it.
    fn column() -> Vec<Shown> {
        (0..4)
            .map(|k| Shown {
                at: Some([-20.0, 8.0 + 18.0 * k as f32]),
                panel: Some([-24.0, 1.0, 24.0, 84.0]),
            })
            .collect()
    }

    fn row() -> Vec<Shown> {
        (0..4)
            .map(|k| Shown {
                at: Some([26.0 + 18.0 * k as f32, 8.0]),
                panel: Some([25.0, 7.0, 72.0, 18.0]),
            })
            .collect()
    }

    #[test]
    fn no_slot_shown_is_no_extra_area() {
        let none: &[Shown] = &[];
        assert!(shown_areas(none, (125.0, 37.0)).is_empty());
        let hidden = [Shown {
            at: None,
            panel: Some([-24.0, 1.0, 24.0, 84.0]),
        }];
        assert!(shown_areas(&hidden, (125.0, 37.0)).is_empty());
    }

    #[test]
    fn the_column_is_its_frames_and_its_panel_left_of_the_window() {
        // 1440p at the automatic GUI scale: the inventory's panel at (125, 37), 176 x 166.
        let areas = shown_areas(&column(), (125.0, 37.0));
        assert_eq!(
            areas,
            vec![
                [104.0, 44.0, 18.0, 18.0],
                [101.0, 38.0, 24.0, 84.0],
                [104.0, 62.0, 18.0, 18.0],
                [104.0, 80.0, 18.0, 18.0],
                [104.0, 98.0, 18.0, 18.0],
            ]
        );
        for [x, y, w, h] in areas {
            assert!(x + w <= 125.0 && y >= 37.0 && y + h <= 37.0 + 166.0);
        }
    }

    #[test]
    fn the_compact_row_stays_inside_the_window() {
        // A GUI too narrow for the column: the panel at (10, 37).
        let areas = shown_areas(&row(), (10.0, 37.0));
        assert_eq!(
            areas,
            vec![
                [35.0, 44.0, 18.0, 18.0],
                [35.0, 44.0, 72.0, 18.0],
                [53.0, 44.0, 18.0, 18.0],
                [71.0, 44.0, 18.0, 18.0],
                [89.0, 44.0, 18.0, 18.0],
            ]
        );
        for [x, y, w, h] in areas {
            assert!(x >= 10.0 && x + w <= 10.0 + 176.0 && y >= 37.0 && y + h <= 37.0 + 166.0);
        }
    }

    #[test]
    #[ignore = "daily"]
    fn the_inventorys_extra_areas_follow_the_layout_the_mod_sets() {
        use horizon_client::hud::{GuiScale, HudBatch};
        const CAP: &str = "wardrobe_fixture:cap";
        with_game(|game| {
            game.screen = crate::game::Screen::Inventory;
            game.container = None;
            game.craft_size = 2;
            game.level.recipe_book.open.fill(false);
            let batch = HudBatch::new(
                [427, 240],
                GuiScale {
                    requested: 1,
                    unicode: false,
                },
            );
            // No layout yet: no slot shown, no area.
            assert!(game.inventory_extra_areas(&batch).is_empty());
            let (ox, oy) = game.inventory_origin(&batch);
            let (at, panel) = (Some([-20.0, 8.0]), Some([-24.0, 1.0, 24.0, 84.0]));
            assert!(game.set_inventory_slot_layout(CAP, at, panel));
            assert_eq!(
                game.inventory_extra_areas(&batch),
                vec![
                    [ox - 21.0, oy + 7.0, 18.0, 18.0],
                    [ox - 24.0, oy + 1.0, 24.0, 84.0],
                ]
            );
            // Hidden: no area.
            assert!(game.set_inventory_slot_layout(CAP, None, None));
            assert!(game.inventory_extra_areas(&batch).is_empty());
            // Shown, but over a crafting table's screen: none, as no slot is drawn there.
            assert!(game.set_inventory_slot_layout(CAP, at, panel));
            game.craft_size = 3;
            assert!(game.inventory_extra_areas(&batch).is_empty());
        });
    }
}
