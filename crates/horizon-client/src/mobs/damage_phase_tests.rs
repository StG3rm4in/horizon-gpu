//! `living_damage_protection` and `living_damage_after_absorption` on a mob's hit
//! (`Mob::hurt_server`), through hooks the level lends as the game lends its own: where each is
//! asked, what it is told and what an answer changes.
use super::sensor_scan_tests::kind;
use super::*;
use crate::health::{DamageHooks, DamageLevel, Hurting, TestLevel};
use horizon_core::geometry::Vec3;
use std::sync::Mutex;

/// What a mob's hit asked, by mob id: `("protection", damage, vanilla points)` and
/// `("health", absorbed, health damage)`.
type Asked = (u32, &'static str, f32, Option<f32>);
static ASKED: Mutex<Vec<Asked>> = Mutex::new(Vec::new());

/// What mob `id`'s hits asked, in order.
fn asked(id: u32) -> Vec<(&'static str, f32, Option<f32>)> {
    let asked = ASKED.lock().unwrap();
    asked
        .iter()
        .filter(|a| a.0 == id)
        .map(|a| (a.1, a.2, a.3))
        .collect()
}

/// Protection points by mob id; the others are not answered.
fn protection(
    _: DamageLevel<'_>,
    hurting: Hurting<'_>,
    damage: f32,
    vanilla: Option<f32>,
) -> Option<f32> {
    let Hurting::Mob(mob, _) = hurting else {
        return None;
    };
    ASKED
        .lock()
        .unwrap()
        .push((mob.id, "protection", damage, vanilla));
    match mob.id {
        9311 => Some(12.5),
        9312 => Some(-12.5),
        9313 => Some(f32::NAN),
        _ => None,
    }
}

/// Health damage by mob id; the others are not answered.
fn health_damage(
    _: DamageLevel<'_>,
    hurting: Hurting<'_>,
    absorbed: f32,
    left: f32,
) -> Option<f32> {
    let Hurting::Mob(mob, _) = hurting else {
        return None;
    };
    ASKED
        .lock()
        .unwrap()
        .push((mob.id, "health", absorbed, Some(left)));
    match mob.id {
        9320 | 9327 => Some(1.0),
        9321 => Some(0.0),
        9322 => Some(5.0),
        9323 => Some(f32::NAN),
        9324 => Some(-3.0),
        9325 => Some(2.0),
        9328 => Some(50.0),
        _ => None,
    }
}

/// A level whose hits ask both questions.
fn asking() -> TestLevel {
    TestLevel::with_hooks(
        0,
        DamageHooks {
            protection: Some(protection),
            after_absorption: Some(health_damage),
            ..DamageHooks::NONE
        },
    )
}

/// A test mob of 10 health, of `species` when given.
fn mob(id: u32, species: Option<(&'static str, Species)>) -> Mob {
    let mut kind = kind();
    if let Some((name, species)) = species {
        let k = Arc::make_mut(&mut kind);
        k.id = name.into();
        k.species = species;
    }
    Mob::new(id, kind, Vec3::ZERO, 0.0)
}

/// Unanswered, the hit is the one a level without these hooks deals, bit for bit.
#[test]
fn unanswered_questions_leave_the_hit_as_it_was() {
    let (mut with_hooks, mut without) = (asking(), TestLevel::new(0));
    let (mut asked_mob, mut plain) = (mob(9310, None), mob(9310, None));
    let hit = Damage::of(DamageKind::Generic);
    assert!(asked_mob.damage(&mut with_hooks.level(), 4.0, hit));
    assert!(plain.damage(&mut without.level(), 4.0, hit));
    assert_eq!(asked_mob.health.to_bits(), plain.health.to_bits());
    assert_eq!(asked_mob.last_hurt.to_bits(), plain.last_hurt.to_bits());
    assert_eq!(asked_mob.invulnerable, plain.invulnerable);
    assert_eq!(asked_mob.health, 6.0);
    assert_eq!(
        asked(9310),
        [("protection", 4.0, Some(0.0)), ("health", 0.0, Some(4.0))]
    );
}

/// A witch's magic hit: the answer replaces the enchantment step, then the witch's own
/// resistance keeps 15 % of what it left.
#[test]
fn an_answer_replaces_the_mobs_protection_before_the_witch_resists() {
    let mut test_level = asking();
    let mut witch = mob(9311, Some(("minecraft:witch", Species::Witch)));
    assert!(witch.damage(&mut test_level.level(), 20.0, Damage::of(DamageKind::Magic)));
    let protected = 20.0_f32 * (1.0 - 12.5 / 25.0);
    let resisted = protected * 0.15;
    assert_eq!(witch.health, 10.0 - resisted);
    assert_eq!(
        asked(9311),
        [
            ("protection", 20.0, Some(0.0)),
            ("health", 0.0, Some(resisted))
        ]
    );
}

/// Points below 0 raise the hit; points that are not a number leave vanilla's step.
#[test]
fn negative_points_raise_the_hit_and_bad_ones_are_ignored() {
    let mut test_level = asking();
    let level = &mut test_level.level();
    let mut raised = mob(9312, None);
    assert!(raised.damage(level, 4.0, Damage::of(DamageKind::Generic)));
    assert_eq!(raised.health, 4.0);
    let mut ignored = mob(9313, None);
    assert!(ignored.damage(level, 4.0, Damage::of(DamageKind::Generic)));
    assert_eq!(ignored.health, 6.0);
}

/// A source that skips the step in vanilla is asked without vanilla points; a hit with no damage
/// left is not asked.
#[test]
fn a_skipped_step_has_no_vanilla_points_and_no_damage_is_not_asked() {
    let mut test_level = asking();
    let level = &mut test_level.level();
    let mut starved = mob(9314, None);
    starved.damage(level, 2.0, Damage::of(DamageKind::Starve));
    let mut boomed = mob(9316, None);
    boomed.damage(level, 2.0, Damage::of(DamageKind::SonicBoom));
    let mut grazed = mob(9315, None);
    grazed.damage(level, 0.0, Damage::of(DamageKind::Generic));
    assert_eq!(asked(9314).first(), Some(&("protection", 2.0, None)));
    assert_eq!(asked(9316).first(), Some(&("protection", 2.0, None)));
    assert!(asked(9315).iter().all(|a| a.0 != "protection"));
}

/// A wolf whose armor takes the hit asks neither question (`Wolf.actuallyHurt` keeps the hit
/// away from the living damage steps).
#[test]
fn a_wolf_whose_armor_takes_the_hit_asks_nothing() {
    let mut test_level = asking();
    let mut wolf = mob(9326, Some(("minecraft:wolf", Species::Wolf)));
    wolf.extra.set_body_stack(Some(crate::items::ItemStack::new(
        "minecraft:wolf_armor",
        1,
    )));
    assert!(wolf.damage(
        &mut test_level.level(),
        4.0,
        Damage::of(DamageKind::MobAttack)
    ));
    assert_eq!(wolf.health, 10.0);
    assert!(wolf.extra.body_damage() > 0);
    assert!(asked(9326).is_empty());
}

/// 6 reaching 4 hearts: the hearts take 4 and the 2 left is edited to 1, all the health loses.
/// The cooldown keeps the hit that came in.
#[test]
fn a_health_answer_changes_only_the_health() {
    let mut test_level = asking();
    let mut m = mob(9320, None);
    m.absorption = 4.0;
    assert!(m.damage(
        &mut test_level.level(),
        6.0,
        Damage::of(DamageKind::Generic)
    ));
    assert_eq!((m.health, m.absorption, m.last_hurt), (9.0, 0.0, 6.0));
    assert_eq!(asked(9320)[1], ("health", 4.0, Some(2.0)));
}

/// Answers of 0, more than the remainder, not a number and below 0 (counted as 0).
#[test]
fn health_answers_of_zero_more_and_bad_values() {
    for (id, health) in [(9321, 10.0), (9322, 5.0), (9323, 8.0), (9324, 10.0)] {
        let mut test_level = asking();
        let mut m = mob(id, None);
        m.absorption = 4.0;
        assert!(m.damage(
            &mut test_level.level(),
            6.0,
            Damage::of(DamageKind::Generic)
        ));
        assert_eq!((m.health, m.absorption), (health, 0.0), "{id}");
    }
}

/// Hearts that take the hit whole: asked with nothing left, and an answer still reaches the
/// health.
#[test]
fn hearts_that_take_the_hit_whole_are_asked_too() {
    let mut test_level = asking();
    let mut m = mob(9325, None);
    m.absorption = 6.0;
    assert!(m.damage(
        &mut test_level.level(),
        6.0,
        Damage::of(DamageKind::Generic)
    ));
    assert_eq!((m.health, m.absorption), (8.0, 0.0));
    assert_eq!(asked(9325)[1], ("health", 6.0, Some(0.0)));
}

/// Inside the cooldown the hit is asked with its difference over the last one, and an answer
/// leaves `lastHurt` alone.
#[test]
fn a_hit_inside_the_cooldown_is_asked_with_its_difference() {
    let mut test_level = asking();
    let level = &mut test_level.level();
    let mut m = mob(9327, None);
    let hit = Damage::of(DamageKind::Generic);
    assert!(m.damage(level, 4.0, hit));
    assert!(m.damage(level, 6.0, hit));
    assert_eq!((m.health, m.last_hurt), (8.0, 6.0));
    let health: Vec<_> = asked(9327)
        .into_iter()
        .filter(|a| a.0 == "health")
        .collect();
    assert_eq!(
        health,
        [("health", 0.0, Some(4.0)), ("health", 0.0, Some(2.0))]
    );
}

/// A killing answer kills as any killing blow does.
#[test]
fn a_killing_answer_kills() {
    let mut test_level = asking();
    let mut m = mob(9328, None);
    assert!(m.damage(
        &mut test_level.level(),
        1.0,
        Damage::of(DamageKind::Generic)
    ));
    assert_eq!(m.health, 0.0);
    assert!(!m.alive());
}
