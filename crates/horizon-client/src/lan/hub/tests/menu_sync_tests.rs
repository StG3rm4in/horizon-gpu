//! The per-tick menu slot sync of #15791: a slot that did not change costs no
//! packet, and a change inside a stack (a shulker's contents) still reaches
//! the client, deep comparison and all.
use super::*;
use crate::lan::menu::{Menu, Slots};
use horizon_protocol::buf::Codec;
use horizon_protocol::item::{Component, Template, component};

/// A shulker box holding 27 stacks of its own: copying it copies all of them,
/// which is what the sync used to do for every slot of every guest every tick.
fn shulker(fill: u32) -> ItemStack {
    let mut stack = ItemStack::new("minecraft:shulker_box", 1);
    stack.data_mut().container = (0..27)
        .map(|k| (k, ItemStack::new("minecraft:stone", fill + k as u32)))
        .collect();
    stack
}

/// The slots of a guest's own ender chest need no block behind them, so the
/// menu opens with nothing but a window and a size.
fn ender_menu(window: i32) -> Menu {
    Menu {
        window,
        kind: 0,
        pos: None,
        slots: Slots::Ender,
        size: 27,
        state: 0,
        sent: Vec::new(),
        drag: None,
        sent_data: Vec::new(),
        hidden: Vec::new(),
        mod_type: None,
        registry_id: "minecraft:generic_9x3".into(),
        craft: None,
        links: Vec::new(),
        equipment: Default::default(),
        pending_slot_layout: None,
        asks_still_valid: false,
    }
}

/// What a shulker's `minecraft:container` component holds, as the packet
/// carries it: each filled slot and the count it was sent with. `None` when
/// the stack goes out without its contents.
fn shulker_contents(item: &horizon_protocol::item::Stack) -> Option<Vec<(usize, i32)>> {
    let (_, contents) = item
        .added
        .iter()
        .find(|(kind, _)| *kind == component::CONTAINER)?;
    let Component::Raw(bytes) = contents else {
        return None;
    };
    let mut reader = horizon_protocol::buf::Reader::new(bytes);
    let mut slots = Vec::new();
    for slot in 0..reader.count(256).ok()? {
        if reader.bool().ok()? {
            let stack: horizon_protocol::item::Stack = Template::read(&mut reader).ok()?;
            slots.push((slot, stack.count));
        }
    }
    Some(slots)
}

fn sent_packets(rx: &std::sync::mpsc::Receiver<crate::lan::Out>) -> Vec<C> {
    let mut bodies = Vec::new();
    while let Ok(out) = rx.try_recv() {
        match out {
            crate::lan::Out::Packet(body) => bodies.push(body),
            crate::lan::Out::Packets(batch) => bodies.extend(batch),
            crate::lan::Out::Disconnect(_) => {}
        }
    }
    bodies
        .into_iter()
        .map(|body| {
            let mut reader = horizon_protocol::buf::Reader::new(&body);
            let id = reader.varint().unwrap();
            C::decode(id, reader.rest()).unwrap()
        })
        .collect()
}

/// The `ContainerSetSlot` packets the guest was sent since the last drain.
fn slots_sent(rx: &std::sync::mpsc::Receiver<crate::lan::Out>) -> Vec<play::ContainerSetSlot> {
    sent_packets(rx)
        .into_iter()
        .filter_map(|packet| match packet {
            C::ContainerSetSlot(slot) => Some(slot),
            _ => None,
        })
        .collect()
}

