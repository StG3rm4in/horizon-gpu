//! Per-entity playback of [`GeoAnimation`]s: which animation shows, the fade from one to the
//! next, and one-shot animations played over the base, as GeckoLib's `AnimationController` does
//! for a mob (Occultism's Foliot: one controller, idle or walk, and the attack when it swings).
//!
//! A [`GeoAnimator`] is one entity's. [`GeoAnimator::play`] sets its base animation (idle, walk),
//! [`GeoAnimator::trigger`] plays a one-shot over the base, and [`GeoAnimator::pose`] resets a
//! model's parts and poses them for a frame. [`GeoAnimators`] keeps one per entity for a renderer,
//! which the entities of a type share: it makes an entity's animator on first use and drops it
//! once the entity has gone unused for 200 [`GeoAnimators::end_frame`] calls.
//!
//! # Rules
//!
//! - Ages are in ticks, as `EntityRenderState::age` gives them: an animation that started at
//!   age `start` is `(age - start) / 20` seconds in.
//! - [`GeoLoop::Loop`] wraps by the length, [`GeoLoop::HoldOnLastFrame`] holds the length's
//!   frame, and [`GeoLoop::PlayOnce`] poses nothing once past its length.
//! - When the animation shown changes, the one before fades out as the new one fades in over
//!   `fade_ticks`: the one before is applied scaled by `1 - w` and the new one by `w`, `w` going
//!   from 0 to 1. A `fade_ticks` of 0 switches at once, as GeckoLib's controller with a transition
//!   of 0 does. The first base animation shows at once.
//! - A triggered animation plays once through its length, whatever its loop mode, in place of the
//!   base; then the base comes back, fading in from the triggered animation's last frame. A base
//!   changed meanwhile shows when the trigger ends. A trigger restarts one already playing. A
//!   trigger whose index is past the end of the animations poses nothing and changes nothing.
//!
//! # Usage
//!
//! ```rust,ignore
//! // In the renderer: the model, its animations baked on it, and one animator per entity.
//! struct Foliot {
//!     model: GeoModel,
//!     animations: Vec<(GeoAnimation, KeyframeAnimation)>,
//!     animators: GeoAnimators,
//! }
//!
//! // In `submit`: pose a copy of the model under the lock, then draw it after.
//! let mut root = self.model.root.clone();
//! self.animators.with(entity.id, |animator| {
//!     let walking = entity.living.is_some_and(|living| living.walk_animation_speed > 0.01);
//!     animator.play(if walking { WALK } else { IDLE }, entity.age);
//!     animator.pose(&self.animations, entity.age, &mut root);
//! });
//! draw.model_part(&root, "mymod:entity/foliot", 0xFFFFFF);
//!
//! // Once a frame (`render_frame_post`) or once a tick (`client_tick_post`).
//! animators.end_frame();
//! ```

use crate::{GeoAnimation, GeoLoop, KeyframeAnimation, ModelPart};
use std::collections::HashMap;
use std::sync::{Mutex, PoisonError};

#[cfg(test)]
#[path = "geo_animator_tests.rs"]
mod tests;

/// Ticks in a second of animation.
const TICKS_PER_SECOND: f32 = 20.0;
/// How many `end_frame` calls an entity's animator outlives its last use by.
const KEPT_FRAMES: u64 = 200;

/// One entity's animations: the base one, a triggered one over it, and the fade between what
/// showed and what shows (see the module's "Rules"). Make it with [`GeoAnimator::new`], or let
/// [`GeoAnimators`] keep one per entity.
#[derive(Clone, Debug, PartialEq)]
// exhaustive: its fields are private; it changes through `play` and `trigger`
// no wire: kept by the mod that draws the entity, one per entity, and never sent.
pub struct GeoAnimator {
    fade_ticks: f32,
    /// The base animation and the age it started at.
    base: Option<Slot>,
    /// The base before the last change of base, and the age of that change.
    old_base: Option<(Slot, f32)>,
    /// The last trigger.
    trigger: Option<Slot>,
    /// The trigger before it, which it may have cut short.
    earlier_trigger: Option<Slot>,
}

/// An animation as it plays: its index among the animations and the age it started at.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Slot {
    index: usize,
    start: f32,
}

/// An animation applied at a frame. A triggered one plays its length once, then holds its last
/// frame while it fades out.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Layer {
    slot: Slot,
    triggered: bool,
}

/// What a frame poses: the animation shown at `weight`, the one fading out at `1 - weight`.
#[derive(Debug, PartialEq)]
struct Blend {
    current: Option<Layer>,
    previous: Option<Layer>,
    weight: f32,
}

