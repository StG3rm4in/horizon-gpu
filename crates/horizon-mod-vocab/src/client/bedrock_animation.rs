//! Bedrock and GeckoLib entity animations (`*.animation.json`) read into [`AnimationHolder`]s, one
//! [`GeoAnimation`] per animation of the file. Each plays on a [`GeoModel`]'s parts with the
//! engine's own keyframe sampler: bake it against the model with [`GeoAnimation::bake`], then play
//! the result with `KeyframeAnimation::apply`, as vanilla plays its own mobs' animations. GeckoLib
//! reads the same files for its own controllers (`BakedAnimationsAdapter`).
//!
//! # Conversion
//!
//! A file's values are in its own frame: texels with +y up, degrees, scale factors. The holder's
//! are in vanilla's model frame, as [`AnimationTarget`] takes them:
//!
//! | File | Holder |
//! |---|---|
//! | `animations.<name>`, in file order | a [`GeoAnimation`] named `<name>`, its holder's `id` the one given to [`parse_geo_animations`] |
//! | `"loop": true`, or `"loop": "loop"` as GeckoLib reads it | [`GeoLoop::Loop`], and `looping` |
//! | `"loop": "hold_on_last_frame"` | [`GeoLoop::HoldOnLastFrame`] |
//! | any other `loop`, or none | [`GeoLoop::PlayOnce`] |
//! | `animation_length` in seconds | `length`; without it, the last keyframe's time |
//! | `bones.<bone>`, in file order | an entry of `bones`, its channels in the order rotation, position, scale |
//! | `position` `[x, y, z]` in texels | `Position` `[x, -y, z]`, as vanilla's `posVec` |
//! | `rotation` `[x, y, z]` in degrees | `Rotation` in radians, signs unchanged: a [`GeoModel`] bone's mapping |
//! | `scale` `[x, y, z]`, or one number for all three | `Scale` `[x - 1, y - 1, z - 1]`, an offset from 1 as vanilla's `scaleVec` |
//! | `lerp_mode` `linear`, or none | `Linear` |
//! | `lerp_mode` `catmullrom` | `CatmullRom` |
//! | `lerp_mode` `step` | `Linear`, its `pre` the previous keyframe's `post`: the value holds until the keyframe's time |
//!
//! # Channels and keyframes
//!
//! A channel is a constant, one keyframe at time 0, or an object from time strings (`"0.5"`) to
//! keyframes, which are sorted by time. A keyframe, or a constant, is:
//!
//! - an array of three components;
//! - for a scale only, one component standing for all three;
//! - `{"vector": [x, y, z], "easing": ..., "easingArgs": [...]}`, as GeckoLib's Blockbench
//!   plugin writes it, the easing shaping the segment that ends at it (see "Easing");
//! - `{"pre": ..., "post": ..., "lerp_mode": ...}`, `pre` and `post` each an array or
//!   `{"vector": [x, y, z]}`, either one standing for both when the other is missing.
//!
//! A component is a number, a string that parses as one (`"-2.5"`), or a Molang expression (see
//! "Molang"). Every number, times included, is finite as an `f32`. `format_version`,
//! `anim_time_update`, `blend_weight`, `override_previous_animation`, `timeline`,
//! `sound_effects` and `particle_effects` are ignored. A key written twice in `animations` or
//! `bones` keeps its first place and its last value, as GeckoLib's JSON reader keeps it.
//!
//! # Easing
//!
//! A keyframe's `easing` shapes the segment that ends at it, from the previous keyframe's `post`
//! to its own `pre`; the first keyframe's is unused. The files are GeckoLib's, written by its
//! Blockbench plugin, so the easings are GeckoLib's (`EasingType`): the same names, compared in
//! lower case, and the same formulas, `t` running from 0 to 1 along the segment and `n` being
//! `easingArgs[0]`. The names accepted are those GeckoLib registers:
//!
//! - `linear` and `none`: a straight line;
//! - `catmullrom`: a Catmull-Rom segment, as `lerp_mode` `catmullrom` gives (its `easingArgs`
//!   unused);
//! - `step`: `n` steps, 2 without an argument, a number below 2 refused as GeckoLib refuses it.
//!   The value moves by `min(⌊t n⌋, n - 1) / n` of the segment, so it holds a step for each `1/n`
//!   of the segment and reaches the keyframe's own value only at the keyframe;
//! - `easeinsine`, `easeoutsine`, `easeinoutsine`, and the same three of `quad`, `cubic`,
//!   `quart`, `quint`, `expo`, `circ`, `back`, `elastic` and `bounce`.
//!
//! | Shape | `easeIn(t)` |
//! |---|---|
//! | `sine` | `1 - cos(t π/2)` |
//! | `quad`, `cubic`, `quart`, `quint` | `t²`, `t³`, `t⁴`, `t⁵` |
//! | `expo` | `2^(10 (t - 1))` |
//! | `circ` | `1 - √(1 - t²)` |
//! | `back` | `t² ((s + 1) t - s)`, the overshoot `s` being `1.70158 n`, or 1.70158 without `n` |
//! | `elastic` | `1 - cos(t π/2)³ cos(t n π)`, `n` 1 without an argument |
//! | `bounce` | the least of `121/16 t²`, `121/4 n (t - 6/11)² + 1 - n`, `121 n² (t - 9/11)² + 1 - n²` and `484 n³ (t - 10.5/11)² + 1 - n³`, `n` 0.5 without an argument, its fractions taken as GeckoLib's `float` constants |
//!
//! `easeOut(t)` is `1 - easeIn(1 - t)`, and `easeInOut(t)` is `easeIn(2t) / 2` before halfway and
//! `1 - easeIn(2 - 2t) / 2` after. [`Interpolation`] has no easing, so an eased segment is
//! resampled into linear keyframes at most 1/60 s apart: a 1 s segment gets 59 between its two
//! ends. A `step` easing gets a keyframe at each step instead, arriving at one step and leaving
//! at the next, and only cut further when an end is an expression of time. An easing decides its
//! segment whatever the keyframe's `lerp_mode`: `lerp_mode` `step` (hold, then jump) is Bedrock's
//! and differs from the `step` easing.
//!
//! GeckoLib reads an unknown easing name, or an `easing` that isn't a string, as `linear`. Here
//! both are refused, naming the easing, so that a typo in an asset is found when it is read.
//!
//! # Molang
//!
//! A string that isn't a number is a Molang expression of this subset, names in any case:
//! numbers, `+ - * /`, unary minus, parentheses, `query.anim_time` or `q.anim_time` (the
//! animation's time in seconds), `math.sin` and `math.cos` of degrees, `math.abs`,
//! `math.clamp(v, min, max)` and `math.lerp(a, b, t)`. Any other expression is refused as
//! [`GeoAnimationError::Molang`], quoted as written. An expression without `query.anim_time` is
//! read as its value. A segment with an expression of time at either end is resampled as an eased
//! one is, both ends evaluated at each new keyframe's time; a channel of one keyframe with such an
//! expression is resampled over the animation's whole length. Before a channel's first keyframe
//! and after its last, it holds its value there. A value that isn't finite, as a division by zero
//! gives, is refused.
//!
//! When a channel has a resampled segment, its Catmull-Rom segments are resampled too, from the
//! keyframes as written, so that each spline keeps its neighbours. A channel has at most 32,768
//! keyframes once resampled.
//!
//! # The bone named `root`
//!
//! [`AnimationHolder::bake`] gives the name `root` to the part it bakes against, as vanilla's
//! `ModelPart.createPartLookup` does. GeckoLib models often have a bone of their own named `root`,
//! while [`GeoModel::root`] is a part above the file's bones at the model's origin. Bake with
//! [`GeoAnimation::bake`], which looks every name up among the file's bones, so that `root` is the
//! file's bone and turns about its own pivot, as `GeoModel::move_to_bone` finds it.
//!
//! # Usage
//!
//! ```rust,ignore
//! use mod_api::{GeoAnimation, Identifier, KeyframeAnimation, PackType, parse_geo_animations};
//!
//! // Once, in `client_setup`, after reading the model: read its animations and bake each.
//! let id = Identifier::parse("mymod:geckolib/animations/entity/foliot.animation.json").unwrap();
//! let bytes = host.resource(PackType::ClientResources, &id).unwrap_or_default();
//! let mut animations: Vec<(GeoAnimation, KeyframeAnimation)> = Vec::new();
//! for animation in parse_geo_animations(&bytes, &id)? {
//!     let baked = animation.bake(&foliot)?;
//!     animations.push((animation, baked));
//! }
//!
//! // Each frame, in the mob's submit hook: reset the poses, add the animation's, then draw.
//! foliot.root.reset_all_poses();
//! animations[walk].1.apply(&mut foliot.root, &walk_state, age_in_ticks);
//! draw.model_part(&foliot.root, "mymod:entity/foliot", 0xFFFFFF);
//! ```

