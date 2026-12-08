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
//! - `{"vector": [x, y, z]}`, as GeckoLib's Blockbench plugin writes it: its `easing` and
//!   `easingArgs` are not read yet (logged at debug level) and the keyframe is linear;
//! - `{"pre": ..., "post": ..., "lerp_mode": ...}`, `pre` and `post` each an array or
//!   `{"vector": [x, y, z]}`, either one standing for both when the other is missing.
//!
//! A component is a number, or a string that parses as one (`"-2.5"`). Any other string is a
//! Molang expression, refused as [`GeoAnimationError::Molang`]. Every number, times included, is
//! finite as an `f32`. `format_version`, `anim_time_update`, `blend_weight`,
//! `override_previous_animation`, `timeline`, `sound_effects` and `particle_effects` are ignored.
//! A key written twice in `animations` or `bones` keeps its first place and its last value, as
//! GeckoLib's JSON reader keeps it.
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

#[cfg(test)]
#[path = "bedrock_animation_tests.rs"]
mod tests;

/// The keys that make an object one keyframe rather than a map from times to keyframes.
const KEYFRAME_KEYS: [&str; 3] = ["vector", "pre", "post"];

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
    /// values, a number that isn't finite as an `f32`, an unknown `lerp_mode`, and the like.
    Animation {
        /// The animation's name.
        name: String,
        /// What is wrong, naming the bone, the channel and the time.
        reason: String,
    },
    /// A value is a Molang expression, which isn't read yet.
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

/// One animation's holder, its `id` the file's, and its loop mode.
fn animation(id: &Identifier, json: &AnimationJson) -> Result<(AnimationHolder, GeoLoop), Problem> {
    let loop_mode = match &json.looping {
        Some(Value::Bool(true)) => GeoLoop::Loop,
        Some(Value::String(mode)) if mode == "loop" => GeoLoop::Loop,
        Some(Value::String(mode)) if mode == "hold_on_last_frame" => GeoLoop::HoldOnLastFrame,
        _ => GeoLoop::PlayOnce,
    };
    let mut bones = Vec::with_capacity(json.bones.0.len());
    for (bone, channels) in &json.bones.0 {
        let mut read = Vec::new();
        for (kind, value) in [
            (Channel::Rotation, &channels.rotation),
            (Channel::Position, &channels.position),
            (Channel::Scale, &channels.scale),
        ] {
            if let Some(value) = value {
                let place = || format!("bone {bone:?} {}", kind.name());
                read.push(channel(kind, value).map_err(|problem| problem.within(&place()))?);
            }
        }
        bones.push((bone.clone(), read));
    }
    let length = match &json.animation_length {
        Some(value) => {
            let length = component(value).map_err(|problem| problem.within("animation_length"))?;
            if length < 0.0 {
                return Err(reason(format!("animation_length {length} is negative")));
            }
            length
        }
        None => bones
            .iter()
            .flat_map(|(_, channels)| channels)
            .filter_map(|channel| channel.keyframes.last())
            .map(|keyframe| keyframe.time)
            .fold(0.0, f32::max),
    };
    let holder = AnimationHolder {
        id: id.clone(),
        length,
        looping: loop_mode == GeoLoop::Loop,
        bones,
        types: Vec::new(),
    };
    Ok((holder, loop_mode))
}

/// A channel's keyframes in time order: one at time 0 for a constant, else one per time key. A
/// `step` keyframe's `pre` is the previous keyframe's `post`.
fn channel(kind: Channel, json: &Value) -> Result<AnimationChannel, Problem> {
    let mut read = match json {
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
    read.sort_by(|(a, _), (b, _)| a.time.total_cmp(&b.time));
    let mut keyframes: Vec<Keyframe> = Vec::with_capacity(read.len());
    for (mut keyframe, step) in read {
        if let (true, Some(previous)) = (step, keyframes.last()) {
            keyframe.pre = previous.post;
        }
        keyframes.push(keyframe);
    }
    Ok(AnimationChannel {
        target: kind.target(),
        keyframes,
    })
}

/// A time key in seconds.
fn time(key: &str) -> Result<f32, Problem> {
    let Ok(time) = key.trim().parse::<f64>() else {
        return Err(reason(format!("the time {key:?} is not a number")));
    };
    finite(time).ok_or_else(|| reason(format!("the time {key:?} is not a finite number")))
}

/// One keyframe at `time`, converted to vanilla's frame, and whether its `lerp_mode` is `step`.
fn keyframe(kind: Channel, time: f32, json: &Value) -> Result<(Keyframe, bool), Problem> {
    let Value::Object(map) = json else {
        let value = kind.convert(vector(kind, json)?);
        return Ok((linear(time, value, value), false));
    };
    if let Some(easing) = map.get("easing") {
        log::debug!("geo animation: easing {easing} is not read yet; the keyframe is linear");
    }
    let (pre, post) = match (side(kind, map, "pre")?, side(kind, map, "post")?) {
        (Some(pre), Some(post)) => (pre, post),
        (Some(one), None) | (None, Some(one)) => (one, one),
        (None, None) => match map.get("vector") {
            Some(value) => {
                let value = vector(kind, value)?;
                (value, value)
            }
            None => return Err(reason("a keyframe object without vector, pre or post")),
        },
    };
    let mut keyframe = linear(time, kind.convert(pre), kind.convert(post));
    let step = match map.get("lerp_mode") {
        None => false,
        Some(Value::String(mode)) => match mode.as_str() {
            "linear" => false,
            "catmullrom" => {
                keyframe.interpolation = Interpolation::CatmullRom;
                false
            }
            "step" => true,
            other => return Err(reason(format!("unknown lerp_mode {other:?}"))),
        },
        Some(other) => {
            return Err(reason(format!(
                "lerp_mode is {}, not a string",
                kind_of(other)
            )));
        }
    };
    Ok((keyframe, step))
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
fn side(kind: Channel, map: &Map<String, Value>, key: &str) -> Result<Option<[f32; 3]>, Problem> {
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
fn vector(kind: Channel, json: &Value) -> Result<[f32; 3], Problem> {
    match json {
        Value::Array(items) => match items.as_slice() {
            [x, y, z] => Ok([component(x)?, component(y)?, component(z)?]),
            items => Err(reason(format!("a vector of {} values, not 3", items.len()))),
        },
        Value::Number(_) | Value::String(_) => {
            let value = component(json)?;
            match kind {
                Channel::Scale => Ok([value; 3]),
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
fn component(json: &Value) -> Result<f32, Problem> {
    let number = match json {
        Value::Number(number) => number.as_f64(),
        Value::String(text) => match text.trim().parse::<f64>() {
            Ok(number) => Some(number),
            Err(_) => return Err(Problem::Molang(text.clone())),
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
        .ok_or_else(|| reason(format!("{json} is not a finite number")))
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