impl GeoAnimator {
    /// An animator with nothing playing, whose switches fade over `fade_ticks` ticks; 0, or a
    /// value that isn't a positive number, switches at once.
    pub fn new(fade_ticks: f32) -> Self {
        Self {
            // `max` turns NaN into 0.
            fade_ticks: fade_ticks.max(0.0),
            base: None,
            old_base: None,
            trigger: None,
            earlier_trigger: None,
        }
    }

    /// The base animation (idle, walk), `index` among the animations `pose` is given, started at
    /// `age`. It switches only when `index` differs, fading over `fade_ticks`; the same index
    /// keeps playing from where it is, so call it every frame with the animation wanted.
    pub fn play(&mut self, index: usize, age: f32) {
        if self.base.is_some_and(|base| base.index == index) {
            return;
        }
        self.old_base = self.base.map(|old| (old, age));
        self.base = Some(Slot { index, start: age });
    }

    /// Plays `index` from its start at `age` in place of the base until its length has passed,
    /// then fades back to the base. It restarts the animation if it is already playing; an
    /// `index` past the end of the animations is ignored when posing.
    pub fn trigger(&mut self, index: usize, age: f32) {
        self.earlier_trigger = self.trigger;
        self.trigger = Some(Slot { index, start: age });
    }

    /// Resets `root`'s poses, then applies the animation fading out scaled by `1 - w` and the one
    /// shown by `w`, at `age`. `animations` are the ones `play` and `trigger` index, each with its
    /// [`GeoAnimation::bake`] on the model `root` is the root of.
    pub fn pose(
        &self,
        animations: &[(GeoAnimation, KeyframeAnimation)],
        age: f32,
        root: &mut ModelPart,
    ) {
        root.reset_all_poses();
        let blend = self.blend(animations, age);
        if let Some(previous) = blend.previous
            && blend.weight < 1.0
        {
            apply(animations, previous, age, 1.0 - blend.weight, root);
        }
        if let Some(current) = blend.current
            && blend.weight > 0.0
        {
            apply(animations, current, age, blend.weight, root);
        }
    }

    /// Whether no triggered animation plays at `age`: none was triggered, its index is past the
    /// end of `animations`, or its length has passed.
    pub fn finished(&self, animations: &[(GeoAnimation, KeyframeAnimation)], age: f32) -> bool {
        self.last_trigger(animations)
            .is_none_or(|(trigger, _)| age >= end_of(animations, trigger))
    }

    /// The last trigger in range, with the one before it if in range.
    fn last_trigger(
        &self,
        animations: &[(GeoAnimation, KeyframeAnimation)],
    ) -> Option<(Slot, Option<Slot>)> {
        let in_range = |slot: Option<Slot>| slot.filter(|slot| slot.index < animations.len());
        match in_range(self.trigger) {
            Some(trigger) => Some((trigger, in_range(self.earlier_trigger))),
            None => in_range(self.earlier_trigger).map(|earlier| (earlier, None)),
        }
    }

    /// What shows at `age` and what fades out, as the module's "Rules" give it.
    fn blend(&self, animations: &[(GeoAnimation, KeyframeAnimation)], age: f32) -> Blend {
        let fade = |since: f32| {
            if self.fade_ticks > 0.0 {
                ((age - since) / self.fade_ticks).clamp(0.0, 1.0)
            } else {
                1.0
            }
        };
        let base_at = |at: f32| match self.old_base {
            Some((old, changed)) if at < changed => Some(old),
            _ => self.base,
        };
        let base = |slot: Slot| Layer {
            slot,
            triggered: false,
        };
        let triggered = |slot: Slot| Layer {
            slot,
            triggered: true,
        };
        let trigger = self.last_trigger(animations);
        if let Some((trigger, earlier)) = trigger {
            let end = end_of(animations, trigger);
            if age < end {
                // It plays, fading in from what showed when it came.
                let cut_short =
                    earlier.filter(|earlier| trigger.start < end_of(animations, *earlier));
                let previous = match cut_short {
                    Some(earlier) => Some(triggered(earlier)),
                    None => base_at(trigger.start).map(base),
                };
                return Blend {
                    current: Some(triggered(trigger)),
                    previous,
                    weight: fade(trigger.start),
                };
            }
        }
        // The base shows, fading in since the later of the trigger's end and the base's change.
        let current = base_at(age).map(base);
        let ended = trigger.map(|(trigger, _)| (trigger, end_of(animations, trigger)));
        let changed = self.old_base.filter(|&(_, at)| at <= age);
        let (previous, since) = match (ended, changed) {
            (Some((_, end)), Some((old, at))) if at > end => (Some(base(old)), at),
            (Some((trigger, end)), _) => (Some(triggered(trigger)), end),
            (None, Some((old, at))) => (Some(base(old)), at),
            (None, None) => (None, age),
        };
        Blend {
            current,
            previous,
            weight: if previous.is_some() { fade(since) } else { 1.0 },
        }
    }
}