use super::bedrock_model::bedrock_rotation;
use crate::{
    AnimationChannel, AnimationError, AnimationHolder, AnimationTarget, GeoModel, Identifier,
    Interpolation, Keyframe, KeyframeAnimation, ModelPart,
};
use serde::Deserialize;
use serde::de::{Deserializer, MapAccess, Visitor};
use serde_json::{Map, Value};
use std::collections::HashMap;
use std::marker::PhantomData;

#[path = "bedrock_molang.rs"]
mod molang;

#[cfg(test)]
#[path = "bedrock_animation_tests.rs"]
mod tests;

/// The keys that make an object one keyframe rather than a map from times to keyframes.
const KEYFRAME_KEYS: [&str; 3] = ["vector", "pre", "post"];
/// Keyframes a second in a resampled segment.
const SAMPLES_PER_SECOND: f64 = 60.0;
/// The most keyframes one channel has once resampled: about 9 minutes at 60 a second.
const MAX_KEYFRAMES: usize = 1 << 15;

/// What an animation does once it reaches its length (GeckoLib's `Animation.LoopType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// exhaustive: GeckoLib's three loop types
// no wire: a mod reads and keeps it with its animation.
pub enum GeoLoop {
    /// It plays once, then leaves the parts alone (`play_once`).
    PlayOnce,
    /// It starts over (`loop`): its holder's `looping` is true.
    Loop,
    /// It plays once, then holds its last frame (`hold_on_last_frame`).
    HoldOnLastFrame,
}

/// One animation of a `*.animation.json`, read by [`parse_geo_animations`]. Bake it against the
/// model it animates with [`GeoAnimation::bake`], once, and keep the result.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
// no wire: a mod reads and keeps it; it is played in that mod.
pub struct GeoAnimation {
    /// Its key under `animations` (`animation.foliot.walk`).
    pub name: String,
    /// Its bones' channels in vanilla's model frame, by bone name in file order. It names no
    /// registered types.
    pub holder: AnimationHolder,
    /// What it does once it reaches its length; [`AnimationHolder::looping`] is true for
    /// [`GeoLoop::Loop`] only.
    pub loop_mode: GeoLoop,
}

