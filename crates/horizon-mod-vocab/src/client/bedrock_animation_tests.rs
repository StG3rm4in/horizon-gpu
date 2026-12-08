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

/// GeckoLib's `{"vector", "easing", "easingArgs"}` keyframe reads as a linear one: the first
/// keyframe's easing shapes no segment. A string that parses as a number is that number, a time
/// key included.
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
    let expression = "query.ground_speed * 17";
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

/// The one animation, `length` seconds long, of a file whose one animation has `bones`.
fn timed(length: f32, bones: Value) -> GeoAnimation {
    let bytes = file(json!({"a": {"animation_length": length, "bones": bones}}));
    let animations = parse_geo_animations(&bytes, &id()).unwrap();
    animations.into_iter().next().unwrap()
}

/// `easeInOutBack` with its default overshoot, written out from the formula.
fn ease_in_out_back(t: f32) -> f32 {
    let ease_in = |u: f32| u * u * (2.70158 * u - 1.70158);
    if t < 0.5 {
        ease_in(2.0 * t) / 2.0
    } else {
        1.0 - ease_in(2.0 - 2.0 * t) / 2.0
    }
}

/// An `easeInOutBack` segment, resampled into linear keyframes 1/60 s apart, stays within 1e-3
/// of its curve at 100 points; `easingArgs` scales `easeInBack`'s overshoot as GeckoLib does, the
/// name in any case.
#[test]
fn eased_segments_follow_their_curve() {
    let animation = one(json!({
        "b": {"position": {
            "0": [0, 0, 0],
            "1": {"vector": [1, 0, 0], "easing": "easeInOutBack"}
        }},
        "c": {"position": {
            "0": [0, 0, 0],
            "1": {"vector": [1, 0, 0], "easing": "EaseInBack", "easingArgs": [2]}
        }}
    }));
    let channel = &animation.holder.bones[0].1[0];
    for point in 0..100 {
        let t = point as f32 / 99.0;
        let x = channel.sample(t, 1.0).unwrap()[0];
        assert!((x - ease_in_out_back(t)).abs() < 1e-3, "{x} at {t}");
    }
    // easeInBack with an argument of 2, an overshoot of 2 * 1.70158, halfway.
    let overshoot = 2.0 * 1.70158;
    let expected = 0.25 * ((overshoot + 1.0) * 0.5 - overshoot);
    let back = &animation.holder.bones[1].1[0];
    assert_near(back.sample(0.5, 1.0).unwrap(), [expected, 0.0, 0.0]);
}

/// `lerp_mode` `step`, Bedrock's, holds the previous value until its keyframe's time, then jumps;
/// it is not the `step` easing.
#[test]
fn lerp_mode_step_jumps() {
    let channel = channel_of(
        "position",
        json!({"0": {"vector": [0, 0, 0]}, "1": {"vector": [4, 0, 0], "lerp_mode": "step"}}),
    );
    assert_eq!(channel.keyframes.len(), 2);
    assert_near(channel.sample(0.99, 1.0).unwrap(), [0.0; 3]);
    assert_near(channel.sample(1.01, 1.0).unwrap(), [4.0, 0.0, 0.0]);
}

/// GeckoLib's `step` easing: 2 steps by default, so half the way from halfway on, and `n` steps
/// of `1/n` with an argument, cut to a whole number; one keyframe a step, the keyframe's own value
/// reached only at its time. Fewer than 2 steps are refused.
#[test]
fn step_easing_holds_each_step() {
    let segment = |easing: Value| {
        let mut keyframe = json!({"vector": [4, 0, 0], "easing": "step"});
        if !easing.is_null() {
            keyframe["easingArgs"] = easing;
        }
        json!({"0": [0, 0, 0], "1": keyframe})
    };
    let two = channel_of("position", segment(Value::Null));
    assert_eq!(two.keyframes.len(), 3);
    for (seconds, x) in [
        (0.25, 0.0),
        (0.49, 0.0),
        (0.51, 2.0),
        (0.99, 2.0),
        (1.01, 4.0),
    ] {
        assert_near(two.sample(seconds, 1.0).unwrap(), [x, 0.0, 0.0]);
    }
    for argument in [json!([4]), json!([4.9])] {
        let four = channel_of("position", segment(argument));
        assert_eq!(four.keyframes.len(), 5);
        let samples = [
            (0.1, 0.0),
            (0.3, 1.0),
            (0.6, 2.0),
            (0.8, 3.0),
            (0.99, 3.0),
            (1.01, 4.0),
        ];
        for (seconds, x) in samples {
            assert_near(four.sample(seconds, 1.0).unwrap(), [x, 0.0, 0.0]);
        }
    }
    let reason = refused(json!({"b": {"position": segment(json!([1]))}}));
    assert!(reason.contains("at least 2 steps"), "{reason:?}");
}

