//! `item_stack_merge` and `item_stack_split` at the menu's gestures, with the library's stand-in
//! for the game's callbacks (`native_stack_hooks::lot_tests`), whose lots hold one date per
//! item. Without a listener each gesture is vanilla's; with the stand-in each keeps every item
//! and every date; a refused answer, or a predicting client, leaves vanilla's result.
use super::*;
use crate::native_stack_hooks::lot_tests::{Mode, assert_conserved, dates, lots, with_mode};
use horizon_core::nbt::Tag;

/// What a menu holds: (where, count, dates).
type Held = Vec<(String, u32, Vec<i32>)>;

/// One place's holding.
fn at(place: &str, count: u32, dates: &[i32]) -> (String, u32, Vec<i32>) {
    (place.to_owned(), count, dates.to_vec())
}

/// What every slot, the cursor and the thrown stacks hold.
fn holdings(menu: &Menu) -> Held {
    let mut held = Vec::new();
    for i in 0..menu.slot_count() {
        if let Some(stack) = menu.slot(i) {
            held.push((format!("slot {i}"), stack.count, dates(stack)));
        }
    }
    if let Some(stack) = &menu.carried {
        held.push(("cursor".to_owned(), stack.count, dates(stack)));
    }
    for stack in &menu.dropped {
        held.push(("thrown".to_owned(), stack.count, dates(stack)));
    }
    held
}

/// `gesture` on a fresh three-row chest menu that `setup` filled, with the stand-in answering
/// as `mode`, on the server or on a predicting client: what the menu holds after. The chest is
/// slots 0 to 26, the main inventory 27 to 53 and the hotbar 54 to 62.
fn chest(
    mode: Mode,
    side: LoopSide,
    setup: fn(&Env, &mut Menu),
    gesture: fn(&Env, &mut Menu),
) -> Held {
    let mut held = Vec::new();
    bare_env_in(&crate::test_resources::loop_context(side), |env| {
        let mut menu = Menu::new(Kind::Chest(3));
        setup(env, &mut menu);
        with_mode(mode, || gesture(env, &mut menu));
        held = holdings(&menu);
    });
    held
}

/// On the server, with the stand-in answering as `mode`.
fn served(mode: Mode, setup: fn(&Env, &mut Menu), gesture: fn(&Env, &mut Menu)) -> Held {
    chest(mode, LoopSide::Server, setup, gesture)
}

fn chest_three_and_hotbar_two(env: &Env, menu: &mut Menu) {
    menu.set_slot(env, 0, Some(lots("bread", &[1, 2, 3])));
    menu.set_player_item(0, Some(lots("bread", &[5, 6])));
}

fn shift_click_chest_slot(env: &Env, menu: &mut Menu) {
    menu.click(env, 0, 0, Input::QuickMove).unwrap();
}

#[test]
fn a_shift_click_joins_a_stack_whose_lots_differ() {
    let (setup, gesture) = (chest_three_and_hotbar_two, shift_click_chest_slot);
    let vanilla = served(Mode::Off, setup, gesture);
    // Vanilla keeps them apart: the chest's stack goes to the hotbar's last free slot.
    let apart = [at("slot 54", 2, &[5, 6]), at("slot 62", 3, &[1, 2, 3])];
    assert_eq!(vanilla, apart);
    let joined = served(Mode::Lots, setup, gesture);
    assert_eq!(joined, [at("slot 54", 5, &[1, 2, 3, 5, 6])]);
    assert_conserved(&joined, &[1, 2, 3, 5, 6]);
    for refused in [Mode::OtherItem, Mode::MakesItems] {
        assert_eq!(served(refused, setup, gesture), vanilla, "{refused:?}");
    }
    // A predicting client asks nothing: the server's slots come with the slot sync.
    let predicted = chest(Mode::Lots, LoopSide::Client, setup, gesture);
    assert_eq!(predicted, vanilla);
}

fn hotbar_capped_at_four(env: &Env, menu: &mut Menu) {
    let mut capped = lots("bread", &[5, 6]);
    capped
        .data_mut()
        .set_other("minecraft:max_stack_size", Some(Tag::Int(4)));
    menu.set_slot(env, 0, Some(lots("bread", &[1, 2, 3])));
    menu.set_player_item(0, Some(capped));
}