impl GeoAnimation {
    /// [`AnimationHolder::bake`] against `model`, each bone looked up among the model's bones as
    /// `GeoModel::move_to_bone` looks: a bone named `root` is the file's bone of that name, not
    /// [`GeoModel::root`] (see the module's "The bone named `root`"). Bake once and keep the
    /// result: a bone the model lacks is logged and left out. A holder that names registered
    /// types is refused as [`AnimationHolder::bake`] refuses it.
    pub fn bake(&self, model: &GeoModel) -> Result<KeyframeAnimation, AnimationError> {
        let holder = &self.holder;
        let registered = |channel: &AnimationChannel| {
            matches!(channel.target, AnimationTarget::Registered(_))
                || channel
                    .keyframes
                    .iter()
                    .any(|k| matches!(k.interpolation, Interpolation::Registered(_)))
        };
        let mut channels = holder.bones.iter().flat_map(|(_, channels)| channels);
        if !holder.types.is_empty() || channels.any(registered) {
            // `bake` refuses it, naming the types or the index it lacks.
            return holder.bake(&model.root);
        }
        let mut entries = Vec::new();
        for (bone, channels) in &holder.bones {
            let Some(path) = bone_path(&model.root, bone) else {
                log::warn!(
                    "geo animation {:?}: the model {:?} has no bone {bone:?}; skipped",
                    self.name,
                    model.identifier
                );
                continue;
            };
            entries.extend(
                channels
                    .iter()
                    .map(|channel| (path.clone(), channel.clone())),
            );
        }
        Ok(KeyframeAnimation {
            length: holder.length,
            looping: holder.looping,
            entries,
        })
    }
}

/// The path, by child index, to the part named `name` under `part`, looked for as
/// `ModelPart::descendant_path` looks (each part's children before their own children) but never
/// `part` itself, so that `root` is a bone of that name.
fn bone_path(part: &ModelPart, name: &str) -> Option<Vec<u32>> {
    if let Some(index) = part.children().position(|(child, _)| child == name) {
        return Some(vec![index as u32]);
    }
    part.children().enumerate().find_map(|(index, (_, child))| {
        let mut path = bone_path(child, name)?;
        path.insert(0, index as u32);
        Some(path)
    })
}

/// Why [`parse_geo_animations`] can't read an animation file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: `parse_geo_animations` returns it to the mod that reads the file.
pub enum GeoAnimationError {
    /// Not JSON, or not the shape of an animation file: no `animations` object, or an animation,
    /// its `bones` or a bone that isn't an object.
    Json(String),
    /// An animation can't be read: a time that isn't a number, a vector of other than three
    /// values, a number or an evaluated expression that isn't finite as an `f32`, an unknown
    /// `lerp_mode` or easing, a channel too long to resample, and the like.
    Animation {
        /// The animation's name.
        name: String,
        /// What is wrong, naming the bone, the channel and the time.
        reason: String,
    },
    /// A value is a Molang expression outside the subset the module's "Molang" lists.
    Molang {
        /// The animation's name.
        name: String,
        /// The expression, as written.
        expression: String,
    },
}

impl std::fmt::Display for GeoAnimationError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "not an animation file: {error}"),
            Self::Animation { name, reason } => write!(f, "animation {name:?}: {reason}"),
            Self::Molang { name, expression } => write!(
                f,
                "animation {name:?}: the Molang expression {expression:?} is not supported"
            ),
        }
    }
}

impl std::error::Error for GeoAnimationError {}

/// Reads every animation of a `*.animation.json` file's bytes, in file order, as the module's
/// documentation describes; `id` becomes each holder's `id`, which bake errors name. Pure and the
/// same in a native and a wasm mod: read the file once and keep the result, not each frame.
pub fn parse_geo_animations(
    bytes: &[u8],
    id: &Identifier,
) -> Result<Vec<GeoAnimation>, GeoAnimationError> {
    let file: FileJson = serde_json::from_slice(bytes)
        .map_err(|error| GeoAnimationError::Json(error.to_string()))?;
    file.animations
        .0
        .into_iter()
        .map(|(name, json)| match animation(id, &json) {
            Ok((holder, loop_mode)) => Ok(GeoAnimation {
                name,
                holder,
                loop_mode,
            }),
            Err(Problem::Reason(reason)) => Err(GeoAnimationError::Animation { name, reason }),
            Err(Problem::Molang(expression)) => Err(GeoAnimationError::Molang { name, expression }),
        })
        .collect()
}

/// What is wrong with a value, before the animation's name is put on it.
enum Problem {
    /// [`GeoAnimationError::Animation`]'s reason.
    Reason(String),
    /// [`GeoAnimationError::Molang`]'s expression.
    Molang(String),
}

impl Problem {
    /// The same problem, its reason saying where it is.
    fn within(self, place: &str) -> Self {
        match self {
            Self::Reason(reason) => Self::Reason(format!("{place}: {reason}")),
            molang => molang,
        }
    }
}

fn reason(reason: impl Into<String>) -> Problem {
    Problem::Reason(reason.into())
}

/// A bone's channel, as the file names it.
#[derive(Clone, Copy)]
enum Channel {
    Rotation,
    Position,
    Scale,
}

