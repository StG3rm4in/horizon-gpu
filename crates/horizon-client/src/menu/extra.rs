//! The slots mods add to the survival inventory menu (window 0) after vanilla's 46
//! (`Registrar::inventory_slot`, the study's UI-4 A): their rules in the menu engine
//! ([`ExtraSlot`], [`Menu::inventory`]) and their contract between a server and its clients
//! (`horizon_protocol::inventory_slots`): in configuration the server asks a Horizon client
//! ([`Capability`]), the client answers with its own list ([`answer`]), and both use the slots
//! only when the lists are the same, vanilla's 46 otherwise. Vanilla's 46 indices never move: the
//! slots are 46 on, in the order the mods registered them. A game whose mods add no slot has none
//! and sends nothing new.
//!
//! A slot takes a click and a shift-click: a shift-click on a stack of the inventory or the
//! hotbar tries the first empty slot that takes it and wants shift-clicks, then vanilla's places;
//! one on a slot sends its stack to the inventory and the hotbar. Number keys, drags, double
//! clicks, throws and creative copies do nothing on them (`Menu::click`).
use super::{Env, Input, Kind, MAIN, Menu, Role, Slot};
use crate::items::{ItemStack, Items};
use horizon_protocol::{inventory_slots, packets::configuration as cfg};
use std::sync::Arc;

pub use horizon_protocol::inventory_slots::Entry;

/// The inventory menu's index of the first slot a mod added: after vanilla's 46.
pub const FIRST: usize = 46;

/// One slot a mod added, as the menu engine rules it on either side.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtraSlot {
    /// Its key (`bodyhealth:clothing/head`).
    pub key: Arc<str>,
    /// The item tag it takes, without `#`; None takes every item.
    pub accepts: Option<Arc<str>>,
    /// The most items it holds.
    pub max_stack: u32,
    /// Whether a shift-click from the inventory or the hotbar tries it first.
    pub quick_move: bool,
}

impl ExtraSlot {
    /// Whether it takes `stack`: its item is in the slot's tag, as this side's tags have it.
    pub fn takes(&self, items: &Items, stack: &ItemStack) -> bool {
        match &self.accepts {
            None => true,
            Some(tag) => items
                .item_tags
                .get(&**tag)
                .is_some_and(|members| members.contains(&*stack.item)),
        }
    }

    /// Its line of the contract.
    pub fn entry(&self) -> Entry {
        Entry {
            key: self.key.to_string(),
            accepts: self.accepts.as_deref().map(str::to_owned),
            max_stack: u8::try_from(self.max_stack).unwrap_or(u8::MAX),
            quick_move: self.quick_move,
        }
    }
}

/// Every slot the mods added, in the order they registered them (the mods in their dispatch
/// order).
pub fn registered() -> Vec<ExtraSlot> {
    mod_api::__private::inventory_slots()
        .iter()
        .map(|part| {
            let slot = part.slot();
            ExtraSlot {
                key: slot.key.as_str().into(),
                accepts: slot.accepts.as_deref().map(Into::into),
                max_stack: u32::from(slot.max_stack),
                quick_move: slot.quick_move,
            }
        })
        .collect()
}

/// The rules of the first `count` slots the mods added: those a peer that agreed on them uses.
pub fn rules(count: usize) -> Arc<[ExtraSlot]> {
    registered().into_iter().take(count).collect()
}

/// The contract `slots` make, as it travels.
pub fn entries(slots: &[ExtraSlot]) -> Vec<Entry> {
    slots.iter().map(ExtraSlot::entry).collect()
}

/// Whether `payload` is a server's inventory-slot query.
pub fn asked(payload: &cfg::CustomPayload) -> bool {
    payload.channel == inventory_slots::CHANNEL
}

/// The client's answer to the server's query `data` (its own slots), and how many slots both use
/// on this connection; or the reason that closes it.
pub fn answer(data: &[u8]) -> Result<(cfg::Serverbound, u16), String> {
    answer_with(&entries(&registered()), data)
}

fn answer_with(ours: &[Entry], data: &[u8]) -> Result<(cfg::Serverbound, u16), String> {
    let theirs = inventory_slots::read_query(data).map_err(|error| error.to_string())?;
    let agreed = inventory_slots::agreed(ours, theirs.as_deref());
    let reply = cfg::Serverbound::CustomPayload(cfg::CustomPayload {
        channel: inventory_slots::CHANNEL.into(),
        data: inventory_slots::answer(ours),
    });
    Ok((reply, agreed))
}

/// One configuration phase's exchange, server side (`crate::lan`): the query a Horizon-branded
/// client is sent while the mods add slots, and how many slots both use once it answered.
#[derive(Default)]
pub struct Capability {
    /// The slots the query named, once sent.
    asked: Option<Vec<Entry>>,
    answered: bool,
    agreed: u16,
}

impl Capability {
    /// The query for a Horizon-branded client; None, and nothing to send, while no mod adds a
    /// slot.
    pub fn query(&mut self) -> Option<cfg::CustomPayload> {
        self.query_with(entries(&registered()))
    }