#[test]
fn a_shift_click_joins_what_the_slot_takes_and_never_past_its_limit() {
    let (setup, gesture) = (hotbar_capped_at_four, shift_click_chest_slot);
    let vanilla = served(Mode::Off, setup, gesture);
    let joined = served(Mode::Lots, setup, gesture);
    // The capped slot takes two, the oldest; the third goes on to a free slot.
    let want = [at("slot 54", 4, &[1, 2, 5, 6]), at("slot 62", 1, &[3])];
    assert_eq!(joined, want);
    assert_conserved(&joined, &[1, 2, 3, 5, 6]);
    assert_eq!(served(Mode::PastLimit, setup, gesture), vanilla);
}

fn carry_five(_: &Env, menu: &mut Menu) {
    menu.carried = Some(lots("bread", &[1, 2, 3, 4, 5]));
}

fn drag_over_two_slots(env: &Env, menu: &mut Menu) {
    for (slot, button) in [(-999, 0), (0, 1), (1, 1), (-999, 2)] {
        menu.click(env, slot, button, Input::QuickCraft).unwrap();
    }
}

#[test]
fn a_drag_cuts_each_share_from_the_hand() {
    let (setup, gesture) = (carry_five, drag_over_two_slots);
    let vanilla = served(Mode::Off, setup, gesture);
    // Vanilla copies the components to each share and to the hand.
    let all = [1, 2, 3, 4, 5];
    let copies = [
        at("slot 0", 2, &all),
        at("slot 1", 2, &all),
        at("cursor", 1, &all),
    ];
    assert_eq!(vanilla, copies);
    let cut = served(Mode::Lots, setup, gesture);
    let want = [
        at("slot 0", 2, &[1, 2]),
        at("slot 1", 2, &[3, 4]),
        at("cursor", 1, &[5]),
    ];
    assert_eq!(cut, want);
    assert_conserved(&cut, &all);
    for refused in [Mode::OtherItem, Mode::PastLimit] {
        assert_eq!(served(refused, setup, gesture), vanilla, "{refused:?}");
    }
}

fn chest_three(env: &Env, menu: &mut Menu) {
    menu.set_slot(env, 0, Some(lots("bread", &[1, 2, 3])));
}

fn throw_one(env: &Env, menu: &mut Menu) {
    menu.click(env, 0, 0, Input::Throw).unwrap();
}

fn carry_three(_: &Env, menu: &mut Menu) {
    menu.carried = Some(lots("bread", &[1, 2, 3]));
}

fn drop_one_outside(env: &Env, menu: &mut Menu) {
    menu.click(env, -999, 1, Input::Pickup).unwrap();
}

#[test]
fn throwing_one_item_cuts_the_stack() {
    let all = [1, 2, 3];
    let vanilla = served(Mode::Off, chest_three, throw_one);
    assert_eq!(vanilla, [at("slot 0", 2, &all), at("thrown", 1, &all)]);
    let cut = served(Mode::Lots, chest_three, throw_one);
    assert_eq!(cut, [at("slot 0", 2, &[2, 3]), at("thrown", 1, &[1])]);
    assert_conserved(&cut, &all);
    assert_eq!(served(Mode::OtherItem, chest_three, throw_one), vanilla);
    // One item thrown out of the hand, outside the window.
    let vanilla = served(Mode::Off, carry_three, drop_one_outside);
    assert_eq!(vanilla, [at("cursor", 2, &all), at("thrown", 1, &all)]);
    let cut = served(Mode::Lots, carry_three, drop_one_outside);
    assert_eq!(cut, [at("cursor", 2, &[2, 3]), at("thrown", 1, &[1])]);
    assert_conserved(&cut, &all);
}

fn chest_five(env: &Env, menu: &mut Menu) {
    menu.set_slot(env, 0, Some(lots("bread", &[1, 2, 3, 4, 5])));
}

fn take_half(env: &Env, menu: &mut Menu) {
    menu.click(env, 0, 1, Input::Pickup).unwrap();
}