impl Channel {
    fn name(self) -> &'static str {
        match self {
            Self::Rotation => "rotation",
            Self::Position => "position",
            Self::Scale => "scale",
        }
    }

    fn target(self) -> AnimationTarget {
        match self {
            Self::Rotation => AnimationTarget::Rotation,
            Self::Position => AnimationTarget::Position,
            Self::Scale => AnimationTarget::Scale,
        }
    }

    /// A file value in vanilla's model frame, as the module's conversion table gives it.
    fn convert(self, [x, y, z]: [f32; 3]) -> [f32; 3] {
        match self {
            Self::Rotation => bedrock_rotation([x, y, z]),
            Self::Position => [x, -y, z],
            Self::Scale => [x - 1.0, y - 1.0, z - 1.0],
        }
    }
}

/// Where a channel's problem is.
fn place(bone: &str, kind: Channel) -> String {
    format!("bone {bone:?} {}", kind.name())
}

/// One animation's holder, its `id` the file's, and its loop mode.
fn animation(id: &Identifier, json: &AnimationJson) -> Result<(AnimationHolder, GeoLoop), Problem> {
    let loop_mode = match &json.looping {
        Some(Value::Bool(true)) => GeoLoop::Loop,
        Some(Value::String(mode)) if mode == "loop" => GeoLoop::Loop,
        Some(Value::String(mode)) if mode == "hold_on_last_frame" => GeoLoop::HoldOnLastFrame,
        _ => GeoLoop::PlayOnce,
    };
    let mut read = Vec::with_capacity(json.bones.0.len());
    for (bone, channels) in &json.bones.0 {
        let mut raw = Vec::new();
        for (kind, value) in [
            (Channel::Rotation, &channels.rotation),
            (Channel::Position, &channels.position),
            (Channel::Scale, &channels.scale),
        ] {
            if let Some(value) = value {
                raw.push(
                    channel(kind, value).map_err(|problem| problem.within(&place(bone, kind)))?,
                );
            }
        }
        read.push((bone, raw));
    }
    let length = match &json.animation_length {
        Some(value) => match component(value).map_err(|p| p.within("animation_length"))? {
            Component::Number(length) if length < 0.0 => {
                return Err(reason(format!("animation_length {length} is negative")));
            }
            Component::Number(length) => length,
            Component::Expression(_, text) => return Err(Problem::Molang(text)),
        },
        None => read
            .iter()
            .flat_map(|(_, channels)| channels)
            .filter_map(|channel| channel.keyframes.last())
            .map(|keyframe| keyframe.time)
            .fold(0.0, f32::max),
    };
    let mut bones = Vec::with_capacity(read.len());
    for (bone, channels) in read {
        let mut resolved = Vec::with_capacity(channels.len());
        for channel in channels {
            let kind = channel.kind;
            let locate = |problem: Problem| problem.within(&place(bone, kind));
            resolved.push(resolve(channel, length).map_err(locate)?);
        }
        bones.push((bone.clone(), resolved));
    }
    let holder = AnimationHolder {
        id: id.clone(),
        length,
        looping: loop_mode == GeoLoop::Loop,
        bones,
        types: Vec::new(),
    };
    Ok((holder, loop_mode))
}

/// One component of a value as the file gives it.
#[derive(Clone)]
enum Component {
    /// A number, or an expression without `query.anim_time`, read as its value.
    Number(f32),
    /// An expression of the animation's time, and its text as written.
    Expression(molang::Expr, String),
}

impl Component {
    fn is_dynamic(&self) -> bool {
        matches!(self, Self::Expression(..))
    }

    /// Its value `time` seconds into the animation.
    fn at(&self, time: f32) -> Result<f32, Problem> {
        match self {
            Self::Number(number) => Ok(*number),
            Self::Expression(expression, text) => finite(expression.eval(f64::from(time)))
                .ok_or_else(|| {
                    reason(format!(
                        "the expression {text:?} is not a finite number at {time} s"
                    ))
                }),
        }
    }
}

/// A value as the file gives it, in the file's frame.
type Vector = [Component; 3];

/// Whether a value is an expression of the animation's time.
fn dynamic(vector: &Vector) -> bool {
    vector.iter().any(Component::is_dynamic)
}

/// A value `time` seconds into the animation, in the file's frame.
fn evaluate([x, y, z]: &Vector, time: f32) -> Result<[f32; 3], Problem> {
    Ok([x.at(time)?, y.at(time)?, z.at(time)?])
}

/// A keyframe as the file gives it: its values in the file's frame, maybe expressions of the
/// animation's time, and its easing not applied yet.
struct Raw {
    time: f32,
    pre: Vector,
    post: Vector,
    interpolation: Interpolation,
    /// It arrives at the previous keyframe's `post` (`step`).
    step: bool,
    /// The easing curve of the segment that ends at it.
    curve: Option<Curve>,
}

/// A bone's channel as the file gives it, its keyframes in time order.
struct RawChannel {
    kind: Channel,
    keyframes: Vec<Raw>,
}

/// A channel's keyframes in time order: one at time 0 for a constant, else one per time key.
fn channel(kind: Channel, json: &Value) -> Result<RawChannel, Problem> {
    let mut keyframes = match json {
        Value::Object(map) if !KEYFRAME_KEYS.iter().any(|key| map.contains_key(*key)) => map
            .iter()
            .map(|(key, value)| {
                let time = time(key)?;
                let place = format!("at {key:?}");
                keyframe(kind, time, value).map_err(|problem| problem.within(&place))
            })
            .collect::<Result<Vec<_>, _>>()?,
        constant => vec![keyframe(kind, 0.0, constant)?],
    };
    keyframes.sort_by(|a, b| a.time.total_cmp(&b.time));
    Ok(RawChannel { kind, keyframes })
}

