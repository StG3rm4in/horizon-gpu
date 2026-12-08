use super::*;
use crate::{AnimationState, JsonAnimationType, RegisteredAnimationType, parse_geo_model};
use serde_json::json;
use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, FRAC_PI_6};

fn id() -> Identifier {
    Identifier::parse("test:geo_animations").unwrap()
}

/// A file of `animations`, written compactly.
fn file(animations: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({"format_version": "1.8.0", "animations": animations})).unwrap()
}

/// What a file whose one animation, `a`, has `bones` reads as.
fn read(bones: Value) -> Result<Vec<GeoAnimation>, GeoAnimationError> {
    parse_geo_animations(&file(json!({"a": {"bones": bones}})), &id())
}

/// The one animation of a file whose one animation has `bones`.
fn one(bones: Value) -> GeoAnimation {
    read(bones).unwrap().into_iter().next().unwrap()
}

/// Bone `b`'s one channel, `channel`, written as `value`.
fn channel_of(channel: &str, value: Value) -> AnimationChannel {
    let mut animation = one(json!({"b": {channel: value}}));
    let (_, mut channels) = animation.holder.bones.remove(0);
    channels.remove(0)
}

/// The reason a file whose one animation, `a`, has `bones` is refused for.
fn refused(bones: Value) -> String {
    match read(bones) {
        Err(GeoAnimationError::Animation { name, reason }) => {
            assert_eq!(name, "a");
            reason
        }
        other => panic!("expected an Animation error, got {other:?}"),
    }
}

fn assert_near(actual: [f32; 3], expected: [f32; 3]) {
    for (a, e) in actual.into_iter().zip(expected) {
        assert!((a - e).abs() < 1e-5, "{actual:?} is not {expected:?}");
    }
}

/// A linear channel keyed at 0 and 1 s samples halfway between them at 0.5 s.
#[test]
fn linear_channel_samples_the_midpoint() {
    let channel = channel_of("position", json!({"0.0": [0, 0, 0], "1.0": [2, 4, 6]}));
    assert_eq!(channel.target, AnimationTarget::Position);
    let times: Vec<_> = channel.keyframes.iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 1.0]);
    assert!(
        channel
            .keyframes
            .iter()
            .all(|k| k.interpolation == Interpolation::Linear)
    );
    assert_near(channel.sample(0.5, 1.0).unwrap(), [1.0, -2.0, 3.0]);
}

/// `"lerp_mode": "catmullrom"` keeps a Catmull-Rom keyframe; `linear`, or none, is linear.
#[test]
fn catmullrom_lerp_mode_keeps_catmull_rom() {
    let channel = channel_of(
        "rotation",
        json!({
            "0": [0, 0, 0],
            "0.5": {"post": [90, 0, 0], "lerp_mode": "catmullrom"},
            "1": {"post": {"vector": [0, 0, 0]}, "lerp_mode": "linear"}
        }),
    );
    let modes: Vec<_> = channel.keyframes.iter().map(|k| k.interpolation).collect();
    let expected = [
        Interpolation::Linear,
        Interpolation::CatmullRom,
        Interpolation::Linear,
    ];
    assert_eq!(modes, expected);
    assert_eq!(
        channel.keyframes[1].post,
        bedrock_rotation([90.0, 0.0, 0.0])
    );
}

/// A `step` keyframe arrives at the previous keyframe's value: the channel holds that value until
/// the step's time, then leaves from the step's own.
#[test]
fn step_holds_the_previous_value_until_its_time() {
    let channel = channel_of(
        "position",
        json!({
            "0": [1, 0, 0],
            "1": {"post": [5, 0, 0], "lerp_mode": "step"},
            "2": [9, 0, 0]
        }),
    );
    let step = channel.keyframes[1];
    assert_eq!((step.pre, step.post), ([1.0, 0.0, 0.0], [5.0, 0.0, 0.0]));
    assert_eq!(step.interpolation, Interpolation::Linear);
    for seconds in [0.0, 0.5, 0.99, 1.0] {
        assert_near(channel.sample(seconds, 1.0).unwrap(), [1.0, 0.0, 0.0]);
    }
    assert_near(channel.sample(1.5, 1.0).unwrap(), [7.0, 0.0, 0.0]);
}