/// GeckoLib's `back`, adjustable `bounce` (0.5 without an argument) and `expo`, read at keyframes
/// of 1 s segments from 0 to 1; `none` is linear and `catmullrom` a Catmull-Rom segment.
#[test]
fn geckolib_bounce_expo_and_names() {
    let eased = |easing: &str, arguments: Value| {
        json!({"position": {
            "0": [0, 0, 0],
            "1": {"vector": [1, 0, 0], "easing": easing, "easingArgs": arguments}
        }})
    };
    let animation = one(json!({
        "in_bounce": eased("easeInBounce", json!([])),
        "in_bounce_1": eased("easeInBounce", json!([1])),
        "out_bounce": eased("easeOutBounce", Value::Null),
        "in_expo": eased("EASEINEXPO", json!([])),
        "in_out_expo": eased("easeInOutExpo", json!([])),
        "none": eased("none", json!([])),
        "catmullrom": {"position": {
            "0": [0, 0, 0],
            "1": {"vector": [1, 0, 0], "easing": "catmullrom"},
            "2": [3, 0, 0]
        }}
    }));
    // `json!` sorts an object's keys, so the bones are found by name, not by place.
    let channel = |bone: &str| {
        let (_, channels) = animation
            .holder
            .bones
            .iter()
            .find(|(name, _)| name == bone)
            .unwrap();
        &channels[0]
    };
    // GeckoLib's easeIn of a shape is the shape itself, and its bounce is the least of the four
    // parabolas: 121/16 t² at 0.25, 15.125 (t - 6/11)² + 0.5 at 0.5 and 30.25 (t - 9/11)² + 0.75
    // at 0.75.
    let checks = [
        ("in_bounce", 0.25, 0.47265625),
        ("in_bounce", 0.5, 0.53125),
        ("in_bounce", 0.75, 0.890625),
        // A bounciness of 1: 30.25 (0.5 - 6/11)².
        ("in_bounce_1", 0.5, 0.0625),
        // easeOut: 1 - bounce(1 - 0.5).
        ("out_bounce", 0.5, 1.0 - 0.53125),
        // 2^(10 (t - 1)), and half of it at 2t for the first half of easeInOut.
        ("in_expo", 0.5, 0.03125),
        ("in_out_expo", 0.25, 0.015625),
        ("none", 0.5, 0.5),
    ];
    for (bone, seconds, expected) in checks {
        let x = channel(bone).sample(seconds, 1.0).unwrap()[0];
        assert!((x - expected).abs() < 1e-5, "{bone} at {seconds}: {x}");
    }
    let catmull = channel("catmullrom");
    assert_eq!(catmull.keyframes.len(), 3);
    assert_eq!(
        catmull.keyframes[1].interpolation,
        Interpolation::CatmullRom
    );
}

/// A 1 s eased segment becomes 61 linear keyframes 1/60 s apart, its ends included; an unknown
/// easing is refused, naming it.
#[test]
fn a_one_second_eased_segment_has_61_keyframes() {
    let channel = channel_of(
        "position",
        json!({"0": [0, 0, 0], "1": {"vector": [1, 0, 0], "easing": "easeInSine"}}),
    );
    assert_eq!(channel.keyframes.len(), 61);
    for (index, keyframe) in channel.keyframes.iter().enumerate() {
        assert!((keyframe.time - index as f32 / 60.0).abs() < 1e-6);
        assert_eq!(keyframe.interpolation, Interpolation::Linear);
        assert_eq!(keyframe.pre, keyframe.post);
    }
    assert_eq!(channel.keyframes[60].post, [1.0, 0.0, 0.0]);
    let reason = refused(json!({"b": {"position": {
        "0": [0, 0, 0],
        "1": {"vector": [1, 0, 0], "easing": "easeInWobble"}
    }}}));
    assert!(reason.contains("\"easeInWobble\""), "{reason:?}");
}

/// When a channel has a resampled segment, its Catmull-Rom segments are resampled from the
/// keyframes as written, so that each spline keeps its neighbours.
#[test]
fn catmull_rom_segments_beside_a_resampled_one_are_resampled() {
    let channel = channel_of(
        "position",
        json!({
            "0": [0, 0, 0],
            "1": {"vector": [1, 0, 0], "easing": "easeInQuad"},
            "2": {"post": [3, 0, 0], "lerp_mode": "catmullrom"}
        }),
    );
    assert_eq!(channel.keyframes.len(), 121);
    // Mth.catmullrom(0.5, 0, 1, 3, 3): the sampler's spline from 1 to 2 s, halfway.
    assert_near(channel.sample(1.5, 1.0).unwrap(), [2.0625, 0.0, 0.0]);
}