/// The inventory menu (`ContainerSetSlot` window 0): the client is told the
/// slots it was never sent, nothing more when the tick changed nothing, and
/// only the slot whose stack changed underneath, its contents included.
#[test]
fn the_inventory_menu_syncs_the_slots_that_changed_and_no_others() {
    let (mut hub, rx) = hub_with_a_guest();
    hub.guests.update(0, |g| {
        // Menu slot 0 (crafting result) and 20 (main inventory, index 20).
        g.craft_result = Some(shulker(0));
        g.inventory[20] = Some(shulker(100));
    });
    // A fresh guest: no slot is in `menu_sent`, so the ones holding a stack go
    // out on the first sync, and the empty ones stay unsent.
    hub.sync_player_state(0);
    let first = slots_sent(&rx);
    let first_slots: Vec<i16> = first.iter().map(|p| p.slot).collect();
    assert_eq!(first_slots, [0, 20], "the slots never sent, in order");
    assert!(first.iter().all(|p| p.container == 0), "the inventory menu");
    assert!(
        first
            .iter()
            .all(|p| p.item.as_ref().is_some_and(|item| item.count == 1)),
        "each slot goes out whole"
    );
    let state = hub.guests[0].menu_state;
    // The steady tick: the same stacks, so the client hears nothing.
    hub.sync_player_state(0);
    assert!(
        slots_sent(&rx).is_empty(),
        "an unchanged tick sends no slot"
    );
    assert_eq!(hub.guests[0].menu_state, state, "and no state is spent");
    // Only what the shulker holds changes: the item, its count and its damage
    // stay as they were, so only a deep comparison can see the change.
    hub.guests.update(0, |g| {
        let stack = g.inventory[20].as_mut().expect("the shulker");
        stack.data_mut().container[3].1.count = 7;
    });
    hub.sync_player_state(0);
    let changed = slots_sent(&rx);
    assert_eq!(changed.len(), 1, "one changed slot, one packet");
    assert_eq!((changed[0].container, changed[0].slot), (0, 20));
    assert_eq!(changed[0].state, (state + 1) & 0x7FFF);
    let item = changed[0]
        .item
        .as_ref()
        .expect("the whole stack, its contents with it");
    assert_eq!(item.count, 1);
    let expected: Vec<(usize, i32)> = (0..27)
        .map(|slot| (slot, if slot == 3 { 7 } else { 100 + slot as i32 }))
        .collect();
    assert_eq!(
        shulker_contents(item).expect("the shulker's contents travel in the packet"),
        expected,
        "the contents the shulker holds now, the changed one among them"
    );
    hub.sync_player_state(0);
    assert!(slots_sent(&rx).is_empty(), "and only once");
}

/// An open container (`Slots::Ender`, window 3): `sync_containers` tells the
/// client every slot once, nothing while the menu is unchanged, and the one
/// slot that changed, with the menu's own state. A slot the menu has no record
/// of is a slot never sent, even when it holds nothing.
#[test]
fn an_open_container_syncs_the_slots_that_changed_and_no_others() {
    let (mut hub, rx) = hub_with_a_guest();
    let world = World::new(horizon_world::registry::BlockStateId(0), 0);
    hub.guests.update(0, |g| {
        g.ender_items[2] = Some(shulker(0));
        g.ender_items[5] = Some(ItemStack::new("minecraft:dirt", 3));
        g.menu = Some(ender_menu(3));
    });
    // No slot was sent yet: all 27 container slots and the player's 36 go out,
    // the empty ones as empty ones.
    hub.sync_containers(&world);
    let first = slots_sent(&rx);
    assert_eq!(first.len(), 27 + 36, "the client is told each slot once");
    assert_eq!(
        first.iter().map(|p| p.slot).collect::<Vec<_>>(),
        (0..27 + 36).collect::<Vec<i16>>(),
        "the menu's own slots, then the player's, in order"
    );
    assert!(first.iter().all(|p| p.container == 3), "the menu's window");
    assert_eq!(
        first
            .iter()
            .filter(|p| p.item.is_some())
            .map(|p| p.slot)
            .collect::<Vec<_>>(),
        [2, 5]
    );
    // A steady tick sends nothing: the copies of the slots match the menu.
    hub.sync_containers(&world);
    assert!(
        slots_sent(&rx).is_empty(),
        "an unchanged tick sends no slot"
    );
    // A change deep inside one container slot: one packet with that slot.
    let before = hub.guests[0].menu.as_ref().expect("the menu").state;
    hub.guests.update(0, |g| {
        let stack = g.ender_items[2].as_mut().expect("the shulker");
        stack.data_mut().container[0].1.count = 9;
    });
    hub.sync_containers(&world);
    let changed = slots_sent(&rx);
    assert_eq!(changed.len(), 1, "one changed slot, one packet");
    assert_eq!((changed[0].container, changed[0].slot), (3, 2));
    assert_eq!(
        changed[0].state,
        (before + 1) & 0x7FFF,
        "the menu's own state, one past the last sync"
    );
    let item = changed[0]
        .item
        .as_ref()
        .expect("the shulker goes out whole, its contents with it");
    let expected: Vec<(usize, i32)> = (0..27)
        .map(|slot| (slot, if slot == 0 { 9 } else { slot as i32 }))
        .collect();
    assert_eq!(
        shulker_contents(item).expect("the shulker's contents travel in the packet"),
        expected,
        "the contents it holds now, the changed one among them"
    );
    hub.sync_containers(&world);
    assert!(slots_sent(&rx).is_empty(), "and only once");
    // A slot with no record in `sent` is a slot never told, empty or not: the
    // client would keep its own contents there, so it goes out again.
    hub.guests.update(0, |g| {
        if let Some(m) = g.menu.as_mut() {
            m.sent.truncate(27);
        }
    });
    hub.sync_containers(&world);
    let resent = slots_sent(&rx);
    assert_eq!(resent.len(), 36, "the 36 player slots have no record");
    assert!(resent.iter().all(|p| p.item.is_none()), "and hold nothing");
}