/// `pre` and `post` are kept, each an array or `{"vector"}`, one standing for both when the other
/// is missing: the channel arrives at a keyframe's `pre` and leaves from its `post`.
#[test]
fn pre_and_post_are_kept() {
    let channel = channel_of(
        "position",
        json!({
            "0": [0, 0, 0],
            "1": {"pre": [1, 2, 3], "post": {"vector": [4, 5, 6]}},
            "2": {"post": {"vector": [7, 8, 9]}},
            "3": {"pre": [1, 1, 1]}
        }),
    );
    let sides: Vec<_> = channel.keyframes.iter().map(|k| (k.pre, k.post)).collect();
    assert_eq!(sides[1], ([1.0, -2.0, 3.0], [4.0, -5.0, 6.0]));
    assert_eq!(sides[2], ([7.0, -8.0, 9.0], [7.0, -8.0, 9.0]));
    assert_eq!(sides[3], ([1.0, -1.0, 1.0], [1.0, -1.0, 1.0]));
    assert_near(channel.sample(0.5, 1.0).unwrap(), [0.5, -1.0, 1.5]);
    assert_near(channel.sample(1.5, 1.0).unwrap(), [5.5, -6.5, 7.5]);
}

/// Position y is negated, rotation becomes radians with its signs, scale is stored as its offset
/// from 1 (one number standing for all three). A constant is one keyframe at 0, and a bone's
/// channels come in the order rotation, position, scale.
#[test]
fn values_are_converted_to_vanillas_frame() {
    let animation = one(json!({
        "b": {"scale": 1.5, "position": [1, 2, 3], "rotation": [90, -45, 30]},
        "c": {"scale": [2, 1, 0.5], "position": {"vector": [0, 1, 0]}}
    }));
    let bones = &animation.holder.bones;
    let targets: Vec<_> = bones[0].1.iter().map(|c| c.target).collect();
    let expected = [
        AnimationTarget::Rotation,
        AnimationTarget::Position,
        AnimationTarget::Scale,
    ];
    assert_eq!(targets, expected);
    let constant = |channel: &AnimationChannel| {
        assert_eq!(channel.keyframes.len(), 1);
        let keyframe = channel.keyframes[0];
        assert_eq!((keyframe.time, keyframe.pre), (0.0, keyframe.post));
        keyframe.post
    };
    let rotation = constant(&bones[0].1[0]);
    assert_eq!(rotation, bedrock_rotation([90.0, -45.0, 30.0]));
    assert_near(rotation, [FRAC_PI_2, -FRAC_PI_4, FRAC_PI_6]);
    assert_eq!(constant(&bones[0].1[1]), [1.0, -2.0, 3.0]);
    assert_eq!(constant(&bones[0].1[2]), [0.5; 3]);
    assert_eq!(constant(&bones[1].1[0]), [0.0, -1.0, 0.0]);
    assert_eq!(constant(&bones[1].1[1]), [1.0, 0.0, -0.5]);
}

/// `loop: true` (and GeckoLib's `"loop"`) loops, `"hold_on_last_frame"` holds and anything else
/// plays once. `animation_length` is the length, else the last keyframe's time over all channels.
#[test]
fn loop_modes_and_lengths() {
    let bones = || {
        json!({"b": {
            "rotation": {"0": [0, 0, 0], "1.5": [0, 90, 0]},
            "position": {"0.75": [0, 1, 0]}
        }})
    };
    let bytes = file(json!({
        "looped": {"loop": true, "animation_length": 2, "bones": bones()},
        "held": {"loop": "hold_on_last_frame", "bones": bones()},
        "once": {"bones": {}},
        "named": {"loop": "loop", "animation_length": "0.5"},
        "unlooped": {"loop": false, "bones": bones()},
        "odd": {"loop": 3}
    }));
    let animations = parse_geo_animations(&bytes, &id()).unwrap();
    assert_eq!(animations.len(), 6);
    let expected = [
        ("looped", GeoLoop::Loop, 2.0),
        ("held", GeoLoop::HoldOnLastFrame, 1.5),
        ("once", GeoLoop::PlayOnce, 0.0),
        ("named", GeoLoop::Loop, 0.5),
        ("unlooped", GeoLoop::PlayOnce, 1.5),
        ("odd", GeoLoop::PlayOnce, 0.0),
    ];
    for (name, mode, length) in expected {
        let animation = animations.iter().find(|a| a.name == name).unwrap();
        assert_eq!(animation.loop_mode, mode, "{name}");
        assert_eq!(animation.holder.looping, mode == GeoLoop::Loop, "{name}");
        assert_eq!(animation.holder.length, length, "{name}");
        assert_eq!(animation.holder.id, id());
        assert!(animation.holder.types.is_empty());
    }
}

