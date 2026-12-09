//! `item_stack_merge` and `item_stack_split` at a guest's clicks on the host (`lan::menu`), with
//! the library's stand-in for the game's callbacks (`native_stack_hooks::lot_tests`), whose lots
//! hold one date per item. Without a listener each click is vanilla's; with the stand-in each
//! keeps every item and every date; a refused answer leaves vanilla's result.
use super::*;
use crate::native_stack_hooks::lot_tests::{Mode, assert_conserved, dates, lots, with_mode};

/// What the chest and the guest hold: (where, count, dates).
type Held = Vec<(String, u32, Vec<i32>)>;

/// One place's holding.
fn at(place: &str, count: u32, dates: &[i32]) -> (String, u32, Vec<i32>) {
    (place.to_owned(), count, dates.to_vec())
}

/// A guest's `clicks` (slot, button, click mode) on a 27-slot chest that `setup` filled, whose
/// slots hold up to `limits`, with the stand-in answering as `mode`: what the chest, the guest's
/// inventory, off hand and hand, and the thrown stacks hold after. In the view, the chest is
/// slots 0 to 26, the main inventory 27 to 53 and the hotbar 54 to 62.
fn guest_clicks(
    mode: Mode,
    setup: fn(&mut [Option<ItemStack>], &mut Guest),
    limits: Vec<Option<u32>>,
    clicks: &[(i32, i32, i32)],
) -> Held {
    let rules = ItemRules(Items::for_tests(Default::default()));
    let mut guest = guest();
    let mut chest: Vec<Option<ItemStack>> = vec![None; 27];
    setup(&mut chest, &mut guest);
    let context = crate::test_resources::loop_context(LoopSide::Server);
    let mut thrown = Vec::new();
    {
        let mut view = View {
            guest: &mut guest,
            container: Some(&mut chest),
            shulker: false,
            container_limits: limits,
            hidden: &[],
            sounds: Vec::new(),
            slot_snapshot: Default::default(),
            loop_context: &context,
        };
        let mut drag = None;
        with_mode(mode, || {
            for &(slot, button, kind) in clicks {
                let (drops, _) = click(&mut view, &mut drag, slot, button, kind, &rules);
                thrown.extend(drops);
            }
        });
    }
    let mut held = Vec::new();
    for (i, stack) in chest.iter().enumerate() {
        if let Some(stack) = stack {
            held.push((format!("chest {i}"), stack.count, dates(stack)));
        }
    }
    for (i, stack) in guest.inventory.iter().enumerate() {
        if let Some(stack) = stack {
            held.push((format!("inventory {i}"), stack.count, dates(stack)));
        }
    }
    if let Some(stack) = &guest.offhand {
        held.push(("off hand".to_owned(), stack.count, dates(stack)));
    }
    if let Some(stack) = &guest.carried {
        held.push(("cursor".to_owned(), stack.count, dates(stack)));
    }
    for stack in &thrown {
        held.push(("thrown".to_owned(), stack.count, dates(stack)));
    }
    held
}

fn chest_three_and_hotbar_two(chest: &mut [Option<ItemStack>], guest: &mut Guest) {
    chest[0] = Some(lots("bread", &[1, 2, 3]));
    guest.inventory[0] = Some(lots("bread", &[5, 6]));
}

#[test]
fn a_guests_shift_click_joins_a_stack_whose_lots_differ() {
    let shift = [(0, 0, input::QUICK_MOVE)];
    let setup = chest_three_and_hotbar_two;
    let vanilla = guest_clicks(Mode::Off, setup, Vec::new(), &shift);
    // Vanilla keeps them apart: the chest's stack goes to the hotbar's last free slot.
    let apart = [
        at("inventory 0", 2, &[5, 6]),
        at("inventory 8", 3, &[1, 2, 3]),
    ];
    assert_eq!(vanilla, apart);
    let joined = guest_clicks(Mode::Lots, setup, Vec::new(), &shift);
    assert_eq!(joined, [at("inventory 0", 5, &[1, 2, 3, 5, 6])]);
    assert_conserved(&joined, &[1, 2, 3, 5, 6]);
    for refused in [Mode::OtherItem, Mode::MakesItems] {
        let held = guest_clicks(refused, setup, Vec::new(), &shift);
        assert_eq!(held, vanilla, "{refused:?}");
    }
}

fn carry_five(_: &mut [Option<ItemStack>], guest: &mut Guest) {
    guest.carried = Some(lots("bread", &[1, 2, 3, 4, 5]));
}

