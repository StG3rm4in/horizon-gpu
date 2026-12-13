use super::*;

/// Glides a survival or creative guest for 20 ticks with `components` on a stick in `hand`
/// (4 main, 5 off), or an elytra in the chest slot when `components` is `None`, and returns
/// the worn stack's damage.
fn glide(hand: usize, creative: bool, components: Option<&str>) -> u32 {
    mod_platform::testing::with_mods(Default::default(), || {
        let mut damage = None;
        crate::game::native_guest_turn_tests::with_guests(|game| {
            let elytra = components.is_none();
            let mut stack = ItemStack::new(
                if elytra {
                    "minecraft:elytra"
                } else {
                    "minecraft:stick"
                },
                1,
            );
            if let Some(components) = components {
                let tag = horizon_client::item_data::command_components(components).unwrap();
                let (_, extra) = horizon_client::item_data::decode_components(Some(&tag));
                stack.extra = extra;
            }
            let body = horizon_client::motion::PlayerMotion::new(
                game.motion,
                horizon_core::geometry::Vec3::new(3.0, 80.0, 5.0),
            )
            .unwrap();
            game.lan
                .as_mut()
                .unwrap()
                .hub
                .update_guest(12, |g| {
                    g.game_mode = if creative { 1 } else { 0 };
                    g.on_ground = false;
                    g.fall_flying = true;
                    g.motion = Some(Box::new(body));
                    g.armor = Default::default();
                    if elytra {
                        g.armor[1] = Some(stack);
                    } else if hand == 4 {
                        g.inventory[g.selected] = Some(stack);
                    } else {
                        g.offhand = Some(stack);
                    }
                })
                .unwrap();
            for _ in 0..20 {
                game.guest_glide_tick(12, -1.0);
            }
            let g = game.lan.as_ref().unwrap().hub.guest(12).unwrap();
            let stack = if elytra {
                g.armor[1].as_ref()
            } else if hand == 4 {
                g.inventory[g.selected].as_ref()
            } else {
                g.offhand.as_ref()
            }
            .unwrap();
            damage = Some(stack.damage);
        });
        damage.unwrap()
    })
}

#[test]
#[ignore = "daily"]
fn last_point_glide_wear_and_unbreaking() {
    use horizon_core::{equipment_slot::EquipmentSlot, geometry::Vec3, nbt::Tag};
    use mod_api::{
        CanUseLastGliderDurabilityEvent, Hooks, ItemPart, ModEntry, Registrar, RegistrationContext,
    };

    struct Glider;
    #[mod_api::horizon_part]
    impl ItemPart for Glider {
        fn can_use_last_glider_durability(&self, event: &mut CanUseLastGliderDurabilityEvent<'_>) {
            assert_eq!(event.slot, EquipmentSlot::Chest);
            assert_eq!(event.stack.damage(), 431);
            event.usable = event
                .stack
                .components()
                .is_some_and(|patch| patch.as_nbt().contains_key(&"minecraft:custom_data".into()));
        }
    }

    struct Flight;
    #[mod_api::__subscriptions]
    impl Hooks for Flight {
        fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
            let key = r.item_key("minecraft:elytra");
            r.item_part(key, Glider);
        }
    }

    let mods: mod_api::Mods = vec![ModEntry::new("last-point-test", Box::new(Flight))].into();
    mod_platform::testing::with_mods(mods, || {
        crate::game::native_guest_turn_tests::with_guests(|game| {
            let mut ordinary = ItemStack::new("minecraft:elytra", 1);
            ordinary.damage = 431;
            let mut opted_in = ordinary.clone();
            opted_in.data_mut().set_other(
                "minecraft:custom_data",
                Some(Tag::compound([("flight_test", Tag::Byte(1))])),
            );
            let mut removed = opted_in.clone();
            removed
                .data_mut()
                .set_other("!minecraft:glider", Some(Tag::Compound(Default::default())));
            let mut enchanted = opted_in.clone();
            enchanted.enchant("minecraft:unbreaking", 3);
            let mut saved = 0;
            let mut broken = 0;
            for (stack, creative, expected) in [
                (ordinary, false, Some((true, false))),
                (removed, false, Some((true, false))),
                (opted_in.clone(), true, Some((true, true))),
                (opted_in.clone(), false, Some((false, false))),
            ]
            .into_iter()
            .chain((0..32).map(|_| (enchanted.clone(), false, None)))
            {
                let body = horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    Vec3::new(3.0, 80.0, 5.0),
                )
                .unwrap();
                game.lan
                    .as_mut()
                    .unwrap()
                    .hub
                    .update_guest(12, |g| {
                        g.game_mode = if creative { 1 } else { 0 };
                        g.on_ground = false;
                        g.fall_flying = true;
                        g.motion = Some(Box::new(body));
                        g.armor[1] = Some(stack);
                    })
                    .unwrap();
                for _ in 0..21 {
                    game.guest_glide_tick(12, -1.0);
                }
                let guest = game.lan.as_ref().unwrap().hub.guest(12).unwrap();
                let result = (guest.armor[1].is_some(), guest.fall_flying);
                if let Some(expected) = expected {
                    assert_eq!(result, expected);
                } else if result.0 {
                    assert!(result.1);
                    assert_eq!(guest.armor[1].as_ref().unwrap().damage, 431);
                    saved += 1;
                } else {
                    assert!(!result.1);
                    broken += 1;
                }
            }
            assert!(saved > 0 && broken > 0, "saved={saved}, broken={broken}");

            let husk = game.res.mob_types().get("minecraft:husk").unwrap().clone();
            let mut mob = horizon_client::mobs::Mob::new(91, husk, Vec3::new(8.0, 80.0, 5.0), 0.0);
            mob.set_equipment_stack(EquipmentSlot::Chest as usize, Some(opted_in));
            game.mobs.push(mob);
            game.wear_mob_glider(91, EquipmentSlot::Chest);
            assert!(
                horizon_client::mobs::finalize::equipment_stack(
                    game.mobs.iter().find(|m| m.id == 91).unwrap(),
                    EquipmentSlot::Chest,
                )
                .is_none()
            );
        });
    });
}

const MAIN_HAND: &str = "[minecraft:glider={},minecraft:equippable={slot:\"mainhand\"},minecraft:max_damage=10,minecraft:damage=0,minecraft:max_stack_size=1]";
const OFF_HAND: &str = "[minecraft:glider={},minecraft:equippable={slot:\"offhand\"},minecraft:max_damage=10,minecraft:damage=0,minecraft:max_stack_size=1]";
/// `ItemStack.isDamageableItem` needs a `damage` component too: this one glides but never wears.
const NO_DAMAGE: &str = "[minecraft:glider={},minecraft:equippable={slot:\"mainhand\"},minecraft:max_damage=10,minecraft:max_stack_size=1]";

#[test]
#[ignore = "daily"]
fn main_hand_glide_wear() {
    assert_eq!(glide(4, false, Some(MAIN_HAND)), 1);
}
#[test]
#[ignore = "daily"]
fn off_hand_glide_wear() {
    assert_eq!(glide(5, false, Some(OFF_HAND)), 1);
}
#[test]
#[ignore = "daily"]
fn creative_glide_wear() {
    assert_eq!(glide(4, true, Some(MAIN_HAND)), 0);
}
#[test]
#[ignore = "daily"]
fn chest_glide_wear() {
    assert_eq!(glide(1, false, None), 1);
}
#[test]
#[ignore = "daily"]
fn a_glider_without_a_damage_component_glides_but_never_wears() {
    assert_eq!(glide(4, false, Some(NO_DAMAGE)), 0);
}