/// Occultism's walk cycle, `Math.cos(query.anim_time * 360) * 17` as a constant channel, is
/// resampled over the animation's length: 17, 0 and -17 degrees at 0, 0.25 and 0.5 s.
#[test]
fn a_constant_of_time_is_resampled_over_the_length() {
    let animation = timed(
        1.0,
        json!({"leg": {"rotation": ["Math.cos(query.anim_time * 360) * 17", 0, 0]}}),
    );
    let channel = &animation.holder.bones[0].1[0];
    assert_eq!(channel.keyframes.len(), 61);
    for (seconds, degrees) in [(0.0, 17.0), (0.25, 0.0), (0.5, -17.0)] {
        let x = channel.sample(seconds, 1.0).unwrap()[0].to_degrees();
        assert!((x - degrees).abs() < 1e-3, "{x} at {seconds}");
    }
}

/// A segment with an expression of time at one end is resampled, both ends evaluated at each new
/// keyframe's time.
#[test]
fn a_segment_of_time_is_resampled() {
    let channel = channel_of(
        "position",
        json!({"0": ["q.anim_time * 10", 0, 0], "1": [0, 0, 0]}),
    );
    assert_eq!(channel.keyframes.len(), 61);
    // From 10 t to 0, halfway: 5 + (0 - 5) / 2.
    assert_near(channel.sample(0.5, 1.0).unwrap(), [2.5, 0.0, 0.0]);
}

/// An expression without `query.anim_time` is read as its value: one keyframe.
#[test]
fn a_constant_expression_is_its_value() {
    let channel = channel_of("position", json!(["2 * 3", "-(1 + 1) / 4", 0]));
    assert_eq!(channel.keyframes.len(), 1);
    assert_eq!(channel.keyframes[0].post, [6.0, 0.5, 0.0]);
}

/// `math.clamp` and `math.lerp`, named in any case, read as values and over time.
#[test]
fn clamp_and_lerp() {
    let channel = channel_of(
        "position",
        json!([
            "math.clamp(5, 0, 2)",
            "Math.Lerp(2, 4, 0.25)",
            "MATH.CLAMP(-1, 0, 2)"
        ]),
    );
    assert_eq!(channel.keyframes[0].post, [2.0, -2.5, 0.0]);
    let animation = timed(1.0, json!({"b": {"scale": "math.lerp(1, 3, q.anim_time)"}}));
    let scale = &animation.holder.bones[0].1[0];
    assert_near(scale.sample(0.5, 1.0).unwrap(), [1.0; 3]);
}

/// An expression outside the subset is refused as `Molang`, quoted as written.
#[test]
fn expressions_outside_the_subset_are_refused() {
    let expressions = [
        "query.ground_speed",
        "math.pow(2, 3)",
        "math.sin(1, 2)",
        "q.anim_time > 1 ? 1 : 0",
        "variable.x = 1; return 2;",
        "2 ** 3",
    ];
    for expression in expressions {
        assert_eq!(
            read(json!({"b": {"position": [expression, 0, 0]}})),
            Err(GeoAnimationError::Molang {
                name: "a".to_owned(),
                expression: expression.to_owned(),
            }),
            "{expression}"
        );
    }
}

/// A division by zero gives a value that isn't finite, refused as `Animation`, whether the
/// expression is read as its value or over time.
#[test]
fn division_by_zero_is_refused() {
    let folded = refused(json!({"b": {"position": ["1 / 0", 0, 0]}}));
    assert!(folded.contains("\"1 / 0\""), "{folded:?}");
    let of_time = refused(json!({"b": {"position": {
        "0": ["1 / q.anim_time", 0, 0],
        "1": [0, 0, 0]
    }}}));
    assert!(
        of_time.contains("not a finite number at 0 s"),
        "{of_time:?}"
    );
}

/// The Molang parser never panics: not on 1,000 random byte strings, mostly of its own
/// characters, nor on any truncated prefix of an expression, which it refuses.
#[test]
fn molang_parser_never_panics() {
    let alphabet = b"0123456789.+-*/(), qQmMathTsincoablerpu_y";
    let mut state = 0x9E37_79B9_7F4A_7C15_u64;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    for _ in 0..1000 {
        let length = (next() % 40) as usize;
        let bytes: Vec<u8> = (0..length)
            .map(|_| {
                let roll = next();
                if roll % 4 == 0 {
                    (roll >> 8) as u8
                } else {
                    alphabet[(roll >> 8) as usize % alphabet.len()]
                }
            })
            .collect();
        let text = String::from_utf8_lossy(&bytes);
        if let Some(expression) = super::molang::parse(&text) {
            let _ = expression.eval(0.5);
        }
    }
    let expression =
        "math.clamp(Math.cos(query.anim_time * 360) * -17, -(2 / 3), math.lerp(1, 2, q.anim_time))";
    assert!(super::molang::parse(expression).is_some());
    for end in 0..expression.len() {
        let prefix = &expression[..end];
        assert!(super::molang::parse(prefix).is_none(), "{prefix:?}");
    }
}