fn hub_with_native_menu() -> (Hub, std::sync::mpsc::Receiver<crate::lan::Out>, i32) {
    let mut sync = SyncData::empty();
    sync.builtin.registries.insert(
        "minecraft:menu".into(),
        horizon_protocol::registry::Ids::from_names(vec!["minecraft:generic_9x1".into()]),
    );
    let (mut hub, rx) = hub_with_sync(sync);
    let window = hub
        .open_native_menu(
            1,
            1,
            horizon_core::nbt::Tag::String("Native menu".into()),
            vec![Some(ItemStack::new("minecraft:stone", 3))],
        )
        .unwrap();
    let _ = sent_packets(&rx);
    (hub, rx, window)
}

fn pickup_click(window: i32, state: i32) -> play::ContainerClick {
    play::ContainerClick {
        container: window,
        state,
        slot: 0,
        button: 0,
        input: 0,
        changed: Vec::new(),
        carried: None,
    }
}

#[test]
fn native_click_sends_the_post_hook_state_once() {
    let (mut hub, rx, window) = hub_with_native_menu();
    let world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let state = hub.guests[0].menu.as_ref().unwrap().state;
    assert!(
        hub.prepare_click(1, &pickup_click(window, state), &world)
            .is_none()
    );
    assert!(sent_packets(&rx).is_empty());

    assert!(
        hub.set_native_menu_items(1, window, vec![Some(ItemStack::new("minecraft:stone", 7))],)
    );
    hub.guests.update(0, |g| {
        g.inventory[9] = Some(ItemStack::new("minecraft:stone", 2));
        g.carried = Some(ItemStack::new("minecraft:stone", 5));
    });
    hub.sync_containers(&world);
    assert!(sent_packets(&rx).is_empty());
    assert_eq!(hub.guests[0].menu.as_ref().unwrap().state, state);

    hub.flush_native_menu_resends();
    let packets = sent_packets(&rx);
    let [C::ContainerSetContent(content)] = packets.as_slice() else {
        panic!("expected one full menu correction");
    };
    assert_eq!(content.container, window);
    assert_eq!(content.state, (state + 1) & 0x7FFF);
    assert_eq!(content.items.len(), 9 + 36);
    assert_eq!(content.items[0].as_ref().unwrap().count, 7);
    assert_eq!(content.items[9].as_ref().unwrap().count, 2);
    assert_eq!(content.carried.as_ref().unwrap().count, 5);

    hub.sync_containers(&world);
    hub.flush_native_menu_resends();
    assert!(sent_packets(&rx).is_empty());
    assert!(hub.set_native_menu_items(1, window, Vec::new()));
    assert!(matches!(
        sent_packets(&rx).as_slice(),
        [C::ContainerSetContent(_)]
    ));
}