    fn query_with(&mut self, ours: Vec<Entry>) -> Option<cfg::CustomPayload> {
        if ours.is_empty() {
            return None;
        }
        let data = inventory_slots::query(&ours);
        self.asked = Some(ours);
        Some(cfg::CustomPayload {
            channel: inventory_slots::CHANNEL.into(),
            data,
        })
    }

    /// The client's answer, `data` after the channel. An answer the server did not ask for, or a
    /// second one, closes the connection.
    pub fn receive(&mut self, data: &[u8]) -> Result<(), String> {
        let Some(ours) = &self.asked else {
            return Err("inventory slots: unasked answer".into());
        };
        if self.answered {
            return Err("inventory slots: second answer".into());
        }
        self.answered = true;
        let theirs = inventory_slots::read_answer(data).map_err(|error| error.to_string())?;
        self.agreed = inventory_slots::agreed(ours, theirs.as_deref());
        Ok(())
    }

    /// How many slots the client's connection uses: 0 until it answered with the same list.
    pub fn agreed(&self) -> u16 {
        self.agreed
    }
}

impl Menu {
    /// `InventoryMenu` with the slots the mods added after its 46 (`extra`, in order), each a
    /// slot of the menu's main container, empty until loaded. With none it is
    /// `Menu::new(Kind::Inventory)`.
    pub fn inventory(extra: Arc<[ExtraSlot]>) -> Self {
        let mut menu = Self::new(Kind::Inventory);
        if !extra.is_empty() {
            menu.state.containers[MAIN] = vec![None; extra.len()];
            menu.state.slots.extend((0..extra.len()).map(|index| Slot {
                container: MAIN,
                index,
                role: Role::Extra,
            }));
            menu.state.extra = extra;
        }
        menu
    }

    /// How many slots the mods added to this menu: none but in an inventory menu built with some.
    pub fn extra_slot_count(&self) -> usize {
        self.state.extra.len()
    }

    /// The rule of menu slot `s`, when a mod added it.
    pub(super) fn extra_rule(&self, s: usize) -> Option<&ExtraSlot> {
        let slot = self.state.slots.get(s)?;
        if slot.role != Role::Extra {
            return None;
        }
        self.state.extra.get(slot.index)
    }

    /// Whether `input` on menu slot `s` is a gesture a slot a mod added refuses: every one but a
    /// click and a shift-click.
    pub(super) fn extra_refuses(&self, s: usize, input: Input) -> bool {
        self.state
            .slots
            .get(s)
            .is_some_and(|slot| slot.role == Role::Extra)
            && !matches!(input, Input::Pickup | Input::QuickMove)
    }