/// A channel's [`Keyframe`]s in vanilla's frame, as the module's "Easing" and "Molang" describe:
/// a `lerp_mode` `step` keyframe arrives at the previous keyframe's `post`; an eased segment and
/// one with an expression of time at either end are resampled, and then every Catmull-Rom segment
/// too; a lone keyframe with an expression of time is resampled over `[0, length]`.
fn resolve(channel: RawChannel, length: f32) -> Result<AnimationChannel, Problem> {
    let RawChannel {
        kind,
        keyframes: raw,
    } = channel;
    let mut keyframes: Vec<Keyframe> = Vec::with_capacity(raw.len());
    if let [only] = raw.as_slice()
        && (dynamic(&only.pre) || dynamic(&only.post))
    {
        let steps = steps(length)?;
        for step in 0..=steps {
            let time = if steps == 0 {
                0.0
            } else {
                length * (step as f32 / steps as f32)
            };
            let value = evaluate(&only.post, time)?;
            push(&mut keyframes, kind, linear(time, value, value))?;
        }
        return Ok(AnimationChannel {
            target: kind.target(),
            keyframes,
        });
    }
    let resampled = raw.iter().any(|k| dynamic(&k.pre) || dynamic(&k.post))
        || raw.iter().skip(1).any(|k| k.curve.is_some());
    let mut left_from: Option<[f32; 3]> = None;
    for (index, keyframe) in raw.iter().enumerate() {
        let mut pre = evaluate(&keyframe.pre, keyframe.time)?;
        let post = evaluate(&keyframe.post, keyframe.time)?;
        let mut interpolation = keyframe.interpolation;
        let catmull = keyframe.curve.is_none() && interpolation == Interpolation::CatmullRom;
        let previous = index.checked_sub(1).map(|at| &raw[at]);
        if let (Some(previous), Some(held)) = (previous, left_from) {
            if keyframe.step {
                pre = held;
            } else if keyframe.time > previous.time
                && (keyframe.curve.is_some()
                    || dynamic(&previous.post)
                    || dynamic(&keyframe.pre)
                    || (resampled && catmull))
            {
                let span = keyframe.time - previous.time;
                // A `step` easing's pieces each hold one step; any other segment is one piece.
                let pieces = keyframe.curve.map_or(1, Curve::pieces);
                let moving = pieces == 1 || dynamic(&previous.post) || dynamic(&keyframe.pre);
                for piece in 0..pieces {
                    let start = piece as f64 / pieces as f64;
                    let end = (piece + 1) as f64 / pieces as f64;
                    let cuts = if moving {
                        steps(span * (end - start) as f32)?
                    } else {
                        1
                    };
                    for cut in 1..cuts {
                        let alpha = start + (end - start) * (cut as f64 / cuts as f64);
                        let time = previous.time + span * alpha as f32;
                        let value = if pieces == 1 {
                            segment(&raw, index, time, alpha as f32)?
                        } else {
                            between(&raw, index, time, start)?
                        };
                        push(&mut keyframes, kind, linear(time, value, value))?;
                    }
                    if piece + 1 < pieces {
                        // It arrives at this step and leaves at the next.
                        let time = previous.time + span * end as f32;
                        let arriving = between(&raw, index, time, start)?;
                        let leaving = between(&raw, index, time, end)?;
                        push(&mut keyframes, kind, linear(time, arriving, leaving))?;
                    }
                }
                if catmull {
                    // The spline arrives at the keyframe's `post`, as the sampler draws it.
                    pre = post;
                } else if pieces > 1 {
                    // The last step holds until the keyframe, which then gives its own value.
                    let last = (pieces - 1) as f64 / pieces as f64;
                    pre = between(&raw, index, keyframe.time, last)?;
                }
                interpolation = Interpolation::Linear;
            }
        }
        let keyframe = Keyframe {
            time: keyframe.time,
            pre,
            post,
            interpolation,
        };
        push(&mut keyframes, kind, keyframe)?;
        left_from = Some(post);
    }
    Ok(AnimationChannel {
        target: kind.target(),
        keyframes,
    })
}

/// The value, in the file's frame, `time` seconds into the animation and `alpha` of the way along
/// the segment that ends at `raw[index]` (`index` from 1): its easing curve from the previous
/// keyframe's `post` to its `pre`; else the Catmull-Rom spline through the neighbouring keyframes'
/// `post`s, as the sampler draws it; else a straight line.
fn segment(raw: &[Raw], index: usize, time: f32, alpha: f32) -> Result<[f32; 3], Problem> {
    let keyframe = &raw[index];
    if keyframe.curve.is_none() && keyframe.interpolation == Interpolation::CatmullRom {
        let post = |at: usize| evaluate(&raw[at].post, time);
        let from = post(index - 1)?;
        let before = post(index.saturating_sub(2))?;
        let to = post(index)?;
        let after = post((index + 1).min(raw.len() - 1))?;
        return Ok(std::array::from_fn(|i| {
            catmullrom(alpha, before[i], from[i], to[i], after[i])
        }));
    }
    let eased = keyframe
        .curve
        .map_or(f64::from(alpha), |curve| curve.ease(f64::from(alpha)));
    between(raw, index, time, eased)
}

