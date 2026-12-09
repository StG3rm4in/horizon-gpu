//! `item_stack_merge` and `item_stack_split` at a hopper's transfers, with a real listener
//! (`api_values::stack_lots_tests::Lots`): inserting joins a stack whose lots differ, and taking
//! one item hands out the oldest.
use super::*;
use crate::game::api_values::stack_lots_tests::{Lots, engine_dates, mods, stick};
use crate::game::native_machines::tests::server_game;

/// What slot 0 of `view` holds: its count and dates.
fn slot_zero(game: &Game<'_>, view: &View) -> Option<(u32, Vec<i32>)> {
    let containers = game.containers();
    let stack = containers.get(view, 0)?;
    Some((stack.count, engine_dates(stack)))
}

#[test]
#[ignore = "daily"]
fn a_hopper_joins_what_it_inserts_and_takes_the_oldest_item() {
    if std::env::var_os("HORIZON_TEST_RESOURCES").is_none() {
        return;
    }
    let lots = mods(Lots);
    crate::game::api_values::install_parts(&lots).unwrap();
    crate::game::api_values::install_stack_hooks();
    mod_platform::testing::with_mods(lots, || {
        let mut game = server_game();
        let (hopper, chest) = ((2, 4, 3), (2, 5, 3));
        for (pos, block) in [(hopper, "minecraft:hopper"), (chest, "minecraft:chest")] {
            let state = game.pack.assets.registry.default_state(block).unwrap();
            game.world.set(pos.0, pos.1, pos.2, state).unwrap();
        }
        let slots = vec![Some(stick(&[5, 6]))];
        game.world
            .block_entities
            .insert(chest, BlockEntity::Chest(slots));
        game.world
            .block_entities
            .insert(hopper, BlockEntity::Chest(vec![None; 5]));
        // Inserting into the chest joins its sticks, whose lots differ.
        let into = game
            .containers()
            .view(chest, false)
            .expect("the chest's view");
        let rest = game.add_item(None, &into, stick(&[1, 2, 3]), Some(Direction::Down));
        assert_eq!(rest, None);
        assert_eq!(slot_zero(&game, &into), Some((5, vec![1, 2, 3, 5, 6])));
        // The hopper below takes one: the oldest.
        let below = game
            .containers()
            .view(hopper, false)
            .expect("the hopper's view");
        let took = game.suck_from_container(chest, [2.5, 5.5, 3.5], &below);
        assert_eq!(took, Some(true));
        assert_eq!(slot_zero(&game, &below), Some((1, vec![1])));
        assert_eq!(slot_zero(&game, &into), Some((4, vec![2, 3, 5, 6])));
    });
}