/// The age a triggered animation's length has passed at.
fn end_of(animations: &[(GeoAnimation, KeyframeAnimation)], slot: Slot) -> f32 {
    let length = animations
        .get(slot.index)
        .map_or(0.0, |(animation, _)| animation.holder.length);
    slot.start + length * TICKS_PER_SECOND
}

/// Applies `layer`'s animation at `age`, scaled by `weight`, as its loop mode times it; nothing
/// for an index out of range or a `PlayOnce` past its length.
fn apply(
    animations: &[(GeoAnimation, KeyframeAnimation)],
    layer: Layer,
    age: f32,
    weight: f32,
    root: &mut ModelPart,
) {
    let Some((animation, baked)) = animations.get(layer.slot.index) else {
        return;
    };
    let length = animation.holder.length;
    // `max` turns NaN into 0, and an age before the start into the first frame.
    let seconds = ((age - layer.slot.start) / TICKS_PER_SECOND).max(0.0);
    let seconds = match animation.loop_mode {
        _ if layer.triggered => seconds.min(length),
        GeoLoop::Loop if length > 0.0 => seconds % length,
        GeoLoop::Loop => 0.0,
        GeoLoop::HoldOnLastFrame => seconds.min(length),
        GeoLoop::PlayOnce if seconds > length => return,
        GeoLoop::PlayOnce => seconds,
    };
    baked.apply_at(root, (seconds * 1000.0) as i64, weight, None);
}

/// One [`GeoAnimator`] per entity, for a renderer that the entities of a type share. It makes an
/// entity's animator on first use and drops it once unused for 200 [`GeoAnimators::end_frame`]
/// calls. `Send` and `Sync`: a lock guards the animators.
#[derive(Debug)]
// exhaustive: its fields are private; the animators are reached through `with`
// no wire: kept by the mod's renderer; it holds a lock and is never sent.
pub struct GeoAnimators {
    fade_ticks: f32,
    entities: Mutex<Entities>,
}

/// The animators by entity, and the frame count.
#[derive(Debug, Default)]
struct Entities {
    /// Each entity's animator, by network id, with the frame it was last used in.
    by_id: HashMap<u32, (GeoAnimator, u64)>,
    /// How many times `end_frame` has been called.
    frame: u64,
}

impl GeoAnimators {
    /// No animators yet; each one made fades over `fade_ticks` ticks ([`GeoAnimator::new`]).
    pub fn new(fade_ticks: f32) -> Self {
        Self {
            fade_ticks,
            entities: Mutex::new(Entities::default()),
        }
    }

    /// Runs `f` on `entity`'s animator (its network id, `EntityRenderState::id`), made on first
    /// use, and marks it used. `f` runs under the lock: pose in it and draw after it returns, and
    /// do not call this `GeoAnimators` again from inside `f`, which would wait on itself.
    pub fn with<R>(&self, entity: u32, f: impl FnOnce(&mut GeoAnimator) -> R) -> R {
        let mut entities = self.entities.lock().unwrap_or_else(PoisonError::into_inner);
        let frame = entities.frame;
        let fade_ticks = self.fade_ticks;
        let (animator, used) = entities
            .by_id
            .entry(entity)
            .or_insert_with(|| (GeoAnimator::new(fade_ticks), frame));
        *used = frame;
        f(animator)
    }

    /// [`GeoAnimator::trigger`] on `entity`'s animator, as from `entity_animation_triggered`.
    pub fn trigger(&self, entity: u32, index: usize, age: f32) {
        self.with(entity, |animator| animator.trigger(index, age));
    }

    /// Call once a frame (or once a tick): drops the animators of entities not used in `with` or
    /// `trigger` for 200 calls, which have left the view or the world.
    pub fn end_frame(&self) {
        let mut entities = self.entities.lock().unwrap_or_else(PoisonError::into_inner);
        let frame = entities.frame.wrapping_add(1);
        entities.frame = frame;
        entities
            .by_id
            .retain(|_, (_, used)| frame.wrapping_sub(*used) < KEPT_FRAMES);
    }
}