/// Animations and bones keep the file's order, which `serde_json`'s own map would sort; a name
/// written twice keeps its first place and takes its last value.
#[test]
fn animations_and_bones_keep_file_order() {
    let bytes = br#"{"animations": {
        "walk": {"bones": {"z": {"scale": 1}, "a": {"scale": 1}, "m": {"scale": 1}}},
        "idle": {},
        "attack": {},
        "idle": {"loop": true}
    }}"#;
    let animations = parse_geo_animations(bytes, &id()).unwrap();
    let names: Vec<_> = animations.iter().map(|a| a.name.as_str()).collect();
    assert_eq!(names, ["walk", "idle", "attack"]);
    let bones: Vec<_> = animations[0]
        .holder
        .bones
        .iter()
        .map(|(bone, _)| bone.as_str())
        .collect();
    assert_eq!(bones, ["z", "a", "m"]);
    assert_eq!(animations[1].loop_mode, GeoLoop::Loop);
}

/// A model whose top bone is named `root`, as GeckoLib models often are.
fn model() -> GeoModel {
    let bytes = serde_json::to_vec(&json!({
        "format_version": "1.12.0",
        "minecraft:geometry": [{
            "description": {
                "identifier": "geometry.test", "texture_width": 64, "texture_height": 64
            },
            "bones": [
                {"name": "root", "pivot": [0, 0, 0]},
                {"name": "body", "parent": "root", "pivot": [0, 12, 0]},
                {"name": "head", "parent": "body", "pivot": [0, 24, 0]},
                {"name": "arm", "parent": "root", "pivot": [5, 22, 0]}
            ]
        }]
    }))
    .unwrap();
    parse_geo_model(&bytes, None).unwrap()
}

/// Baking against a step 2 `GeoModel` resolves every bone the model has, the file's bone `root`
/// included (where `AnimationHolder::bake` takes the model's own root), and leaves out a bone the
/// model lacks; the baked animation then plays on those bones. Registered types are refused.
#[test]
fn bake_resolves_bones_among_the_models_bones() {
    let model = model();
    let animation = one(json!({
        "head": {"rotation": [0, 90, 0]},
        "tail": {"rotation": [10, 0, 0]},
        "root": {"position": [0, 2, 0]},
        "arm": {"scale": 2}
    }));
    let baked = animation.bake(&model).unwrap();
    let paths: Vec<_> = baked
        .entries
        .iter()
        .map(|(path, _)| path.as_slice())
        .collect();
    let expected: [&[u32]; 3] = [&[0, 1], &[0, 0, 0], &[0]];
    assert_eq!(paths, expected);
    assert_eq!(baked.entries[0].1, animation.holder.bones[0].1[0]);
    let vanilla = animation.holder.bake(&model.root).unwrap();
    assert!(vanilla.entries.iter().any(|(path, _)| path.is_empty()));

    let mut posed = model.root.clone();
    let mut state = AnimationState::new();
    state.start(0);
    baked.apply(&mut posed, &state, 0.0);
    assert_eq!([posed.x, posed.y, posed.z], [0.0; 3]);
    let root = posed.get_child("root").unwrap();
    assert_eq!([root.x, root.y, root.z], [0.0, 22.0, 0.0]);
    let head = root.get_child("body").unwrap().get_child("head").unwrap();
    let turned = [head.x_rot, head.y_rot, head.z_rot];
    assert_near(turned, bedrock_rotation([0.0, 90.0, 0.0]));
    assert_eq!(root.get_child("arm").unwrap().x_scale, 2.0);

    let mut typed = animation.clone();
    typed.holder.types.push(RegisteredAnimationType {
        kind: JsonAnimationType::Target(Identifier::parse("test:glow").unwrap()),
        owner: "test".to_owned(),
    });
    assert!(matches!(
        typed.bake(&model),
        Err(AnimationError::NeedsTypes { .. })
    ));
}

