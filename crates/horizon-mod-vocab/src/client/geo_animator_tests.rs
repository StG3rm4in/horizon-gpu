use super::*;
use crate::{GeoModel, Identifier, parse_geo_animations, parse_geo_model};
use serde_json::json;

const IDLE: usize = 0;
const WALK: usize = 1;
const ATTACK: usize = 2;
const HELD: usize = 3;
const LOOPED: usize = 4;
const ONCE: usize = 5;

/// A model of one bone, `b`, at the origin, and six animations of its position, each 1 s long:
/// idle and walk hold x at 1 and 2; attack plays once from 10 to 20; held, looped and once go
/// from 0 to 4 with their loop modes.
struct Fixture {
    model: GeoModel,
    animations: Vec<(GeoAnimation, KeyframeAnimation)>,
}

impl Fixture {
    fn new() -> Self {
        let model = serde_json::to_vec(&json!({
            "format_version": "1.12.0",
            "minecraft:geometry": [{
                "description": {
                    "identifier": "geometry.test", "texture_width": 16, "texture_height": 16
                },
                "bones": [{"name": "b", "pivot": [0, 0, 0]}]
            }]
        }))
        .unwrap();
        let model = parse_geo_model(&model, None).unwrap();
        let ramp = || json!({"b": {"position": {"0": [0, 0, 0], "1": [4, 0, 0]}}});
        let constant = |x: f32| json!({"b": {"position": [x, 0, 0]}});
        let attack = json!({"b": {"position": {"0": [10, 0, 0], "1": [20, 0, 0]}}});
        let bytes = serde_json::to_vec(&json!({"format_version": "1.8.0", "animations": {
            "idle": {"loop": true, "animation_length": 1, "bones": constant(1.0)},
            "walk": {"loop": true, "animation_length": 1, "bones": constant(2.0)},
            "attack": {"animation_length": 1, "bones": attack},
            "held": {"loop": "hold_on_last_frame", "animation_length": 1, "bones": ramp()},
            "looped": {"loop": true, "animation_length": 1, "bones": ramp()},
            "once": {"animation_length": 1, "bones": ramp()}
        }}))
        .unwrap();
        let id = Identifier::parse("test:geo_animator").unwrap();
        let parsed = parse_geo_animations(&bytes, &id).unwrap();
        // `json!` sorts an object's keys, so the animations are put in the constants' order by
        // name.
        let animations = ["idle", "walk", "attack", "held", "looped", "once"]
            .into_iter()
            .map(|name| {
                let animation = parsed.iter().find(|a| a.name == name).unwrap().clone();
                let baked = animation.bake(&model).unwrap();
                (animation, baked)
            })
            .collect();
        Self { model, animations }
    }

    /// Bone `b`'s x once `animator` poses the model at `age`.
    fn x(&self, animator: &GeoAnimator, age: f32) -> f32 {
        let mut root = self.model.root.clone();
        animator.pose(&self.animations, age, &mut root);
        root.get_child("b").unwrap().x
    }

    fn finished(&self, animator: &GeoAnimator, age: f32) -> bool {
        animator.finished(&self.animations, age)
    }
}

fn assert_near(actual: f32, expected: f32) {
    assert!(
        (actual - expected).abs() < 1e-4,
        "{actual} is not {expected}"
    );
}

/// A change of base fades: 0, 50 and 100 % of the new one over `fade_ticks`. The first base
/// shows at once, `play` with the same index does not restart it, and a fade of 0 switches at
/// once.
#[test]
fn fades_weigh_the_two_animations() {
    let fixture = Fixture::new();
    let mut animator = GeoAnimator::new(10.0);
    animator.play(IDLE, 0.0);
    assert_near(fixture.x(&animator, 5.0), 1.0);
    animator.play(WALK, 20.0);
    for (age, x) in [(20.0, 1.0), (25.0, 1.5), (30.0, 2.0), (40.0, 2.0)] {
        assert_near(fixture.x(&animator, age), x);
    }

    let mut ramp = GeoAnimator::new(0.0);
    ramp.play(LOOPED, 0.0);
    ramp.play(LOOPED, 10.0);
    // 0.5 s into the ramp, not restarted at 10.
    assert_near(fixture.x(&ramp, 10.0), 2.0);
    ramp.play(IDLE, 10.0);
    assert_near(fixture.x(&ramp, 10.0), 1.0);
}

/// A trigger fades in over the base, then plays alone; `finished` turns true at its length; the
/// base comes back, fading in from the trigger's last frame. A second trigger restarts it, and
/// one out of range changes nothing.
#[test]
fn trigger_plays_over_the_base_then_the_base_returns() {
    let fixture = Fixture::new();
    let mut animator = GeoAnimator::new(5.0);
    animator.play(IDLE, 0.0);
    assert!(fixture.finished(&animator, 10.0));
    animator.trigger(ATTACK, 20.0);
    // Halfway through the fade: half of idle, half of the attack 0.125 s in.
    assert_near(fixture.x(&animator, 22.5), 0.5 * 1.0 + 0.5 * 11.25);
    assert_near(fixture.x(&animator, 30.0), 15.0);
    assert!(!fixture.finished(&animator, 39.0));
    assert!(fixture.finished(&animator, 40.0));
    // Half of the attack's last frame, half of idle.
    assert_near(fixture.x(&animator, 42.5), 0.5 * 20.0 + 0.5 * 1.0);
    assert_near(fixture.x(&animator, 50.0), 1.0);

    animator.trigger(ATTACK, 60.0);
    animator.trigger(ATTACK, 70.0);
    // Restarted at 70: 0.25 s in, where the first would be 0.75 s in.
    assert_near(fixture.x(&animator, 75.0), 12.5);
    assert!(!fixture.finished(&animator, 85.0));
    assert!(fixture.finished(&animator, 90.0));

    let mut ignoring = GeoAnimator::new(5.0);
    ignoring.play(IDLE, 0.0);
    ignoring.trigger(99, 0.0);
    assert_near(fixture.x(&ignoring, 2.0), 1.0);
    assert!(fixture.finished(&ignoring, 0.0));
}