/// The value, in the file's frame, `time` seconds into the animation and `fraction` of the way
/// from the previous keyframe's `post` to `raw[index]`'s `pre` (`index` from 1).
fn between(raw: &[Raw], index: usize, time: f32, fraction: f64) -> Result<[f32; 3], Problem> {
    let from = evaluate(&raw[index - 1].post, time)?;
    let to = evaluate(&raw[index].pre, time)?;
    let fraction = fraction as f32;
    Ok(std::array::from_fn(|i| {
        from[i] + (to[i] - from[i]) * fraction
    }))
}

/// `Mth.catmullrom`, as the sampler draws a Catmull-Rom segment.
fn catmullrom(t: f32, p0: f32, p1: f32, p2: f32, p3: f32) -> f32 {
    0.5 * (2.0 * p1
        + (p2 - p0) * t
        + (2.0 * p0 - 5.0 * p1 + 4.0 * p2 - p3) * t * t
        + (3.0 * p1 - p0 - 3.0 * p2 + p3) * t * t * t)
}

/// How many steps of at most 1/60 s cover `seconds`, refused past [`MAX_KEYFRAMES`].
fn steps(seconds: f32) -> Result<usize, Problem> {
    let steps = (f64::from(seconds) * SAMPLES_PER_SECOND - 1e-6)
        .ceil()
        .max(0.0);
    if steps > MAX_KEYFRAMES as f64 {
        return Err(reason(format!(
            "{seconds} s is too long to resample at 60 keyframes a second"
        )));
    }
    Ok(steps as usize)
}

/// Pushes `keyframe`, its values in the file's frame, converted to vanilla's; refuses a value that
/// isn't finite and a channel past [`MAX_KEYFRAMES`].
fn push(keyframes: &mut Vec<Keyframe>, kind: Channel, keyframe: Keyframe) -> Result<(), Problem> {
    if keyframes.len() >= MAX_KEYFRAMES {
        return Err(reason(format!(
            "more than {MAX_KEYFRAMES} keyframes once resampled"
        )));
    }
    let (pre, post) = (kind.convert(keyframe.pre), kind.convert(keyframe.post));
    if !pre.iter().chain(&post).all(|value| value.is_finite()) {
        return Err(reason(format!(
            "the value at {} s is not finite",
            keyframe.time
        )));
    }
    keyframes.push(Keyframe {
        pre,
        post,
        ..keyframe
    });
    Ok(())
}

/// A time key in seconds.
fn time(key: &str) -> Result<f32, Problem> {
    let Ok(time) = key.trim().parse::<f64>() else {
        return Err(reason(format!("the time {key:?} is not a number")));
    };
    finite(time).ok_or_else(|| reason(format!("the time {key:?} is not a finite number")))
}

/// One keyframe at `time`, as the file gives it.
fn keyframe(kind: Channel, time: f32, json: &Value) -> Result<Raw, Problem> {
    let Value::Object(map) = json else {
        let value = vector(kind, json)?;
        return Ok(Raw {
            time,
            pre: value.clone(),
            post: value,
            interpolation: Interpolation::Linear,
            step: false,
            curve: None,
        });
    };
    let (pre, post) = match (side(kind, map, "pre")?, side(kind, map, "post")?) {
        (Some(pre), Some(post)) => (pre, post),
        (Some(one), None) | (None, Some(one)) => (one.clone(), one),
        (None, None) => match map.get("vector") {
            Some(value) => {
                let value = vector(kind, value)?;
                (value.clone(), value)
            }
            None => return Err(reason("a keyframe object without vector, pre or post")),
        },
    };
    let (mut interpolation, mut step) = match map.get("lerp_mode") {
        None => (Interpolation::Linear, false),
        Some(Value::String(mode)) => match mode.as_str() {
            "linear" => (Interpolation::Linear, false),
            "catmullrom" => (Interpolation::CatmullRom, false),
            "step" => (Interpolation::Linear, true),
            other => return Err(reason(format!("unknown lerp_mode {other:?}"))),
        },
        Some(other) => {
            return Err(reason(format!(
                "lerp_mode is {}, not a string",
                kind_of(other)
            )));
        }
    };
    let curve = match map.get("easing") {
        None => None,
        Some(easing) => {
            // An easing decides its segment, whatever the `lerp_mode`.
            step = false;
            match easing_of(easing, map.get("easingArgs"))? {
                Easing::Linear => {
                    interpolation = Interpolation::Linear;
                    None
                }
                Easing::CatmullRom => {
                    interpolation = Interpolation::CatmullRom;
                    None
                }
                Easing::Curve(curve) => {
                    interpolation = Interpolation::Linear;
                    Some(curve)
                }
            }
        }
    };
    Ok(Raw {
        time,
        pre,
        post,
        interpolation,
        step,
        curve,
    })
}

/// A keyframe's `easing`, as the module's "Easing" names them.
enum Easing {
    /// `linear` or `none`.
    Linear,
    /// `catmullrom`.
    CatmullRom,
    /// `step` or one of the `easeIn`, `easeOut` and `easeInOut` curves.
    Curve(Curve),
}

/// `easeIn`, `easeOut` or `easeInOut` of a shape, with the shape's argument (`easingArgs[0]`).
/// The `step` easing is `easeIn` of `Shape::Step`.
#[derive(Clone, Copy)]
struct Curve {
    shape: Shape,
    mode: Mode,
    argument: Option<f64>,
}