#[test]
fn two_refused_native_clicks_get_one_full_correction() {
    use crate::lan::menu::NativeMenuEvent::Click;
    let (mut hub, rx, window) = hub_with_native_menu();
    let world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let state = hub.guests[0].menu.as_ref().unwrap().state;
    let mut click = pickup_click(window, state);
    assert!(hub.prepare_click(1, &click, &world).is_none());
    click.slot = 1;
    assert!(hub.prepare_click(1, &click, &world).is_none());
    assert!(matches!(
        hub.native_menu_events.as_slice(),
        [Click { slot: 0, .. }, Click { slot: 1, .. }]
    ));
    hub.native_menu_events.clear();
    assert!(sent_packets(&rx).is_empty());

    hub.flush_native_menu_resends();
    let packets = sent_packets(&rx);
    let [C::ContainerSetContent(content)] = packets.as_slice() else {
        panic!("expected one full menu correction");
    };
    assert_eq!(content.container, window);
    assert_eq!(content.state, (state + 1) & 0x7FFF);
    assert_eq!(content.items[0].as_ref().unwrap().count, 3);
    assert!(content.carried.is_none());
}

#[test]
fn closing_or_replacing_a_native_menu_cancels_the_correction() {
    for replace in [false, true] {
        let (mut hub, rx, window) = hub_with_native_menu();
        let world = World::new(horizon_world::registry::BlockStateId(0), 0);
        let state = hub.guests[0].menu.as_ref().unwrap().state;
        assert!(
            hub.prepare_click(1, &pickup_click(window, state), &world)
                .is_none()
        );
        assert!(sent_packets(&rx).is_empty());

        if replace {
            // Reuse the protocol window id to exercise cancellation on replacement.
            hub.guests.update(0, |g| g.next_window = window - 1);
            let title = horizon_core::nbt::Tag::String("Replacement".into());
            assert_eq!(hub.open_native_menu(1, 1, title, Vec::new()), Some(window));
            let _ = sent_packets(&rx);
        } else {
            hub.container_closed(1, window);
        }
        assert!(!hub.native_menu_resend_pending(1, window));
        hub.flush_native_menu_resends();
        assert!(sent_packets(&rx).is_empty());
    }
}

#[test]
fn a_vanilla_chest_click_is_answered_immediately() {
    struct ChestRules(crate::items::Items);

    impl crate::lan::menu::Rules for ChestRules {
        fn items(&self) -> &crate::items::Items {
            &self.0
        }

        fn enchantments(&self) -> &crate::enchant::Enchantments {
            unreachable!("chest slots have no armor restrictions")
        }

        fn max_stack(&self, _: &str) -> u32 {
            64
        }
    }

    let (mut hub, rx) = hub_with_a_guest();
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let pos = (0, 64, 0);
    let mut items = vec![None; 27];
    items[0] = Some(ItemStack::new("minecraft:stone", 3));
    world
        .block_entities
        .insert(pos, crate::containers::BlockEntity::Chest(items));
    hub.guests.update(0, |g| {
        let mut menu = ender_menu(3);
        menu.pos = Some(pos);
        menu.slots = Slots::Block(pos);
        g.menu = Some(menu);
    });
    let rules = ChestRules(crate::items::Items::for_tests(Default::default()));
    // A stale state id asks the vanilla path for a full response.
    assert!(
        hub.container_click(1, &pickup_click(3, 1), &mut world, &rules)
            .is_empty()
    );
    let packets = sent_packets(&rx);
    let [C::ContainerSetContent(content)] = packets.as_slice() else {
        panic!("expected an immediate full chest correction");
    };
    assert_eq!((content.container, content.state), (3, 1));
    assert!(content.items[0].is_none());
    assert_eq!(content.carried.as_ref().unwrap().count, 3);
    assert!(hub.native_menu_events.is_empty());
    hub.flush_native_menu_resends();
    assert!(sent_packets(&rx).is_empty());
}

/// The whole menu in `packets`.
fn menu_content(packets: Vec<C>) -> play::ContainerSetContent {
    packets
        .into_iter()
        .find_map(|packet| match packet {
            C::ContainerSetContent(content) => Some(content),
            _ => None,
        })
        .expect("the whole menu")
}