/// GeckoLib's `{"vector", "easing", "easingArgs"}` keyframe reads as a linear one, its easing not
/// read yet; a string that parses as a number is that number, a time key included.
#[test]
fn easing_is_ignored_and_numeric_strings_are_numbers() {
    let channel = channel_of(
        "rotation",
        json!({
            "0": {"vector": ["0", " 45 ", 0], "easing": "easeInOutBack", "easingArgs": [2]},
            " 1.0": [0, "-90.5", 0]
        }),
    );
    let times: Vec<_> = channel.keyframes.iter().map(|k| k.time).collect();
    assert_eq!(times, [0.0, 1.0]);
    assert!(
        channel
            .keyframes
            .iter()
            .all(|k| k.interpolation == Interpolation::Linear)
    );
    assert_eq!(
        channel.keyframes[0].post,
        bedrock_rotation([0.0, 45.0, 0.0])
    );
    assert_eq!(
        channel.keyframes[1].pre,
        bedrock_rotation([0.0, -90.5, 0.0])
    );
}

/// Each fault is refused with its own error: the file's shape as `Json`, a value as `Animation`
/// naming the animation and where the value is, a Molang expression as `Molang`.
#[test]
fn faults_are_refused_with_named_errors() {
    let broken: [&[u8]; 5] = [
        b"{\"animations\": {",
        b"[]",
        b"{}",
        b"{\"animations\": []}",
        b"{\"animations\": {\"a\": {\"bones\": {\"b\": 3}}}}",
    ];
    for bytes in broken {
        let result = parse_geo_animations(bytes, &id());
        assert!(
            matches!(result, Err(GeoAnimationError::Json(_))),
            "{result:?}"
        );
    }
    let cases = [
        (
            json!({"b": {"rotation": {"abc": [0, 0, 0]}}}),
            "the time \"abc\"",
        ),
        (json!({"b": {"position": [1, 2]}}), "a vector of 2 values"),
        (json!({"b": {"position": {"0": ["NaN", 0, 0]}}}), "finite"),
        (json!({"b": {"position": [1e39, 0, 0]}}), "finite"),
        (json!({"b": {"scale": {"NaN": 1}}}), "finite"),
        (json!({"b": {"rotation": 5}}), "scale only"),
        (
            json!({"b": {"rotation": {"0": {"post": [0, 0, 0], "lerp_mode": "bezier"}}}}),
            "bezier",
        ),
        (
            json!({"b": {"rotation": {"0": {"easing": "linear"}}}}),
            "without vector",
        ),
        (json!({"b": {"rotation": [true, 0, 0]}}), "a boolean"),
    ];
    for (bones, expected) in cases {
        let reason = refused(bones);
        assert!(reason.starts_with("bone \"b\" "), "{reason:?}");
        assert!(
            reason.contains(expected),
            "{reason:?} should say {expected:?}"
        );
    }
    let negative = file(json!({"a": {"animation_length": -1}}));
    let result = parse_geo_animations(&negative, &id());
    assert!(
        matches!(result, Err(GeoAnimationError::Animation { .. })),
        "{result:?}"
    );
    let expression = "Math.cos(query.anim_time * 360) * 17";
    assert_eq!(
        read(json!({"b": {"rotation": {"0": [expression, 0, 0]}}})),
        Err(GeoAnimationError::Molang {
            name: "a".to_owned(),
            expression: expression.to_owned(),
        })
    );
}

/// Every truncated prefix of a file using each form is refused, without a panic.
#[test]
fn no_panic_on_any_truncated_prefix() {
    let bytes = file(json!({
        "a": {"loop": "hold_on_last_frame", "animation_length": 1.5, "bones": {"b": {
            "rotation": {
                "0": [0, "45", 0],
                "0.5": {"post": {"vector": [1, 2, 3]}, "lerp_mode": "catmullrom"}
            },
            "position": {
                "0": {"vector": [0, 1, 0], "easing": "easeInSine"},
                "1": {"pre": [1, 1, 1], "post": [2, 2, 2], "lerp_mode": "step"}
            },
            "scale": 1.5
        }}},
        "c": {"loop": true, "bones": {"d": {"scale": [1, 2, 3]}}}
    }));
    assert_eq!(parse_geo_animations(&bytes, &id()).map(|a| a.len()), Ok(2));
    for end in 0..bytes.len() {
        let result = parse_geo_animations(&bytes[..end], &id());
        assert!(
            result.is_err(),
            "a prefix of {end} bytes read as {result:?}"
        );
    }
}
