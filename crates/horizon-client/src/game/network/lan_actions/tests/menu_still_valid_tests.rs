//! `menu_still_valid` through a real `MenuPart` on a server's guest: the
//! per-tick close and the click check ask it, vanilla menus (even with a part
//! attached) and chest vehicles never do, and respawn and disconnect close a menu it keeps open.

use horizon_client::{
    chunk::Chunk,
    containers::{BlockEntity, ModMenuType},
    lan::menu::{Menu, Slots, VEHICLE_KEY_Y, asks_still_valid},
};
use horizon_protocol::packets::play::{ContainerClick, Serverbound};
use mod_api::{Hooks, MenuPart, MenuStillValidEvent, ModEntry, Mods, Registrar};
use std::sync::{
    Arc,
    atomic::{AtomicBool, AtomicUsize, Ordering},
};

/// What the part answers, and how often it was asked.
static KEEP: AtomicBool = AtomicBool::new(true);
static ASKED: AtomicUsize = AtomicUsize::new(0);
/// How often the part on the vanilla chest menu was asked: never, whatever it would answer.
static VANILLA_ASKED: AtomicUsize = AtomicUsize::new(0);

struct Shell;
#[mod_api::horizon_part]
impl MenuPart for Shell {
    fn menu_still_valid(&self, _: &dyn mod_api::LoopContext, event: &mut MenuStillValidEvent<'_>) {
        ASKED.fetch_add(1, Ordering::Relaxed);
        assert_eq!(event.menu, "test:shell");
        event.valid = KEEP.load(Ordering::Relaxed);
    }
}
/// A part on a vanilla menu type, which would keep any chest open if asked.
struct VanillaChest;
#[mod_api::horizon_part]
impl MenuPart for VanillaChest {
    fn menu_still_valid(&self, _: &dyn mod_api::LoopContext, event: &mut MenuStillValidEvent<'_>) {
        VANILLA_ASKED.fetch_add(1, Ordering::Relaxed);
        event.valid = true;
    }
}
struct Mod;
#[mod_api::__subscriptions]
impl Hooks for Mod {
    fn register(&self, r: &mut dyn Registrar, _: &mod_api::RegistrationContext) {
        r.menu_part("test:shell", Shell);
        r.menu_part("minecraft:generic_9x3", VanillaChest);
    }
}

#[test]
#[ignore = "daily"]
fn a_mod_menu_part_decides_whether_its_menu_stays_open() {
    let mods: Mods = vec![ModEntry::new("shell", Box::new(Mod))].into();
    crate::game::api_values::install_parts(&mods).unwrap();
    crate::entry::install_client_hooks();
    let shell: &'static ModMenuType = Box::leak(Box::new(ModMenuType {
        id: "test:shell",
        slots: 27,
        data_slots: 0,
        results: Vec::new(),
        crafting: None,
        links: None,
    }));
    mod_platform::testing::with_mods(mods, || {
        super::super::native_guest_turn_tests::with_guests(|game| {
            game.world
                .chunks
                .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
            let eye = game.lan.as_ref().unwrap().hub.guests[0].position;
            // 20 blocks from the guest: past reach + 4, so vanilla closes it.
            let far = (eye[0] as i32, eye[1] as i32, eye[2] as i32 + 20);
            let beside = (far.0 + 1, far.1, far.2);
            // 3 blocks away: in reach.
            let near = (eye[0] as i32, eye[1] as i32, eye[2] as i32 + 3);
            for k in [far, beside, near] {
                game.world
                    .block_entities
                    .insert(k, BlockEntity::Chest(vec![None; 27]));
            }
            let open = |game: &mut crate::game::Game<'_>, slots: Slots, modded: bool| {
                let pos = match slots {
                    Slots::Block(k) | Slots::Double(k, _) => k,
                    _ => far,
                };
                let host = game.lan.as_mut().unwrap();
                host.hub.open_container(
                    12,
                    "minecraft:generic_9x3",
                    horizon_core::nbt::Tag::String("test".into()),
                    pos,
                    slots,
                    vec![None; 27],
                    None,
                );
                host.hub.guests.update(0, |guest| {
                    let menu = guest.menu.as_mut().unwrap();
                    if modded {
                        menu.registry_id = "test:shell".into();
                        menu.mod_type = Some(shell);
                    }
                    menu.asks_still_valid = asks_still_valid(menu.mod_type, &menu.registry_id);
                });
            };
            let is_open = |game: &crate::game::Game<'_>| {
                game.lan.as_ref().unwrap().hub.guests[0].menu.is_some()
            };
            let click = |game: &mut crate::game::Game<'_>| {
                let window = game.lan.as_ref().unwrap().hub.guests[0]
                    .menu
                    .as_ref()
                    .unwrap()
                    .window;
                game.lan_guest_packet(
                    12,
                    Serverbound::ContainerClick(ContainerClick {
                        container: window,
                        state: 0,
                        slot: -999,
                        button: 0,
                        input: 0,
                        changed: Vec::new(),
                        carried: None,
                    }),
                );
            };
            let asked = || ASKED.load(Ordering::Relaxed);

            // A vanilla chest keeps vanilla's answer although a part is attached to
            // its menu type: open in reach, closed out of it, and that part never asked.
            assert!(mod_api::__private::menu_listens(
                mod_api::HookId::MenuStillValid,
                "minecraft:generic_9x3"
            ));
            open(game, Slots::Block(near), false);
            game.lan_containers_tick();
            assert!(is_open(game));
            game.guest_close_all(12);
            open(game, Slots::Block(far), false);
            game.lan_containers_tick();
            assert!(!is_open(game));
            assert_eq!(asked(), 0);
            assert_eq!(VANILLA_ASKED.load(Ordering::Relaxed), 0);

            // The mod's part keeps its far menu open through ticks and clicks.
            KEEP.store(true, Ordering::Relaxed);
            open(game, Slots::Block(far), true);
            game.lan_containers_tick();
            click(game);
            game.lan_containers_tick();
            assert!(is_open(game));
            assert!(asked() >= 3);

            // And closes it: on the tick, and on a click before any tick.
            KEEP.store(false, Ordering::Relaxed);
            game.lan_containers_tick();
            assert!(!is_open(game));
            open(game, Slots::Block(far), true);
            click(game);
            assert!(!is_open(game));

            // A double chest's menu asks too.
            KEEP.store(true, Ordering::Relaxed);
            let before = asked();
            open(game, Slots::Double(far, beside), true);
            game.lan_containers_tick();
            assert!(is_open(game));
            assert!(asked() > before);

            // An always-true part doesn't hold it past death and respawn, or a disconnect.
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .guests
                .update(0, |guest| guest.dead = true);
            game.guest_respawn(12);
            assert!(!is_open(game));
            open(game, Slots::Block(far), true);
            game.guest_disconnected(12);
            assert!(!is_open(game));

            // A chest vehicle's container is kept under a key, not a block: never asked.
            let vehicle = (7, VEHICLE_KEY_Y, 0);
            game.world
                .block_entities
                .insert(vehicle, BlockEntity::Chest(vec![None; 27]));
            let menu = Menu {
                window: 1,
                kind: 2,
                pos: Some(vehicle),
                slots: Slots::Block(vehicle),
                size: 27,
                state: 0,
                sent: Vec::new(),
                drag: None,
                sent_data: Vec::new(),
                hidden: Vec::new(),
                mod_type: Some(shell),
                registry_id: "test:shell".into(),
                craft: None,
                links: Vec::new(),
                equipment: Default::default(),
                pending_slot_layout: None,
                asks_still_valid: asks_still_valid(Some(shell), "test:shell"),
            };
            assert!(menu.asks_still_valid);
            let before = asked();
            let host = game.lan.as_ref().unwrap();
            assert!(menu.still_valid(&host.hub.loop_context, &game.world, &host.hub.guests[0]));
            assert_eq!(asked(), before);
        });
    });
}