#[derive(Clone, Copy)]
enum Mode {
    In,
    Out,
    InOut,
}

#[derive(Clone, Copy)]
enum Shape {
    Sine,
    Quad,
    Cubic,
    Quart,
    Quint,
    Expo,
    Circ,
    Back,
    Elastic,
    Bounce,
    /// GeckoLib's `step` easing: its argument, at least 2, is how many steps.
    Step,
}

impl Shape {
    fn named(name: &str) -> Option<Self> {
        Some(match name {
            "sine" => Self::Sine,
            "quad" => Self::Quad,
            "cubic" => Self::Cubic,
            "quart" => Self::Quart,
            "quint" => Self::Quint,
            "expo" => Self::Expo,
            "circ" => Self::Circ,
            "back" => Self::Back,
            "elastic" => Self::Elastic,
            "bounce" => Self::Bounce,
            _ => return None,
        })
    }

    /// Its `easeIn` at `t`, as the module's "Easing" gives it after GeckoLib's `EasingType`.
    fn ease_in(self, t: f64, argument: Option<f64>) -> f64 {
        use std::f64::consts::{FRAC_PI_2, PI};
        match self {
            Self::Sine => 1.0 - (t * FRAC_PI_2).cos(),
            Self::Quad => t * t,
            Self::Cubic => t.powi(3),
            Self::Quart => t.powi(4),
            Self::Quint => t.powi(5),
            Self::Expo => (10.0 * (t - 1.0)).exp2(),
            Self::Circ => 1.0 - (1.0 - t * t).max(0.0).sqrt(),
            Self::Back => {
                let overshoot = argument.map_or(BACK_OVERSHOOT, |n| n * BACK_OVERSHOOT);
                t * t * ((overshoot + 1.0) * t - overshoot)
            }
            Self::Elastic => {
                let bounciness = argument.unwrap_or(1.0);
                1.0 - (t * FRAC_PI_2).cos().powi(3) * (t * bounciness * PI).cos()
            }
            Self::Bounce => bounce(t, argument.unwrap_or(0.5)),
            Self::Step => {
                let steps = step_count(argument) as f64;
                ((t * steps).floor().min(steps - 1.0) / steps).max(0.0)
            }
        }
    }
}

/// The `back` easing's overshoot without an argument, and its unit with one.
const BACK_OVERSHOOT: f64 = 1.70158;

/// How many steps a `step` easing has: its argument cut to a whole number, else 2.
fn step_count(argument: Option<f64>) -> usize {
    argument.map_or(2, |steps| steps as usize)
}

impl Curve {
    /// How far along its segment the value is at `t` of the segment's time, 0 at 0; the segment
    /// ends at its keyframe's value whatever it gives at 1.
    fn ease(self, t: f64) -> f64 {
        let ease_in = |t: f64| self.shape.ease_in(t, self.argument);
        match self.mode {
            Mode::In => ease_in(t),
            Mode::Out => 1.0 - ease_in(1.0 - t),
            Mode::InOut if t < 0.5 => ease_in(t * 2.0) / 2.0,
            Mode::InOut => 1.0 - ease_in((1.0 - t) * 2.0) / 2.0,
        }
    }

    /// Into how many pieces of equal time its segment falls: a `step` easing's steps, else 1.
    fn pieces(self) -> usize {
        match self.shape {
            Shape::Step => step_count(self.argument),
            _ => 1,
        }
    }
}

/// GeckoLib's adjustable bounce, `n` its bounciness: the least of four parabolas. GeckoLib writes
/// their fractions as `float` constants, widened to `double`, and so does this.
fn bounce(t: f64, n: f64) -> f64 {
    let eleventh = |numerator: f32| f64::from(numerator / 11.0);
    let parabolas = [
        f64::from(121.0_f32 / 16.0) * t * t,
        f64::from(121.0_f32 / 4.0) * n * (t - eleventh(6.0)).powi(2) + 1.0 - n,
        121.0 * n * n * (t - eleventh(9.0)).powi(2) + 1.0 - n * n,
        484.0 * n * n * n * (t - eleventh(10.5)).powi(2) + 1.0 - n * n * n,
    ];
    parabolas.into_iter().fold(f64::INFINITY, f64::min)
}

/// A keyframe's `easing`, named in any case, with its `easingArgs`.
fn easing_of(json: &Value, arguments: Option<&Value>) -> Result<Easing, Problem> {
    let Value::String(name) = json else {
        return Err(reason(format!("easing is {}, not a string", kind_of(json))));
    };
    let lower = name.to_ascii_lowercase();
    let modes = [
        ("easeinout", Mode::InOut),
        ("easein", Mode::In),
        ("easeout", Mode::Out),
    ];
    let (mode, shape) = match lower.as_str() {
        "linear" | "none" => return Ok(Easing::Linear),
        "catmullrom" => return Ok(Easing::CatmullRom),
        "step" => (Mode::In, Shape::Step),
        _ => modes
            .into_iter()
            .find_map(|(prefix, mode)| Some((mode, Shape::named(lower.strip_prefix(prefix)?)?)))
            .ok_or_else(|| reason(format!("unknown easing {name:?}")))?,
    };
    let argument = match arguments {
        None | Some(Value::Null) => None,
        Some(Value::Array(items)) => match items.first().map(component).transpose()? {
            None => None,
            Some(Component::Number(argument)) => Some(f64::from(argument)),
            Some(Component::Expression(_, text)) => return Err(Problem::Molang(text)),
        },
        Some(other) => {
            return Err(reason(format!(
                "easingArgs is {}, not an array",
                kind_of(other)
            )));
        }
    };
    if let (Shape::Step, Some(steps)) = (shape, argument)
        && steps < 2.0
    {
        return Err(reason(format!(
            "the step easing needs at least 2 steps, not {steps}"
        )));
    }
    Ok(Easing::Curve(Curve {
        shape,
        mode,
        argument,
    }))
}

