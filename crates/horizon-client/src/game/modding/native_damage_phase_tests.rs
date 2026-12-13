//! `living_damage_protection` and `living_damage_after_absorption` heard by a trait mod through
//! the game's own hooks, beside `living_damage_pre` and `living_damage_post`: the phases' order,
//! what each is told (what a Pre observer such as Bodyhealth's reads included), and what an
//! answer changes on a mob's and a player's hit.
use super::entity::damage_level_of;
use super::native_entity_refs::tests::{bind_local_player, with_game};
use horizon_client::command::args::GameMode;
use horizon_client::health::Hurting;
use horizon_client::mobs::{Damage, DamageKind, Mob};
use horizon_client::motion::PlayerMotion;
use horizon_core::geometry::Vec3;
use mod_api::{
    self, Hooks, HurtSource, LevelRandomHost, LivingDamageAfterAbsorptionEvent,
    LivingDamagePostEvent, LivingDamagePreEvent, LivingDamageProtectionEvent, Reduction,
};
use std::sync::{Arc, Mutex};

/// What the probe heard, by entity: the phases in order; the protection question's damage and
/// vanilla points; Pre's new damage and enchantment reduction; the hearts' share and the health
/// damage left; Post's health damage and absorption reduction.
#[derive(Debug, Default)]
struct Heard {
    order: Vec<(&'static str, i32)>,
    protection: Vec<(i32, f32, Option<f32>)>,
    pre: Vec<(i32, f32, f32)>,
    after: Vec<(i32, f32, f32)>,
    post: Vec<(i32, f32, f32)>,
}

/// The test mod: 228001's protection is 12.5 points and 228003's -12.5; 228002's and 228004's
/// health damage is 1.
struct Probe(Arc<Mutex<Heard>>);

#[mod_api::__subscriptions]
impl Hooks for Probe {
    fn living_damage_protection(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut LivingDamageProtectionEvent<'_>,
    ) {
        let mut log = self.0.lock().unwrap();
        log.order.push(("protection", event.entity));
        log.protection
            .push((event.entity, event.damage_before, event.vanilla_points));
        match event.entity {
            228001 => *event.protection_points = Some(12.5),
            228003 => *event.protection_points = Some(-12.5),
            _ => {}
        }
    }
    fn living_damage_pre(&self, _: &mut dyn LevelRandomHost, event: &mut LivingDamagePreEvent<'_>) {
        let mut log = self.0.lock().unwrap();
        log.order.push(("pre", event.entity));
        let enchantments = event.container.reduction(Reduction::Enchantments);
        log.pre
            .push((event.entity, event.container.new_damage(), enchantments));
    }
    fn living_damage_after_absorption(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut LivingDamageAfterAbsorptionEvent<'_>,
    ) {
        let mut log = self.0.lock().unwrap();
        log.order.push(("absorption", event.entity));
        log.after
            .push((event.entity, event.absorbed, event.health_damage));
        if matches!(event.entity, 228002 | 228004) {
            event.new_health_damage = 1.0;
        }
    }
    fn living_damage_post(
        &self,
        _: &mut dyn LevelRandomHost,
        event: &mut LivingDamagePostEvent<'_>,
    ) {
        let mut log = self.0.lock().unwrap();
        log.order.push(("post", event.entity));
        let absorption = event.container.reduction(Reduction::Absorption);
        log.post
            .push((event.entity, event.container.health_damage(), absorption));
    }
}

/// Runs `test` in a game with the probe installed, and returns what it heard.
fn heard(test: impl FnOnce(&mut super::Game<'_>)) -> Heard {
    let log = Arc::new(Mutex::new(Heard::default()));
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "probe",
        Box::new(Probe(log.clone())),
    )]
    .into();
    mod_platform::testing::with_mods(mods, || with_game(test));
    std::mem::take(&mut *log.lock().unwrap())
}

fn mob(game: &super::Game<'_>, id: u32, kind: &str) -> Mob {
    let kind = game.res.mob_types().get(kind).unwrap().clone();
    Mob::new(id, kind, Vec3::ZERO, 0.0)
}

fn survival_player(game: &mut super::Game<'_>, id: u32) {
    game.player = Some(PlayerMotion::new(game.motion, Vec3::ZERO).unwrap());
    bind_local_player(game, id, u128::from(id));
    game.set_game_mode(GameMode::Survival);
}