/// A base changed while a trigger plays shows when the trigger ends, fading in from its last
/// frame; a base changed after it fades in from the base before.
#[test]
fn a_base_changed_during_a_trigger_shows_when_it_ends() {
    let fixture = Fixture::new();
    let mut animator = GeoAnimator::new(5.0);
    animator.play(IDLE, 0.0);
    animator.trigger(ATTACK, 20.0);
    animator.play(WALK, 30.0);
    assert_near(fixture.x(&animator, 35.0), 17.5);
    assert_near(fixture.x(&animator, 42.5), 0.5 * 20.0 + 0.5 * 2.0);
    animator.play(IDLE, 60.0);
    assert_near(fixture.x(&animator, 62.5), 0.5 * 2.0 + 0.5 * 1.0);
}

/// `Loop` wraps, `HoldOnLastFrame` holds the last frame and `PlayOnce` poses nothing past its
/// length: 0.5 s and 1.5 s into a ramp from 0 to 4 over 1 s.
#[test]
fn the_three_loop_modes() {
    let fixture = Fixture::new();
    for (index, at_half, past_the_end) in [(LOOPED, 2.0, 2.0), (HELD, 2.0, 4.0), (ONCE, 2.0, 0.0)] {
        let mut animator = GeoAnimator::new(0.0);
        animator.play(index, 0.0);
        assert_near(fixture.x(&animator, 10.0), at_half);
        assert_near(fixture.x(&animator, 30.0), past_the_end);
    }
}

/// `GeoAnimators` makes an entity's animator on first use, keeps it between uses, and drops it
/// after 200 `end_frame` calls without use.
#[test]
fn animators_are_made_on_first_use_and_purged_after_200_frames() {
    let animators = GeoAnimators::new(0.0);
    let count = |animators: &GeoAnimators| animators.entities.lock().unwrap().by_id.len();
    assert_eq!(count(&animators), 0);
    animators.with(7, |animator| animator.play(IDLE, 0.0));
    animators.trigger(8, ATTACK, 0.0);
    assert_eq!(count(&animators), 2);
    let idle = Some(Slot {
        index: IDLE,
        start: 0.0,
    });
    assert_eq!(animators.with(7, |animator| animator.base), idle);
    for _ in 0..199 {
        animators.end_frame();
    }
    assert_eq!(count(&animators), 2);
    animators.with(7, |_| ());
    animators.end_frame();
    // 8 went unused for 200 calls; 7 was used one call ago.
    assert_eq!(count(&animators), 1);
    for _ in 0..198 {
        animators.end_frame();
    }
    assert_eq!(count(&animators), 1);
    animators.end_frame();
    assert_eq!(count(&animators), 0);
    assert_eq!(animators.with(7, |animator| animator.base), None);
}

/// Two threads posing, triggering and ending frames on one `GeoAnimators` finish: no deadlock.
#[test]
fn concurrent_use_does_not_deadlock() {
    fn shared<T: Send + Sync>(_: &T) {}
    let fixture = Fixture::new();
    let animators = GeoAnimators::new(4.0);
    shared(&animators);
    std::thread::scope(|scope| {
        for thread in 0..2_u32 {
            let (animators, fixture) = (&animators, &fixture);
            scope.spawn(move || {
                for step in 0..500_u32 {
                    let age = step as f32;
                    let mut root = fixture.model.root.clone();
                    animators.with(step % 4, |animator| {
                        animator.play((step / 7 % 2) as usize, age);
                        animator.pose(&fixture.animations, age, &mut root);
                    });
                    if step % 50 == thread {
                        animators.trigger(step % 4, ATTACK, age);
                    }
                    animators.end_frame();
                }
            });
        }
    });
    assert_eq!(animators.entities.lock().unwrap().by_id.len(), 4);
}

/// With no animations, or ages and fades that aren't numbers, posing changes nothing and never
/// panics; `finished` is true when nothing can play.
#[test]
fn no_panic_with_an_empty_animation_list() {
    let fixture = Fixture::new();
    let mut animator = GeoAnimator::new(5.0);
    animator.play(IDLE, 0.0);
    animator.trigger(ATTACK, 2.0);
    animator.play(WALK, 3.0);
    let mut root = fixture.model.root.clone();
    for age in [0.0, 2.5, 4.0, 100.0, -5.0, f32::NAN, f32::INFINITY] {
        animator.pose(&[], age, &mut root);
        assert!(animator.finished(&[], age));
    }
    assert_eq!(root.get_child("b").unwrap().x, 0.0);
    let odd = GeoAnimator::new(f32::NAN);
    for age in [f32::NAN, f32::NEG_INFINITY, 1e30] {
        fixture.x(&animator, age);
        fixture.x(&odd, age);
    }
}
