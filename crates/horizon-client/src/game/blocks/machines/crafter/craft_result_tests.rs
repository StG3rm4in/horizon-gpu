use super::*;
use crate::game::native_entity_refs::tests::with_game;
use horizon_client::menu::{Env, Input, Kind};

const PLAYER: u128 = 42;
const TABLE: [i32; 3] = [1, 100, 0];
const CRAFTER: [i32; 3] = [0, 100, 0];

struct ResultListener;

#[mod_api::__subscriptions]
impl mod_api::Hooks for ResultListener {
    fn craft_result(
        &self,
        host: &dyn mod_api::Host,
        event: &mut mod_api::CraftResultEvent<'_>,
    ) -> Option<Option<mod_api::ItemStack>> {
        if event.recipe.as_deref() != Some("minecraft:oak_planks") {
            return None;
        }
        let size = match (event.player, event.pos) {
            (Some(PLAYER), None) => 2,
            (Some(PLAYER), Some(TABLE)) | (None, Some(CRAFTER)) => 3,
            other => panic!("unexpected craft source: {other:?}"),
        };
        assert_eq!((event.width, event.height), (size, size));
        assert_eq!(event.grid.len(), size * size);
        assert!(event.grid[1..].iter().all(Option::is_none));
        assert_eq!(event.prepared.as_ref().unwrap().count(), 4);
        let input = event.grid[0].as_ref().unwrap();
        if input.count() < 3 {
            return Some(None);
        }
        let id = mod_api::Identifier::parse("minecraft:stick").unwrap();
        Some(Some(
            mod_api::ItemStack::new(host.item_key(&id).unwrap(), 1).unwrap(),
        ))
    }
}

#[test]
#[ignore = "daily"]
fn the_hook_controls_takes_and_each_shift_click_repeat() {
    with_game(|game| {
        let env = Env {
            player: Some(PLAYER),
            ..game.menu_env()
        };
        for (kind, pos) in [(Kind::Inventory, None), (Kind::Crafting, Some(TABLE))] {
            mod_platform::testing::with_mods(Vec::new().into(), || {
                let mut menu = Menu::new(kind);
                menu.set_block_pos(pos);
                menu.set_slot(&env, 1, Some(ItemStack::new("minecraft:oak_log", 2)));
                menu.click(&env, 0, 0, Input::Pickup).unwrap();
                assert_eq!(
                    menu.carried,
                    Some(ItemStack::new("minecraft:oak_planks", 4))
                );
                assert_eq!(menu.slot(1).unwrap().count, 1);
            });

            let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
                "craft_result_test",
                Box::new(ResultListener),
            )]
            .into();
            mod_platform::testing::with_mods(mods, || {
                for input in [Input::Pickup, Input::QuickMove] {
                    let mut menu = Menu::new(kind);
                    menu.set_block_pos(pos);
                    menu.set_slot(&env, 1, Some(ItemStack::new("minecraft:oak_log", 2)));
                    assert!(menu.slot(0).is_none());
                    menu.click(&env, 0, 0, input).unwrap();
                    assert!(menu.carried.is_none());
                    assert!((0..36).all(|i| menu.player_item(i).is_none()));
                    assert_eq!(menu.slot(1).unwrap().count, 2);

                    let stick = ItemStack::new("minecraft:stick", 1);
                    menu.set_slot(&env, 1, Some(ItemStack::new("minecraft:oak_log", 3)));
                    assert_eq!(menu.slot(0), Some(&stick));
                    menu.click(&env, 0, 0, input).unwrap();
                    if input == Input::Pickup {
                        assert_eq!(menu.carried, Some(stick));
                    } else {
                        let given: Vec<_> = (0..36).filter_map(|i| menu.player_item(i)).collect();
                        assert_eq!(given, [&stick]);
                    }
                    assert_eq!(menu.slot(1).unwrap().count, 2);
                    assert!(menu.slot(0).is_none());
                }
            });
        }
    });
}

#[test]
#[ignore = "daily"]
fn a_crafter_refuses_or_ejects_the_hooks_result() {
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "craft_result_test",
        Box::new(ResultListener),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || {
        with_game(|game| {
            let state = game
                .block_state_id("minecraft:crafter[orientation=north_up]")
                .unwrap();
            let [x, y, z] = CRAFTER;
            let pos = BlockPos::new(x, y, z);
            for (count, output) in [(2, None), (3, Some("minecraft:stick"))] {
                let mut crafter = Crafter::default();
                crafter.items[0] = Some(ItemStack::new("minecraft:oak_log", count));
                game.world
                    .block_entities
                    .insert((x, y, z), BlockEntity::Crafter(crafter));
                game.dropped.clear();
                game.crafter_dispense(pos, state).unwrap();
                let crafter = game.crafter_at((x, y, z)).unwrap();
                assert_eq!(
                    crafter.items[0].as_ref().unwrap().count,
                    count - u32::from(output.is_some()),
                );
                match output {
                    None => {
                        assert!(game.dropped.is_empty());
                        assert_eq!(crafter.crafting_ticks, 0);
                    }
                    Some(item) => {
                        assert_eq!(game.dropped.len(), 1);
                        assert_eq!(
                            game.dropped.iter().next().unwrap().stack,
                            ItemStack::new(item, 1)
                        );
                        assert_eq!(crafter.crafting_ticks, CRAFTING_TICKS);
                    }
                }
            }
        });
    });
}