fn linear(time: f32, pre: [f32; 3], post: [f32; 3]) -> Keyframe {
    Keyframe {
        time,
        pre,
        post,
        interpolation: Interpolation::Linear,
    }
}

/// A keyframe's `pre` or `post`, an array or `{"vector": ...}`, as the file writes it.
fn side(kind: Channel, map: &Map<String, Value>, key: &str) -> Result<Option<Vector>, Problem> {
    let Some(value) = map.get(key) else {
        return Ok(None);
    };
    let value = match value {
        Value::Object(inner) => inner
            .get("vector")
            .ok_or_else(|| reason(format!("{key} is an object without vector")))?,
        value => value,
    };
    vector(kind, value)
        .map(Some)
        .map_err(|problem| problem.within(key))
}

/// A value as the file writes it: three components, or for a scale one for all three.
fn vector(kind: Channel, json: &Value) -> Result<Vector, Problem> {
    match json {
        Value::Array(items) => match items.as_slice() {
            [x, y, z] => Ok([component(x)?, component(y)?, component(z)?]),
            items => Err(reason(format!("a vector of {} values, not 3", items.len()))),
        },
        Value::Number(_) | Value::String(_) => {
            let value = component(json)?;
            match kind {
                Channel::Scale => Ok([value.clone(), value.clone(), value]),
                _ => Err(reason(format!(
                    "one number is a value for a scale only, not a {}",
                    kind.name()
                ))),
            }
        }
        other => Err(reason(format!(
            "a value is {}, not a vector",
            kind_of(other)
        ))),
    }
}

/// A number, or a string that parses as one; any other string is a Molang expression.
fn component(json: &Value) -> Result<Component, Problem> {
    let number = match json {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => match text.trim().parse::<f64>() {
            Ok(number) => Some(number),
            Err(_) => return expression(text),
        },
        other => {
            return Err(reason(format!(
                "a component is {}, not a number",
                kind_of(other)
            )));
        }
    };
    number
        .and_then(finite)
        .map(Component::Number)
        .ok_or_else(|| reason(format!("{json} is not a finite number")))
}

/// A Molang expression of the module's subset, read as its value when it doesn't use
/// `query.anim_time`; any other string is refused as Molang.
fn expression(text: &str) -> Result<Component, Problem> {
    let Some(expression) = molang::parse(text) else {
        return Err(Problem::Molang(text.to_owned()));
    };
    if expression.uses_time() {
        return Ok(Component::Expression(expression, text.to_owned()));
    }
    finite(expression.eval(0.0))
        .map(Component::Number)
        .ok_or_else(|| reason(format!("the expression {text:?} is not a finite number")))
}

/// A number that stays finite as an `f32`: 1e39 doesn't, it would become infinity.
fn finite(number: f64) -> Option<f32> {
    let number = number as f32;
    number.is_finite().then_some(number)
}

fn kind_of(json: &Value) -> &'static str {
    match json {
        Value::Null => "null",
        Value::Bool(_) => "a boolean",
        Value::Number(_) => "a number",
        Value::String(_) => "a string",
        Value::Array(_) => "an array",
        Value::Object(_) => "an object",
    }
}

/// A `*.animation.json`: its animations in file order.
#[derive(Deserialize)]
struct FileJson {
    animations: Ordered<AnimationJson>,
}

#[derive(Deserialize)]
struct AnimationJson {
    #[serde(rename = "loop")]
    looping: Option<Value>,
    animation_length: Option<Value>,
    #[serde(default)]
    bones: Ordered<BoneJson>,
}

#[derive(Deserialize)]
struct BoneJson {
    rotation: Option<Value>,
    position: Option<Value>,
    scale: Option<Value>,
}

/// A JSON object's entries in file order, which `serde_json`'s own map sorts by key. A key written
/// twice keeps its first place and takes its last value, as Gson's `JsonObject` does.
struct Ordered<T>(Vec<(String, T)>);

impl<T> Default for Ordered<T> {
    fn default() -> Self {
        Self(Vec::new())
    }
}

impl<'de, T: Deserialize<'de>> Deserialize<'de> for Ordered<T> {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        deserializer.deserialize_map(OrderedVisitor(PhantomData))
    }
}

struct OrderedVisitor<T>(PhantomData<T>);

impl<'de, T: Deserialize<'de>> Visitor<'de> for OrderedVisitor<T> {
    type Value = Ordered<T>;

    fn expecting(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str("an object")
    }

    fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Ordered<T>, A::Error> {
        let mut entries: Vec<(String, T)> = Vec::new();
        let mut places: HashMap<String, usize> = HashMap::new();
        while let Some((key, value)) = map.next_entry::<String, T>()? {
            match places.get(&key).copied() {
                Some(place) => entries[place].1 = value,
                None => {
                    places.insert(key.clone(), entries.len());
                    entries.push((key, value));
                }
            }
        }
        Ok(Ordered(entries))
    }
}