/// A mod container stored shorter than its declared slots (a new block entity
/// holds none; a load, a mod's `merge_data` included, drops the empty slots
/// after the last filled one) opens with every declared slot, as the client
/// counts them from the menu type: the player's inventory comes after all of
/// them when the menu opens, on a full resend and in the tick's slot updates.
#[test]
fn a_mod_container_stored_short_opens_with_its_declared_slots() {
    use crate::containers::{BlockEntity, ModBlockEntity, ModBlockEntityFields, ModContainer};
    let mut sync = SyncData::empty();
    sync.builtin.registries.insert(
        "minecraft:menu".into(),
        horizon_protocol::registry::Ids::from_names(vec!["test:station".into()]),
    );
    let (mut hub, rx) = hub_with_sync(sync);
    let mut world = World::new(horizon_world::registry::BlockStateId(0), 0);
    let container = ModContainer {
        slots: 59,
        ..Default::default()
    };
    world
        .block_entities
        .set_mod_containers([(0, std::sync::Arc::new(container))].into_iter().collect());
    let pos = (0, 64, 0);
    let station = |items: Vec<Option<ItemStack>>| {
        BlockEntity::Mod(Box::new(ModBlockEntity::new(
            "test:station".into(),
            ModBlockEntityFields {
                items,
                ..Default::default()
            },
        )))
    };
    world.block_entities.insert(pos, station(Vec::new()));
    hub.guests.update(0, |g| {
        g.inventory[9] = Some(ItemStack::new("minecraft:stone", 5));
        g.inventory[0] = Some(ItemStack::new("minecraft:dirt", 2));
    });
    let _ = sent_packets(&rx);
    let slots = Slots::Block(pos);
    let items = slots.read(&world, &hub.guests[0]).unwrap();
    assert_eq!(items.len(), 59, "every declared slot, none of them stored");
    let equipment = crate::menu::EquipmentSlots {
        armor: true,
        offhand: true,
    };
    let window = hub
        .open_menu_window_with_equipment(
            1,
            "test:station",
            horizon_core::nbt::Tag::String("Station".into()),
            Some(pos),
            slots,
            items,
            None,
            equipment,
        )
        .unwrap();
    assert_eq!(hub.guests[0].menu.as_ref().unwrap().size, 59);
    let count = |item: &Option<horizon_protocol::item::Stack>| item.as_ref().map(|s| s.count);
    let opened = menu_content(sent_packets(&rx));
    assert_eq!(opened.container, window);
    assert_eq!(
        opened.items.len(),
        59 + 36 + 5,
        "container, inventory, equipment"
    );
    assert!(opened.items[..59].iter().all(Option::is_none));
    assert_eq!(count(&opened.items[59]), Some(5), "main inventory slot 9");
    assert_eq!(count(&opened.items[59 + 27]), Some(2), "hotbar slot 0");
    // A `merge_data` saves the block entity and loads it again: a stack put in
    // slot 0 comes back as a list of one slot.
    let mut stored = vec![None; 59];
    stored[0] = Some(ItemStack::new("minecraft:oak_log", 1));
    let saved = crate::save::block_entity_encode::encode(pos, &station(stored), "test:station");
    let (_, loaded) = crate::save::decode_block_entity(&saved).expect("a mod's block entity");
    let BlockEntity::Mod(m) = &loaded else {
        panic!("not a mod's");
    };
    assert_eq!(
        m.items.len(),
        1,
        "the load drops the empty slots after slot 0"
    );
    world.block_entities.insert(pos, loaded);
    hub.resend_menu(1, window, &world);
    let resent = menu_content(sent_packets(&rx));
    assert_eq!(resent.items.len(), 59 + 36 + 5);
    assert_eq!(count(&resent.items[0]), Some(1), "the stored stack");
    assert!(resent.items[1..59].iter().all(Option::is_none));
    assert_eq!(count(&resent.items[59]), Some(5), "main inventory slot 9");
    assert_eq!(count(&resent.items[59 + 27]), Some(2), "hotbar slot 0");
    // The tick's slot updates number the slots the same way.
    hub.guests.update(0, |g| {
        g.inventory[9] = Some(ItemStack::new("minecraft:stone", 6));
    });
    hub.sync_containers(&world);
    let updates = slots_sent(&rx);
    assert_eq!(
        updates.iter().map(|p| p.slot).collect::<Vec<_>>(),
        [59],
        "main inventory slot 9, after the 59 container slots"
    );
    assert_eq!(count(&updates[0].item), Some(6));
}