/// A guest's open of a mod container grows its block entity's stored slots to
/// the declared ones, as the host's own open does. A loaded one keeps none of
/// its trailing empty slots, and a mod's hook writes them by index
/// (`event.entity.items.get_mut(slot)`): the Tinkers Part Builder's result was
/// lost. A `merge_data` that drops them again while the menu is open is grown
/// back before a menu button's hook.
#[test]
#[ignore = "daily"]
fn a_guest_open_grows_a_short_mod_container_to_its_declared_slots() {
    use horizon_client::containers::{ModBlockEntity, ModBlockEntityFields, ModContainer};
    use horizon_client::items::ItemStack;
    fn stored<'a>(
        game: &'a mut crate::game::Game<'_>,
        pos: (i32, i32, i32),
    ) -> &'a mut Vec<Option<ItemStack>> {
        match game.world.block_entities.get_mut(&pos) {
            Some(BlockEntity::Mod(m)) => &mut m.items,
            _ => panic!("not a mod's block entity"),
        }
    }
    super::super::native_guest_turn_tests::with_guests(|game| {
        game.options.dedicated = Some(Vec::new());
        game.world
            .chunks
            .insert((0, 0), Arc::new(Chunk::empty(0, 0)));
        let pos = (0, 64, 0);
        let barrel = game
            .pack
            .assets
            .registry
            .default_state("minecraft:barrel")
            .unwrap();
        assert!(game.world.set_stored(pos.0, pos.1, pos.2, barrel));
        game.world.block_entities.set_mod_containers(
            [(
                barrel.0,
                Arc::new(ModContainer {
                    slots: 27,
                    menu: Some("minecraft:generic_9x3".into()),
                    ..Default::default()
                }),
            )]
            .into_iter()
            .collect(),
        );
        game.world.block_entities.insert(
            pos,
            BlockEntity::Mod(Box::new(ModBlockEntity::new(
                "test:station".into(),
                ModBlockEntityFields::default(),
            ))),
        );
        let (conn, player, player_entity_id) = {
            let g = &game.lan.as_ref().unwrap().hub.guests[0];
            (g.conn, g.uuid, g.entity_id)
        };
        assert!(stored(game, pos).is_empty(), "a load keeps no empty slot");
        assert!(game.lan_open_container(conn, pos), "the guest opens it");
        assert_eq!(stored(game, pos).len(), 27, "every declared slot");
        // A `merge_data` loads it again: its empty slots are dropped.
        stored(game, pos).clear();
        let context = mod_api::item::menu::MenuButtonContext {
            player,
            player_entity_id,
            pos: [pos.0, pos.1, pos.2],
            id: 0,
        };
        let mut carried = None;
        game.as_guest(conn, |game| game.mod_menu_button(context, &mut carried))
            .unwrap();
        assert_eq!(stored(game, pos).len(), 27, "grown back for the hook");
        // A hook's write to the last slot, by index, lands and is shown.
        let log = ItemStack::new("minecraft:oak_log", 1);
        *stored(game, pos)
            .get_mut(26)
            .expect("the last declared slot") = Some(log.clone());
        let host = game.lan.as_ref().unwrap();
        let shown = Slots::Block(pos)
            .read(&game.world, &host.hub.guests[0])
            .unwrap();
        assert_eq!(shown[26], Some(log));
    });
}