#[test]
fn a_guests_drag_cuts_each_share_from_the_hand() {
    let drag = [
        (-999, 0, input::QUICK_CRAFT),
        (0, 1, input::QUICK_CRAFT),
        (1, 1, input::QUICK_CRAFT),
        (-999, 2, input::QUICK_CRAFT),
    ];
    let all = [1, 2, 3, 4, 5];
    let vanilla = guest_clicks(Mode::Off, carry_five, Vec::new(), &drag);
    let copies = [
        at("chest 0", 2, &all),
        at("chest 1", 2, &all),
        at("cursor", 1, &all),
    ];
    assert_eq!(vanilla, copies);
    let cut = guest_clicks(Mode::Lots, carry_five, Vec::new(), &drag);
    let want = [
        at("chest 0", 2, &[1, 2]),
        at("chest 1", 2, &[3, 4]),
        at("cursor", 1, &[5]),
    ];
    assert_eq!(cut, want);
    assert_conserved(&cut, &all);
    for refused in [Mode::OtherItem, Mode::PastLimit] {
        let held = guest_clicks(refused, carry_five, Vec::new(), &drag);
        assert_eq!(held, vanilla, "{refused:?}");
    }
}

fn chest_three(chest: &mut [Option<ItemStack>], _: &mut Guest) {
    chest[0] = Some(lots("bread", &[1, 2, 3]));
}

fn carry_three(_: &mut [Option<ItemStack>], guest: &mut Guest) {
    guest.carried = Some(lots("bread", &[1, 2, 3]));
}

#[test]
fn a_guest_throwing_one_item_cuts_the_stack() {
    let all = [1, 2, 3];
    let throw = [(0, 0, input::THROW)];
    let vanilla = guest_clicks(Mode::Off, chest_three, Vec::new(), &throw);
    assert_eq!(vanilla, [at("chest 0", 2, &all), at("thrown", 1, &all)]);
    let cut = guest_clicks(Mode::Lots, chest_three, Vec::new(), &throw);
    assert_eq!(cut, [at("chest 0", 2, &[2, 3]), at("thrown", 1, &[1])]);
    assert_conserved(&cut, &all);
    let refused = guest_clicks(Mode::OtherItem, chest_three, Vec::new(), &throw);
    assert_eq!(refused, vanilla);
    // One item thrown out of the hand, outside the window.
    let outside = [(-999, 1, input::PICKUP)];
    let vanilla = guest_clicks(Mode::Off, carry_three, Vec::new(), &outside);
    assert_eq!(vanilla, [at("cursor", 2, &all), at("thrown", 1, &all)]);
    let cut = guest_clicks(Mode::Lots, carry_three, Vec::new(), &outside);
    assert_eq!(cut, [at("cursor", 2, &[2, 3]), at("thrown", 1, &[1])]);
    assert_conserved(&cut, &all);
}

fn chest_five(chest: &mut [Option<ItemStack>], _: &mut Guest) {
    chest[0] = Some(lots("bread", &[1, 2, 3, 4, 5]));
}

#[test]
fn a_guest_taking_half_cuts_the_stack() {
    let all = [1, 2, 3, 4, 5];
    let half = [(0, 1, input::PICKUP)];
    let vanilla = guest_clicks(Mode::Off, chest_five, Vec::new(), &half);
    assert_eq!(vanilla, [at("chest 0", 2, &all), at("cursor", 3, &all)]);
    let cut = guest_clicks(Mode::Lots, chest_five, Vec::new(), &half);
    let want = [at("chest 0", 2, &[4, 5]), at("cursor", 3, &[1, 2, 3])];
    assert_eq!(cut, want);
    assert_conserved(&cut, &all);
    let refused = guest_clicks(Mode::MakesItems, chest_five, Vec::new(), &half);
    assert_eq!(refused, vanilla);
}

fn chest_one_and_hotbar_five(chest: &mut [Option<ItemStack>], guest: &mut Guest) {
    chest[0] = Some(lots("bread", &[7]));
    guest.inventory[0] = Some(lots("bread", &[1, 2, 3, 4, 5]));
}

/// A number key into a chest slot that holds two at most: the hotbar's stack is cut, and the
/// chest's displaced item goes back through `Inventory.add`, where it joins the hotbar's rest.
#[test]
fn a_guests_swap_cuts_the_stack_and_the_displaced_item_joins_its_like() {
    let swap = [(0, 0, input::SWAP)];
    let setup = chest_one_and_hotbar_five;
    let all = [1, 2, 3, 4, 5];
    let vanilla = guest_clicks(Mode::Off, setup, vec![Some(2)], &swap);
    let apart = [
        at("chest 0", 2, &all),
        at("inventory 0", 3, &all),
        at("inventory 1", 1, &[7]),
    ];
    assert_eq!(vanilla, apart);
    let joined = guest_clicks(Mode::Lots, setup, vec![Some(2)], &swap);
    let want = [
        at("chest 0", 2, &[1, 2]),
        at("inventory 0", 4, &[3, 4, 5, 7]),
    ];
    assert_eq!(joined, want);
    assert_conserved(&joined, &[1, 2, 3, 4, 5, 7]);
    let refused = guest_clicks(Mode::OtherItem, setup, vec![Some(2)], &swap);
    assert_eq!(refused, vanilla);
}