/// The phases of a mob's hit in order. Pre reads the step's result and its reduction, which add
/// up to what entered the step, as a Pre observer reconstructing the raw hit needs.
#[test]
#[ignore = "daily"]
fn a_mobs_hit_asks_protection_before_pre_and_health_after_the_hearts() {
    let heard = heard(|game| {
        let mut pig = mob(game, 228001, "minecraft:pig");
        assert!(pig.damage(damage_level_of!(game), 8.0, Damage::of(DamageKind::Generic)));
        assert_eq!(pig.health, 6.0);
        // The cooldown remembers the hit that came in: the answer is not Pre's change.
        assert_eq!(pig.last_hurt, 8.0);
    });
    let phases = ["protection", "pre", "absorption", "post"];
    assert_eq!(heard.order, phases.map(|phase| (phase, 228001)));
    assert_eq!(heard.protection, [(228001, 8.0, Some(0.0))]);
    assert_eq!(heard.pre, [(228001, 4.0, 4.0)]);
    assert_eq!(heard.after, [(228001, 0.0, 4.0)]);
    assert_eq!(heard.post, [(228001, 4.0, 0.0)]);
}

/// 6 on a pig with 4 hearts: they take 4, and the 2 left is answered as 1.
#[test]
#[ignore = "daily"]
fn a_health_answer_spends_the_mobs_hearts_and_changes_only_its_health() {
    let heard = heard(|game| {
        let mut pig = mob(game, 228002, "minecraft:pig");
        pig.absorption = 4.0;
        assert!(pig.damage(damage_level_of!(game), 6.0, Damage::of(DamageKind::Generic)));
        assert_eq!((pig.health, pig.absorption, pig.last_hurt), (9.0, 0.0, 6.0));
    });
    assert_eq!(heard.after, [(228002, 4.0, 2.0)]);
    assert_eq!(heard.post, [(228002, 1.0, 4.0)]);
}

/// A player's hit with negative protection: the step raises 2 to 3, Pre sees 3 and an
/// enchantment reduction of -1, and the health loses 3.
#[test]
#[ignore = "daily"]
fn a_players_hit_runs_the_phases_in_order_with_signed_protection() {
    let heard = heard(|game| {
        survival_player(game, 228003);
        assert!(game.hurt_player_from(2.0, None, "minecraft:generic", Some(None), false));
        assert_eq!(game.player.as_ref().unwrap().health.health(), 17.0);
    });
    let phases = ["protection", "pre", "absorption", "post"];
    assert_eq!(heard.order, phases.map(|phase| (phase, 228003)));
    assert_eq!(heard.protection, [(228003, 2.0, Some(0.0))]);
    assert_eq!(heard.pre, [(228003, 3.0, -1.0)]);
    assert_eq!(heard.after, [(228003, 0.0, 3.0)]);
    assert_eq!(heard.post, [(228003, 3.0, 0.0)]);
}

/// Hearts granted in the tick are spent first, and the health answer comes after them.
#[test]
#[ignore = "daily"]
fn hearts_granted_in_the_tick_are_spent_before_the_players_health_answer() {
    let heard = heard(|game| {
        survival_player(game, 228004);
        let player = game.player.as_mut().unwrap();
        player
            .set_modifier(
                "minecraft:max_absorption",
                "test:absorption",
                10.0,
                "add_value",
                true,
            )
            .unwrap();
        player.set_health(4.0, true).unwrap();
        assert!(game.hurt_player_from(6.0, None, "minecraft:generic", Some(None), false));
        let health = &game.player.as_ref().unwrap().health;
        assert_eq!((health.health(), health.absorption()), (19.0, 0.0));
    });
    assert_eq!(heard.after, [(228004, 4.0, 2.0)]);
    assert_eq!(heard.post, [(228004, 1.0, 4.0)]);
}

/// Without a listener neither question is put: no event is built and nothing is answered.
#[test]
#[ignore = "daily"]
fn without_a_listener_neither_phase_answers() {
    mod_platform::testing::with_mods(Vec::<mod_api::ModEntry>::new().into(), || {
        with_game(|game| {
            let source = HurtSource {
                damage_type: "minecraft:generic",
                causing: 0,
                direct: 0,
                position: None,
            };
            let player = Hurting::Player(228005, source);
            let protection = damage_level_of!(game).damage_protection(player, 2.0, Some(30.0));
            assert_eq!(protection, None);
            let player = Hurting::Player(228005, source);
            let health = damage_level_of!(game).damage_after_absorption(player, 0.0, 2.0);
            assert_eq!(health, None);
        })
    });
}