#[test]
fn taking_half_cuts_the_stack() {
    let all = [1, 2, 3, 4, 5];
    let vanilla = served(Mode::Off, chest_five, take_half);
    assert_eq!(vanilla, [at("slot 0", 2, &all), at("cursor", 3, &all)]);
    let cut = served(Mode::Lots, chest_five, take_half);
    let want = [at("slot 0", 2, &[4, 5]), at("cursor", 3, &[1, 2, 3])];
    assert_eq!(cut, want);
    assert_conserved(&cut, &all);
    assert_eq!(served(Mode::MakesItems, chest_five, take_half), vanilla);
    let predicted = chest(Mode::Lots, LoopSide::Client, chest_five, take_half);
    assert_eq!(predicted, vanilla);
}

fn hotbar_five_and_a_slot_of_two(_: &Env, menu: &mut Menu) {
    menu.set_container_limits(vec![Some(2)]);
    menu.set_player_item(0, Some(lots("bread", &[1, 2, 3, 4, 5])));
}

fn number_key_one(env: &Env, menu: &mut Menu) {
    menu.click(env, 0, 0, Input::Swap).unwrap();
}

#[test]
fn a_number_key_swap_into_a_smaller_slot_cuts_the_stack() {
    let (setup, gesture) = (hotbar_five_and_a_slot_of_two, number_key_one);
    let all = [1, 2, 3, 4, 5];
    let vanilla = served(Mode::Off, setup, gesture);
    assert_eq!(vanilla, [at("slot 0", 2, &all), at("slot 54", 3, &all)]);
    let cut = served(Mode::Lots, setup, gesture);
    let want = [at("slot 0", 2, &[1, 2]), at("slot 54", 3, &[3, 4, 5])];
    assert_eq!(cut, want);
    assert_conserved(&cut, &all);
    assert_eq!(served(Mode::OtherItem, setup, gesture), vanilla);
}

fn hotbar_two(_: &Env, menu: &mut Menu) {
    menu.set_player_item(0, Some(lots("bread", &[5, 6])));
}

fn give_three(env: &Env, menu: &mut Menu) {
    let mut bread = lots("bread", &[1, 2, 3]);
    menu.give(env, &mut bread);
}

#[test]
fn inventory_add_joins_a_stack_whose_lots_differ() {
    let vanilla = served(Mode::Off, hotbar_two, give_three);
    let apart = [at("slot 54", 2, &[5, 6]), at("slot 55", 3, &[1, 2, 3])];
    assert_eq!(vanilla, apart);
    let joined = served(Mode::Lots, hotbar_two, give_three);
    assert_eq!(joined, [at("slot 54", 5, &[1, 2, 3, 5, 6])]);
    assert_conserved(&joined, &[1, 2, 3, 5, 6]);
    for refused in [Mode::OtherItem, Mode::MakesItems] {
        let held = served(refused, hotbar_two, give_three);
        assert_eq!(held, vanilla, "{refused:?}");
    }
}

/// The crafting grid's take uses up one item of each ingredient: with the stand-in, its oldest.
#[test]
fn the_crafting_grid_uses_the_oldest_item_of_each_ingredient() {
    use crate::crafting::{Ingredient, Recipe, Template};
    bare_env(|base| {
        let mut recipes = Recipes::empty();
        recipes.crafting.push((
            "lots".into(),
            Recipe::Shapeless {
                ingredients: vec![Ingredient::of(vec!["minecraft:wheat".into()])],
                result: Template {
                    item: Some("test:result".into()),
                    count: 1,
                    damage: 0,
                    extra: None,
                    components: None,
                },
            },
        ));
        let env = Env {
            recipes: &recipes,
            ..*base
        };
        for (mode, left) in [
            (Mode::Off, vec![1, 2, 3]),
            (Mode::Lots, vec![2, 3]),
            (Mode::OtherItem, vec![1, 2, 3]),
        ] {
            let mut menu = Menu::new(Kind::Crafting);
            menu.set_slot(&env, 1, Some(lots("wheat", &[1, 2, 3])));
            let result = menu.slot(0).map(|s| s.item.to_string());
            assert_eq!(result.as_deref(), Some("test:result"));
            with_mode(mode, || menu.click(&env, 0, 0, Input::Pickup).unwrap());
            let cell = menu.slot(1).map(|s| (s.count, dates(s)));
            assert_eq!(cell, Some((2, left)), "{mode:?}");
        }
    });
}