    /// A shift-click on a stack of the inventory or the hotbar: as much of `stack` as it holds
    /// into the first empty slot a mod added that takes it and wants shift-clicks; a slot that
    /// holds something is never replaced. False when none took any.
    pub(super) fn move_to_extra(&mut self, env: &Env, stack: &mut ItemStack) -> bool {
        let total = self.state.slots.len();
        let Some(dest) = (FIRST..total).find(|&s| {
            self.extra_rule(s).is_some_and(|rule| rule.quick_move)
                && self.slot(s).is_none()
                && self.slot_holds(env, s, stack) > 0
        }) else {
            return false;
        };
        self.move_to(env, stack, dest, dest + 1, false)
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{stack, with_menu};
    use super::*;

    /// A slot for one piece of wool, which shift-clicks try, and one for 16 of anything, which
    /// they do not.
    fn wool_slots() -> Arc<[ExtraSlot]> {
        Arc::from(vec![
            ExtraSlot {
                key: "test:wool".into(),
                accepts: Some("minecraft:wool".into()),
                max_stack: 1,
                quick_move: true,
            },
            ExtraSlot {
                key: "test:any".into(),
                accepts: None,
                max_stack: 16,
                quick_move: false,
            },
        ])
    }

    fn clothing() -> Vec<Entry> {
        ["head", "chest", "legs", "feet"]
            .map(|part| Entry {
                key: format!("test:clothing/{part}"),
                accepts: Some(format!("test:clothing/{part}")),
                max_stack: 1,
                quick_move: true,
            })
            .to_vec()
    }

    #[test]
    fn both_sides_use_the_slots_only_with_the_same_list() {
        let ours = clothing();
        let mut server = Capability::default();
        assert!(
            server.receive(&inventory_slots::answer(&ours)).is_err(),
            "unasked"
        );
        let query = server.query_with(ours.clone()).expect("asked");
        assert!(asked(&query));
        let (reply, client) = answer_with(&ours, &query.data).unwrap();
        let cfg::Serverbound::CustomPayload(reply) = reply else {
            panic!("an answer");
        };
        server.receive(&reply.data).unwrap();
        assert_eq!((client, server.agreed()), (4, 4));
        assert!(server.receive(&reply.data).is_err(), "second");
        // A client with other slots: both keep vanilla's 46.
        let mut server = Capability::default();
        let query = server.query_with(ours.clone()).unwrap();
        let (reply, client) = answer_with(&ours[..3], &query.data).unwrap();
        let cfg::Serverbound::CustomPayload(reply) = reply else {
            panic!("an answer");
        };
        server.receive(&reply.data).unwrap();
        assert_eq!((client, server.agreed()), (0, 0));
        // No slot: nothing is asked.
        assert!(Capability::default().query_with(Vec::new()).is_none());
        assert_eq!(
            mod_api::InventorySlot::MAX_SLOTS,
            inventory_slots::MAX_SLOTS
        );
    }

    #[test]
    fn with_no_slot_added_the_inventory_menu_is_vanilla() {
        let menu = Menu::inventory(Arc::from(Vec::new()));
        assert_eq!(menu.slot_count(), 46);
        assert_eq!(menu.extra_slot_count(), 0);
        let menu = Menu::inventory(wool_slots());
        assert_eq!((menu.slot_count(), menu.extra_slot_count()), (48, 2));
        assert_eq!(wool_slots()[0].entry().max_stack, 1);
    }

    #[test]
    fn an_added_slot_takes_one_piece_of_its_tag_by_a_click() {
        with_menu(Kind::Inventory, |env, menu| {
            *menu = Menu::inventory(wool_slots());
            menu.carried = stack("white_wool", 3);
            menu.click(env, 46, 0, Input::Pickup).unwrap();
            assert_eq!(menu.slot(46).map(|s| s.count), Some(1));
            assert_eq!(menu.carried.as_ref().map(|s| s.count), Some(2));
            // Not of its tag: the stone stays on the cursor.
            menu.carried = stack("stone", 5);
            menu.click(env, 46, 0, Input::Pickup).unwrap();
            assert_eq!(
                menu.slot(46).map(|s| &*s.item),
                Some("minecraft:white_wool")
            );
            assert_eq!(menu.carried.as_ref().map(|s| s.count), Some(5));
            // An empty hand takes it back.
            menu.carried = None;
            menu.click(env, 46, 0, Input::Pickup).unwrap();
            assert!(menu.slot(46).is_none());
            assert_eq!(menu.carried.as_ref().map(|s| s.count), Some(1));
            // The slot that takes anything holds 16.
            menu.carried = stack("stone", 64);
            menu.click(env, 47, 0, Input::Pickup).unwrap();
            assert_eq!(menu.slot(47).map(|s| s.count), Some(16));
            assert_eq!(menu.carried.as_ref().map(|s| s.count), Some(48));
        });
    }

    #[test]
    fn a_shift_click_tries_the_added_slots_first_and_sends_them_back_to_the_inventory() {
        with_menu(Kind::Inventory, |env, menu| {
            *menu = Menu::inventory(wool_slots());
            menu.set_slot(env, 9, stack("white_wool", 2));
            menu.click(env, 9, 0, Input::QuickMove).unwrap();
            // One into the wool slot, the other where vanilla's path puts it.
            assert_eq!(menu.slot(46).map(|s| s.count), Some(1));
            let inventory = |menu: &Menu| -> u32 {
                (9..45).filter_map(|s| menu.slot(s)).map(|s| s.count).sum()
            };
            assert_eq!(inventory(menu), 1);
            // The slot that wants no shift-click got nothing.
            assert!(menu.slot(47).is_none());
            // From the slot: back to the inventory and the hotbar.
            menu.click(env, 46, 0, Input::QuickMove).unwrap();
            assert!(menu.slot(46).is_none());
            assert_eq!(inventory(menu), 2);
            // Stone: no added slot takes it by a shift-click, vanilla's path does.
            menu.set_slot(env, 10, stack("stone", 3));
            menu.click(env, 10, 0, Input::QuickMove).unwrap();
            assert!(menu.slot(46).is_none() && menu.slot(47).is_none());
        });
    }

    #[test]
    fn the_other_gestures_do_nothing_on_an_added_slot() {
        with_menu(Kind::Inventory, |env, menu| {
            *menu = Menu::inventory(wool_slots());
            menu.set_slot(env, 46, stack("white_wool", 1));
            menu.set_slot(env, 36, stack("white_wool", 1));
            // A number key, a throw and a creative copy on it.
            menu.click(env, 46, 0, Input::Swap).unwrap();
            menu.click(env, 46, 1, Input::Throw).unwrap();
            menu.creative = true;
            menu.click(env, 46, 2, Input::Clone).unwrap();
            menu.creative = false;
            assert_eq!(menu.slot(46).map(|s| s.count), Some(1));
            assert_eq!(menu.slot(36).map(|s| s.count), Some(1));
            assert!(menu.carried.is_none());
            assert!(menu.dropped.is_empty());
            // A double click elsewhere gathers from the hotbar, not from it.
            menu.carried = stack("white_wool", 1);
            menu.click(env, 10, 0, Input::PickupAll).unwrap();
            assert_eq!(menu.slot(46).map(|s| s.count), Some(1));
            assert!(menu.slot(36).is_none());
            // A drag passes it by.
            assert!(!menu.quick_craft_accepts(env, 46, 0, 0));
            assert!(!menu.can_take_for_pick_all(46));
        });
    }
}
