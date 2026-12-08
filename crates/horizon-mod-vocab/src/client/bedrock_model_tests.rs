use super::*;
use crate::wire::{Reader, WireError, Writer};
use crate::{CubeDeformation, CubeListBuilder, LayerDefinition, MeshDefinition};
use glam::{EulerRot, Mat4, Quat, Vec3};
use serde_json::json;

/// Vanilla's `HumanoidModel` head, body and right arm as a Bedrock file writes them, by hand.
const HUMANOID: &str = r#"{
  "format_version": "1.12.0",
  "minecraft:geometry": [
    {
      "description": {
        "identifier": "geometry.humanoid",
        "texture_width": 64,
        "texture_height": 64,
        "visible_bounds_width": 2,
        "visible_bounds_height": 3,
        "visible_bounds_offset": [0, 1.5, 0]
      },
      "bones": [
        {
          "name": "head",
          "pivot": [0, 24, 0],
          "cubes": [{"origin": [-4, 24, -4], "size": [8, 8, 8], "uv": [0, 0]}]
        },
        {
          "name": "body",
          "pivot": [0, 24, 0],
          "locators": {"lead": [0, 20, -2]},
          "cubes": [{"origin": [-4, 12, -2], "size": [8, 12, 4], "uv": [16, 16]}]
        },
        {
          "name": "right_arm",
          "pivot": [-5, 22, 0],
          "cubes": [{"origin": [-8, 12, -2], "size": [4, 12, 4], "uv": [40, 16]}]
        }
      ]
    }
  ]
}"#;

/// A 1.12.0 file of one 64 by 64 geometry with `bones`.
fn geo(bones: Value) -> Vec<u8> {
    serde_json::to_vec(&json!({
        "format_version": "1.12.0",
        "minecraft:geometry": [{
            "description": {"identifier": "geometry.test", "texture_width": 64, "texture_height": 64},
            "bones": bones
        }]
    }))
    .unwrap()
}

fn refused_bone(bytes: &[u8]) -> (String, String) {
    match parse_geo_model(bytes, None) {
        Err(GeoModelError::Bone { bone, reason }) => (bone, reason),
        other => panic!("expected a bone error, got {other:?}"),
    }
}

/// `base` with `extra`'s keys added.
fn with(mut base: Value, extra: Value) -> Value {
    if let (Some(base), Value::Object(extra)) = (base.as_object_mut(), extra) {
        base.extend(extra);
    }
    base
}

/// The golden test that settles positions: the file's parts are exactly the parts vanilla's
/// builders make for `HumanoidModel` (`texOffs(..).addBox(..)` at `PartPose.offset(..)`).
#[test]
fn a_humanoid_geometry_bakes_as_vanilla_builds_humanoid_model() {
    let model = parse_geo_model(HUMANOID.as_bytes(), None).unwrap();
    assert_eq!(model.identifier, "geometry.humanoid");
    assert_eq!(model.texture_size, [64, 64]);

    let mut mesh = MeshDefinition::new();
    let root = mesh.root();
    mesh.add_or_replace_child(
        root,
        "head",
        CubeListBuilder::create()
            .tex_offs(0, 0)
            .add_box([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0]),
        PartPose::offset(0.0, 0.0, 0.0),
    );
    mesh.add_or_replace_child(
        root,
        "body",
        CubeListBuilder::create()
            .tex_offs(16, 16)
            .add_box([-4.0, 0.0, -2.0], [8.0, 12.0, 4.0]),
        PartPose::offset(0.0, 0.0, 0.0),
    );
    mesh.add_or_replace_child(
        root,
        "right_arm",
        CubeListBuilder::create()
            .tex_offs(40, 16)
            .add_box([-3.0, -2.0, -2.0], [4.0, 12.0, 4.0]),
        PartPose::offset(-5.0, 2.0, 0.0),
    );
    assert_eq!(
        model.root,
        LayerDefinition::create(mesh, 64, 64).bake_root()
    );
}

/// `ModelPart.translateAndRotate` as `native_block_entity_draw.rs`'s `part_transform` builds it,
/// in texels rather than blocks.
fn part_matrix(part: &ModelPart) -> Mat4 {
    Mat4::from_translation(Vec3::new(part.x, part.y, part.z))
        * Mat4::from_quat(Quat::from_euler(
            EulerRot::ZYX,
            part.z_rot,
            part.y_rot,
            part.x_rot,
        ))
        * Mat4::from_scale(Vec3::new(part.x_scale, part.y_scale, part.z_scale))
}

/// GeckoLib's turn of a bone about its pivot, the reference for a file's rotations: its frame
/// negates the file's x (`BakedModelFactory` negates pivots and origins on x), it takes the
/// file's degrees with x and y negated, and `RenderUtils.rotateMatrixAroundBone` turns about z,
/// then y, then x. Answers in the file's frame.
fn geckolib_turn(point: Vec3, pivot: Vec3, degrees: [f32; 3]) -> Vec3 {
    let flip = Vec3::new(-1.0, 1.0, 1.0);
    let [x, y, z] = degrees.map(f32::to_radians);
    let turn = Quat::from_rotation_z(z) * Quat::from_rotation_y(-y) * Quat::from_rotation_x(-x);
    pivot + flip * (turn * (flip * (point - pivot)))
}

fn vanilla(point: Vec3) -> Vec3 {
    Vec3::new(point.x, 24.0 - point.y, point.z)
}

fn file_corners(origin: [f32; 3], size: [f32; 3]) -> Vec<Vec3> {
    (0..8u32)
        .map(|i| {
            let pick = |axis: usize| origin[axis] + size[axis] * ((i >> axis) & 1) as f32;
            Vec3::new(pick(0), pick(1), pick(2))
        })
        .collect()
}

fn world_corners(at: Mat4, part: &ModelPart) -> Vec<Vec3> {
    part.polygons
        .iter()
        .flat_map(|polygon| polygon.vertices)
        .map(|vertex| at.transform_point3(Vec3::from_array(vertex.pos)))
        .collect()
}

fn assert_same_points(actual: &[Vec3], expected: &[Vec3], case: &str) {
    for a in actual {
        assert!(
            expected.iter().any(|e| a.distance(*e) < 1e-3),
            "{case}: {a} is not one of {expected:?}"
        );
    }
    for e in expected {
        assert!(
            actual.iter().any(|a| a.distance(*e) < 1e-3),
            "{case}: {e} is missing from {actual:?}"
        );
    }
}

/// The consistency test that fixes the rotation mapping: a cube of a turned bone, and one of a
/// turned child under it, land where GeckoLib's arithmetic puts the file's cubes, through the
/// game's own part transform. One axis at a time, then all three to fix their order.
#[test]
fn bone_rotations_turn_parts_as_geckolib_turns_bones() {
    let (pivot, origin, size) = ([3.0, 20.0, -2.0], [1.0, 18.0, -5.0], [4.0, 6.0, 2.0]);
    let (child_pivot, child_origin, child_size) =
        ([2.0, 15.0, -4.0], [0.0, 12.0, -6.0], [2.0, 3.0, 3.0]);
    for (outer, inner) in [
        ([0.0; 3], [0.0; 3]),
        ([37.0, 0.0, 0.0], [0.0; 3]),
        ([0.0, 37.0, 0.0], [0.0; 3]),
        ([0.0, 0.0, 37.0], [0.0; 3]),
        ([30.0, -45.0, 60.0], [0.0; 3]),
        ([20.0, 0.0, -10.0], [-35.0, 50.0, 15.0]),
    ] {
        let file = geo(json!([
            {"name": "bone", "pivot": pivot, "rotation": outer,
             "cubes": [{"origin": origin, "size": size, "uv": [0, 0]}]},
            {"name": "child", "parent": "bone", "pivot": child_pivot, "rotation": inner,
             "cubes": [{"origin": child_origin, "size": child_size, "uv": [0, 16]}]}
        ]));
        let model = parse_geo_model(&file, None).unwrap();
        let bone = model.root.get_child("bone").unwrap();
        let child = bone.get_child("child").unwrap();
        let at_bone = part_matrix(&model.root) * part_matrix(bone);
        let at_child = at_bone * part_matrix(child);
        let case = format!("bone {outer:?}, child {inner:?}");

        let (pivot, child_pivot) = (Vec3::from_array(pivot), Vec3::from_array(child_pivot));
        let expected: Vec<Vec3> = file_corners(origin, size)
            .into_iter()
            .map(|corner| vanilla(geckolib_turn(corner, pivot, outer)))
            .collect();
        assert_same_points(&world_corners(at_bone, bone), &expected, &case);
        let expected: Vec<Vec3> = file_corners(child_origin, child_size)
            .into_iter()
            .map(|corner| {
                let turned = geckolib_turn(corner, child_pivot, inner);
                vanilla(geckolib_turn(turned, pivot, outer))
            })
            .collect();
        assert_same_points(&world_corners(at_child, child), &expected, &case);
    }
}

/// GeckoLib rounds a box's size down for its texture net; the box itself keeps its size.
#[test]
fn box_uv_nets_round_fractional_sizes_down_as_geckolib_does() {
    let file =
        geo(json!([{"name": "a", "cubes": [{"origin": [0, 0, 0], "size": [2.5, 2.5, 1.5]}]}]));
    let model = parse_geo_model(&file, None).unwrap();
    // North (index 3) from `uv` [0, 0] with a net of 2 by 2 by 1: 1 to 3 across and down.
    let north = model.root.get_child("a").unwrap().polygons[3];
    assert_eq!(north.normal, [0.0, 0.0, -1.0]);
    assert_eq!(north.vertices[0].pos, [2.5, -2.5, 0.0]);
    assert_eq!(
        north.vertices.map(|v| [v.u * 64.0, v.v * 64.0]),
        [[3.0, 1.0], [1.0, 1.0], [1.0, 3.0], [3.0, 3.0]]
    );
}

#[test]
fn a_geometry_is_picked_by_its_identifier_or_else_the_first() {
    let file = serde_json::to_vec(&json!({
        "format_version": "1.16.0",
        "minecraft:geometry": [
            {"description": {"identifier": "geometry.a", "texture_width": 16, "texture_height": 32},
             "bones": [{"name": "a"}]},
            {"description": {"identifier": "geometry.b", "texture_width": 128, "texture_height": 64},
             "bones": [{"name": "b"}]}
        ]
    }))
    .unwrap();
    let first = parse_geo_model(&file, None).unwrap();
    assert_eq!(first.identifier, "geometry.a");
    assert_eq!(first.texture_size, [16, 32]);
    assert!(first.root.get_child("a").is_some());
    let second = parse_geo_model(&file, Some("geometry.b")).unwrap();
    assert_eq!(second.texture_size, [128, 64]);
    assert!(second.root.get_child("b").is_some());
    assert_eq!(
        parse_geo_model(&file, Some("geometry.c")),
        Err(GeoModelError::NoGeometry(Some("geometry.c".to_owned())))
    );
    let empty = br#"{"format_version": "1.12.0", "minecraft:geometry": []}"#;
    assert_eq!(
        parse_geo_model(empty, None),
        Err(GeoModelError::NoGeometry(None))
    );
}

#[test]
fn only_format_1_12_0_and_later_1_x_versions_are_read() {
    let with_version = |version: Option<Value>| {
        let mut file: Value = serde_json::from_str(HUMANOID).unwrap();
        let fields = file.as_object_mut().unwrap();
        match version {
            Some(version) => fields.insert("format_version".to_owned(), version),
            None => fields.remove("format_version"),
        };
        parse_geo_model(&serde_json::to_vec(&file).unwrap(), None)
    };
    for read in ["1.12.0", "1.16.0", "1.21.90", "1.12"] {
        assert!(with_version(Some(json!(read))).is_ok(), "{read}");
    }
    for refused in ["1.8.0", "1.10.0", "2.0.0", "1.12.0.0", "one", ""] {
        assert_eq!(
            with_version(Some(json!(refused))),
            Err(GeoModelError::Version(refused.to_owned()))
        );
    }
    assert_eq!(
        with_version(Some(json!(1.12))),
        Err(GeoModelError::Version("1.12".to_owned()))
    );
    assert_eq!(
        with_version(None),
        Err(GeoModelError::Version(String::new()))
    );
    // The old layout, a geometry per top-level key, is refused by its version.
    let legacy = br#"{"format_version": "1.8.0", "geometry.humanoid": {"texturewidth": 64,
        "textureheight": 64, "bones": [{"name": "head", "pivot": [0, 24, 0]}]}}"#;
    assert_eq!(
        parse_geo_model(legacy, None),
        Err(GeoModelError::Version("1.8.0".to_owned()))
    );
}

#[test]
fn broken_files_and_numbers_are_refused_by_name() {
    let json_error =
        |bytes: &[u8]| matches!(parse_geo_model(bytes, None), Err(GeoModelError::Json(_)));
    assert!(json_error(
        br#"{"format_version": "1.12.0", "minecraft:geometry": [{"#
    ));
    // JSON has no NaN: the text itself is refused.
    assert!(json_error(
        br#"{"format_version": "1.12.0", "minecraft:geometry": [{"description": {"identifier":
        "g", "texture_width": 16, "texture_height": 16}, "bones": [{"name": "a", "pivot": [NaN, 0, 0]}]}]}"#
    ));
    assert!(json_error(&geo(
        json!([{"name": "a", "cubes": [{"origin": [0, 0], "size": [1, 1, 1]}]}])
    )));
    for (width, height) in [
        (json!(0), json!(16)),
        (json!(64.5), json!(16)),
        (json!(16), Value::Null),
    ] {
        let file = json!({"format_version": "1.12.0", "minecraft:geometry": [{"description":
            {"identifier": "g", "texture_width": width, "texture_height": height}}]});
        assert!(json_error(&serde_json::to_vec(&file).unwrap()), "{file}");
    }
    // Finite in JSON but infinite as a 32-bit float, read or summed.
    for bone in [
        json!({"name": "a", "pivot": [0, 1e39, 0]}),
        json!({"name": "a", "rotation": [-1e39, 0, 0]}),
        json!({"name": "a", "cubes": [{"origin": [0, 0, 0], "size": [1e39, 1, 1]}]}),
        json!({"name": "a", "cubes": [{"origin": [0, 0, 0], "size": [1, 1, 1], "uv": [1e39, 0]}]}),
    ] {
        assert_eq!(refused_bone(&geo(json!([bone]))).0, "a");
    }
    let summed = geo(json!([
        {"name": "a", "pivot": [3e38, 0, 0]},
        {"name": "b", "parent": "a", "pivot": [-3e38, 0, 0]}
    ]));
    assert_eq!(refused_bone(&summed).0, "b");
}

#[test]
fn bones_form_a_tree_of_unique_names() {
    let (bone, reason) = refused_bone(&geo(json!([{"name": "arm", "parent": "body"}])));
    assert_eq!(bone, "arm");
    assert!(reason.contains("body"), "{reason}");
    let looped = geo(json!([
        {"name": "body"},
        {"name": "a", "parent": "b"},
        {"name": "b", "parent": "a"}
    ]));
    assert_eq!(refused_bone(&looped).0, "a");
    assert_eq!(
        refused_bone(&geo(json!([{"name": "a", "parent": "a"}]))).0,
        "a"
    );
    let twice = geo(json!([{"name": "a"}, {"name": "b"}, {"name": "a"}]));
    assert_eq!(refused_bone(&twice).0, "a");
}

#[test]
fn a_geometry_has_at_most_256_bones_and_4096_cubes() {
    let bones = |count: usize| {
        geo(Value::Array(
            (0..count)
                .map(|i| json!({"name": format!("b{i}")}))
                .collect(),
        ))
    };
    assert_eq!(
        parse_geo_model(&bones(256), None)
            .unwrap()
            .root
            .children()
            .count(),
        256
    );
    assert_eq!(
        parse_geo_model(&bones(257), None),
        Err(GeoModelError::TooLarge {
            cubes: 0,
            bones: 257
        })
    );
    let cube = json!({"origin": [0, 0, 0], "size": [1, 1, 1]});
    let cubes = geo(json!([{"name": "a", "cubes": Value::Array(vec![cube; 4097])}]));
    assert_eq!(
        parse_geo_model(&cubes, None),
        Err(GeoModelError::TooLarge {
            cubes: 4097,
            bones: 1
        })
    );
}

/// The limit on nesting is the wire's: 8 bones deep with faces crosses it, a part one deeper
/// would not, and the reader refuses a 9th level.
#[test]
fn bones_nest_as_deep_as_a_model_part_crosses_the_mod_wire() {
    let chain = |depth: usize| {
        geo(Value::Array(
            (1..=depth)
                .map(|level| {
                    let y = 24 - level as i32;
                    let bone = json!({"name": format!("b{level}"), "pivot": [0, y, 0],
                        "cubes": [{"origin": [-1, y - 1, -1], "size": [2, 1, 2]}]});
                    match level {
                        1 => bone,
                        _ => with(bone, json!({"parent": format!("b{}", level - 1)})),
                    }
                })
                .collect(),
        ))
    };
    let model = parse_geo_model(&chain(8), None).unwrap();
    let mut out = Writer::new();
    out.put(&model.root);
    assert_eq!(out.error(), None);
    assert_eq!(
        Reader::decode::<ModelPart>(out.bytes()),
        Ok(model.root.clone())
    );
    let deeper = ModelPart::new(
        Vec::new(),
        vec![("up".to_owned(), model.root)],
        PartPose::ZERO,
    );
    let mut out = Writer::new();
    out.put(&deeper);
    assert_eq!(out.error(), Some(WireError::Depth));

    let (bone, reason) = refused_bone(&chain(9));
    assert_eq!(bone, "b9");
    assert!(reason.contains('8'), "{reason}");
}

/// The faces of bone `a`, the file's only bone, as read.
fn faces_of(bone: Value) -> Vec<ModelPolygon> {
    let model = parse_geo_model(&geo(json!([bone])), None).unwrap();
    model.root.get_child("a").unwrap().polygons.clone()
}

/// The faces `builder` bakes into on a 64 by 64 texture, as one part at the origin.
fn vanilla_faces(builder: CubeListBuilder) -> Vec<ModelPolygon> {
    let mut mesh = MeshDefinition::new();
    let root = mesh.root();
    mesh.add_or_replace_child(root, "a", builder, PartPose::ZERO);
    let baked = LayerDefinition::create(mesh, 64, 64).bake_root();
    baked.get_child("a").unwrap().polygons.clone()
}

/// A face's corners with their texture coordinates in texels of a 64 by 64 texture.
fn texels(face: &ModelPolygon) -> [([f32; 3], [f32; 2]); 4] {
    face.vertices.map(|v| (v.pos, [v.u * 64.0, v.v * 64.0]))
}

/// Each face named takes its rectangle and the others are not drawn; box UV written per face as
/// Blockbench writes it (`demonic_wife.geo.json`'s head) gives box UV's faces, mirrored or not.
#[test]
fn per_face_uv_takes_each_named_face_and_draws_no_other() {
    let only = json!({"name": "a", "cubes": [{"origin": [0, 0, 0], "size": [4, 6, 2], "uv": {
        "north": {"uv": [35, 42], "uv_size": [8, 6], "material_instance": "body"},
        "up": {"uv": [6, 14], "uv_size": [4, 2]}
    }}]});
    let faces = faces_of(only);
    assert_eq!(faces.len(), 2);
    // The file's top is vanilla's down face, at the least y of the y-down frame.
    assert_eq!(faces[0].normal, [0.0, -1.0, 0.0]);
    assert_eq!(
        texels(&faces[0]),
        [
            ([4.0, -6.0, 2.0], [10.0, 14.0]),
            ([0.0, -6.0, 2.0], [6.0, 14.0]),
            ([0.0, -6.0, 0.0], [6.0, 16.0]),
            ([4.0, -6.0, 0.0], [10.0, 16.0])
        ]
    );
    assert_eq!(faces[1].normal, [0.0, 0.0, -1.0]);
    assert_eq!(
        texels(&faces[1]),
        [
            ([4.0, -6.0, 0.0], [43.0, 42.0]),
            ([0.0, -6.0, 0.0], [35.0, 42.0]),
            ([0.0, 0.0, 0.0], [35.0, 48.0]),
            ([4.0, 0.0, 0.0], [43.0, 48.0])
        ]
    );

    let cube = |uv: Value, mirror: bool| {
        json!({"name": "a", "cubes": [
            {"origin": [-3, 26, -3], "size": [6, 6, 6], "uv": uv, "mirror": mirror}
        ]})
    };
    let per_face = json!({
        "north": {"uv": [6, 20], "uv_size": [6, 6]},
        "east": {"uv": [0, 20], "uv_size": [6, 6]},
        "south": {"uv": [18, 20], "uv_size": [6, 6]},
        "west": {"uv": [12, 20], "uv_size": [6, 6]},
        "up": {"uv": [6, 14], "uv_size": [6, 6]},
        "down": {"uv": [12, 20], "uv_size": [6, -6]}
    });
    for mirror in [false, true] {
        assert_eq!(
            faces_of(cube(per_face.clone(), mirror)),
            faces_of(cube(json!([0, 14]), mirror)),
            "mirror {mirror}"
        );
    }
}

#[test]
fn per_face_entries_without_a_rectangle_or_with_a_uv_rotation_are_refused_by_bone() {
    for (uv, expected) in [
        (json!({"north": {"uv": [0, 0]}}), "missing field `uv_size`"),
        (json!({"north": {"uv_size": [1, 1]}}), "missing field `uv`"),
        (
            json!({"down": {"uv": [0, 0], "uv_size": [1, 1], "uv_rotation": 90}}),
            "face down: uv_rotation 90",
        ),
        (json!({"north": [0, 0]}), "invalid type"),
        (json!([0, 0, 0]), "neither"),
        (json!("box"), "neither"),
    ] {
        let plain = json!({"origin": [0, 0, 0], "size": [1, 1, 1]});
        let cube = with(plain.clone(), json!({"uv": uv}));
        let (bone, reason) = refused_bone(&geo(json!([{"name": "a", "cubes": [plain, cube]}])));
        assert_eq!(bone, "a");
        assert!(
            reason.starts_with("cube 1: ") && reason.contains(expected),
            "{reason}"
        );
    }
}

/// A hat's box, the head's grown by half a texel with the head's net; a bone's `inflate` serves
/// its cubes without one, and a cube's own 0 wins over its bone's.
#[test]
fn inflate_grows_a_box_as_cube_deformation_does() {
    let cube = json!({"origin": [-4, 24, -4], "size": [8, 8, 8], "uv": [32, 0]});
    let grown = vanilla_faces(CubeListBuilder::create().tex_offs(32, 0).add_box_with(
        [-4.0, -8.0, -4.0],
        [8.0, 8.0, 8.0],
        CubeDeformation::new(0.5),
    ));
    let own = with(cube.clone(), json!({"inflate": 0.5}));
    assert_eq!(
        faces_of(json!({"name": "a", "pivot": [0, 24, 0], "cubes": [own]})),
        grown
    );
    assert_eq!(
        faces_of(json!({"name": "a", "pivot": [0, 24, 0], "inflate": 0.5, "cubes": [cube]})),
        grown
    );
    let none = with(cube, json!({"inflate": 0}));
    assert_eq!(
        faces_of(json!({"name": "a", "pivot": [0, 24, 0], "inflate": 1, "cubes": [none]})),
        vanilla_faces(
            CubeListBuilder::create()
                .tex_offs(32, 0)
                .add_box([-4.0, -8.0, -4.0], [8.0, 8.0, 8.0])
        )
    );
}

/// The left arm, a mirrored copy of the right arm's net; a bone's `mirror` serves its cubes
/// without one, a cube's own `false` wins over its bone's, and mirror and inflate combine.
#[test]
fn mirror_flips_a_box_as_cube_list_builder_mirror_does() {
    let arm = |cube: Value, bone: Value| {
        let cube = with(
            json!({"origin": [4, 12, -2], "size": [4, 12, 4], "uv": [40, 16]}),
            cube,
        );
        faces_of(with(
            json!({"name": "a", "pivot": [5, 22, 0], "cubes": [cube]}),
            bone,
        ))
    };
    let builder = || CubeListBuilder::create().tex_offs(40, 16);
    let (from, size) = ([-1.0, -2.0, -2.0], [4.0, 12.0, 4.0]);
    let mirrored = vanilla_faces(builder().mirror().add_box(from, size));
    assert_eq!(arm(json!({"mirror": true}), json!({})), mirrored);
    assert_eq!(arm(json!({}), json!({"mirror": true})), mirrored);
    assert_eq!(
        arm(json!({"mirror": false}), json!({"mirror": true})),
        vanilla_faces(builder().add_box(from, size))
    );
    assert_eq!(
        arm(json!({"mirror": true, "inflate": 0.25}), json!({})),
        vanilla_faces(
            builder()
                .mirror()
                .add_box_with(from, size, CubeDeformation::new(0.25))
        )
    );
}

type Turn = fn(Vec3) -> Vec3;

/// A quarter turn about each axis moves every corner and normal as the same turn by hand, about
/// the cube's pivot, its texture unchanged; without a pivot the box turns about its centre.
#[test]
fn a_cube_turned_90_degrees_about_its_pivot_is_the_cube_turned_by_hand() {
    let plain = json!({"origin": [1, 2, 3], "size": [4, 5, 6], "uv": [0, 0]});
    let still = faces_of(json!({"name": "a", "cubes": [plain.clone()]}));
    // The file's pivot [2, 4, 1] in the bone's frame, its pivot at the origin.
    let pivot = Vec3::new(2.0, -4.0, 1.0);
    for (rotation, by_hand) in [
        (
            [90.0, 0.0, 0.0],
            (|p: Vec3| Vec3::new(p.x, -p.z, p.y)) as Turn,
        ),
        (
            [0.0, 90.0, 0.0],
            (|p: Vec3| Vec3::new(p.z, p.y, -p.x)) as Turn,
        ),
        (
            [0.0, 0.0, 90.0],
            (|p: Vec3| Vec3::new(-p.y, p.x, p.z)) as Turn,
        ),
    ] {
        let cube = with(
            plain.clone(),
            json!({"rotation": rotation, "pivot": [2, 4, 1]}),
        );
        let turned = faces_of(json!({"name": "a", "cubes": [cube]}));
        assert_eq!(turned.len(), 6);
        for (turned, still) in turned.iter().zip(&still) {
            let normal = by_hand(Vec3::from_array(still.normal));
            assert!(
                Vec3::from_array(turned.normal).abs_diff_eq(normal, 1e-6),
                "{rotation:?}: {turned:?}"
            );
            for (turned, still) in turned.vertices.iter().zip(&still.vertices) {
                let expected = pivot + by_hand(Vec3::from_array(still.pos) - pivot);
                assert!(
                    Vec3::from_array(turned.pos).abs_diff_eq(expected, 1e-5),
                    "{rotation:?}: {turned:?} is not at {expected}"
                );
                assert_eq!((turned.u, turned.v), (still.u, still.v));
            }
        }
    }
    let centre = |faces: &[ModelPolygon]| {
        let points = faces.iter().flat_map(|face| face.vertices);
        points.map(|v| Vec3::from_array(v.pos)).sum::<Vec3>() / 24.0
    };
    let turned = with(plain, json!({"rotation": [30, 60, 0]}));
    let turned = faces_of(json!({"name": "a", "cubes": [turned]}));
    assert!(centre(&turned).abs_diff_eq(centre(&still), 1e-5));
}

/// A turned cube in a turned bone lands where GeckoLib's arithmetic puts it: the cube's turn
/// about its pivot, then the bone's, with one mapping for both. One axis at a time, then all
/// three to fix their order.
#[test]
fn cube_rotations_turn_about_their_pivot_as_geckolib_turns_cubes() {
    let (pivot, rotation) = ([3.0, 20.0, -2.0], [20.0, 0.0, -10.0]);
    let (origin, size, cube_pivot) = ([1.0, 18.0, -5.0], [4.0, 6.0, 2.0], [2.0, 21.0, -4.0]);
    for cube_rotation in [
        [37.0, 0.0, 0.0],
        [0.0, 37.0, 0.0],
        [0.0, 0.0, 37.0],
        [30.0, -45.0, 60.0],
    ] {
        let file = geo(
            json!([{"name": "a", "pivot": pivot, "rotation": rotation, "cubes": [
                {"origin": origin, "size": size, "pivot": cube_pivot, "rotation": cube_rotation}
            ]}]),
        );
        let model = parse_geo_model(&file, None).unwrap();
        let bone = model.root.get_child("a").unwrap();
        let expected: Vec<Vec3> = file_corners(origin, size)
            .into_iter()
            .map(|corner| {
                let turned = geckolib_turn(corner, Vec3::from_array(cube_pivot), cube_rotation);
                vanilla(geckolib_turn(turned, Vec3::from_array(pivot), rotation))
            })
            .collect();
        let at = part_matrix(&model.root) * part_matrix(bone);
        let case = format!("cube {cube_rotation:?}");
        assert_same_points(&world_corners(at, bone), &expected, &case);
    }
}

#[test]
fn a_45_degree_turn_keeps_normals_unit_length_square_to_their_faces_and_outward() {
    let cube = json!({"origin": [0, 0, 0], "size": [3, 4, 5], "rotation": [45, 45, 45],
        "pivot": [1, 1, 1]});
    let faces = faces_of(json!({"name": "a", "cubes": [cube]}));
    let points = |face: &ModelPolygon| face.vertices.map(|v| Vec3::from_array(v.pos));
    let centre = faces.iter().flat_map(points).sum::<Vec3>() / 24.0;
    for face in &faces {
        let normal = Vec3::from_array(face.normal);
        let [a, b, c, d] = points(face);
        assert!((normal.length() - 1.0).abs() < 1e-6, "{normal}");
        assert!(normal.dot(b - a).abs() < 1e-5 && normal.dot(c - b).abs() < 1e-5);
        assert!(normal.dot((a + b + c + d) / 4.0 - centre) > 0.0, "{normal}");
    }
}

/// Coordinates past the texture's edge are read as written, neither clamped nor wrapped.
#[test]
fn face_uvs_past_the_texture_are_kept_as_written() {
    let faces = faces_of(json!({"name": "a", "cubes": [
        {"origin": [0, 0, 0], "size": [8, 6, 2],
         "uv": {"north": {"uv": [60, -4], "uv_size": [8, 6]}}},
        {"origin": [-4, 6.5, -6], "size": [9, 0, 18], "uv": [-18, 25]}
    ]}));
    assert_eq!(faces.len(), 7);
    assert_eq!(
        texels(&faces[0]).map(|(_, uv)| uv),
        [[68.0, -4.0], [60.0, -4.0], [60.0, 2.0], [68.0, 2.0]]
    );
    // Box UV's west strip from u = -18, left of the texture.
    assert_eq!(texels(&faces[3])[1].1, [-18.0, 43.0]);
}

/// Finite in JSON but out of range for a 32-bit float once read or turned.
#[test]
fn out_of_range_cube_numbers_are_refused_by_bone() {
    for extra in [
        json!({"rotation": [1e39, 0, 0]}),
        json!({"rotation": [0, 10, 0], "pivot": [1e39, 0, 0]}),
        json!({"inflate": -1e39}),
        json!({"uv": {"up": {"uv": [0, 0], "uv_size": [1e39, 1]}}}),
    ] {
        let cube = with(json!({"origin": [0, 0, 0], "size": [1, 1, 1]}), extra);
        let (bone, reason) = refused_bone(&geo(json!([{"name": "a", "cubes": [cube]}])));
        assert_eq!(bone, "a");
        assert!(reason.contains("out of range"), "{reason}");
    }
}

/// Records the pose the calls build, as the game's draw does (`native_block_entity_draw.rs`).
#[derive(Default)]
struct PoseRecorder {
    pose: Mat4,
    calls: usize,
}

impl BlockEntityDrawContext for PoseRecorder {
    fn translate(&mut self, by: [f32; 3]) {
        self.calls += 1;
        self.pose *= Mat4::from_translation(Vec3::from_array(by));
    }
    fn rotate_about(&mut self, axis: [f32; 3], degrees: f32, pivot: [f32; 3]) {
        self.calls += 1;
        let (axis, pivot) = (Vec3::from_array(axis).normalize(), Vec3::from_array(pivot));
        self.pose *= Mat4::from_translation(pivot)
            * Mat4::from_quat(Quat::from_axis_angle(axis, degrees.to_radians()))
            * Mat4::from_translation(-pivot);
    }
    fn scale(&mut self, by: [f32; 3]) {
        self.calls += 1;
        self.pose *= Mat4::from_scale(Vec3::from_array(by));
    }
}

/// `part_transform` itself, in blocks.
fn block_matrix(part: &ModelPart) -> Mat4 {
    Mat4::from_translation(Vec3::new(part.x, part.y, part.z) / 16.0)
        * Mat4::from_quat(Quat::from_euler(
            EulerRot::ZYX,
            part.z_rot,
            part.y_rot,
            part.x_rot,
        ))
        * Mat4::from_scale(Vec3::new(part.x_scale, part.y_scale, part.z_scale))
}

/// The pose `move_to_bone` leaves is `part_transform` composed from the posed root down to the
/// bone; a bone named `root` is the file's bone; a missing bone leaves the draw untouched.
#[test]
fn move_to_bone_replays_part_transforms_from_the_root_to_the_bone() {
    let file = geo(json!([
        {"name": "root"},
        {"name": "body", "parent": "root", "pivot": [0, 24, 0], "rotation": [10, 0, 0]},
        {"name": "right_arm", "parent": "body", "pivot": [-5, 22, 0], "rotation": [0, 0, 15],
         "cubes": [{"origin": [-8, 12, -2], "size": [4, 12, 4]}]},
        {"name": "right_hand", "parent": "right_arm", "pivot": [-6, 12, 0]}
    ]));
    let model = parse_geo_model(&file, None).unwrap();
    let mut posed = model.root.clone();
    posed.y_rot = 0.4;
    let root_bone = posed.get_child_mut("root").unwrap();
    let body = root_bone.get_child_mut("body").unwrap();
    body.offset_rotation([0.0, 0.3, 0.0]);
    let arm = body.get_child_mut("right_arm").unwrap();
    arm.offset_rotation([-0.7, 0.0, 0.2]);
    arm.offset_scale([0.5, 0.25, 0.0]);

    let chain = |names: &[&str]| {
        let mut part = &posed;
        let mut at = block_matrix(part);
        for name in names {
            part = part.get_child(name).unwrap();
            at *= block_matrix(part);
        }
        at
    };
    let paths: [&[&str]; 3] = [
        &["root", "body", "right_arm", "right_hand"],
        &["root", "body"],
        &["root"],
    ];
    for names in paths {
        let mut draw = PoseRecorder::default();
        let bone = *names.last().unwrap();
        assert!(model.move_to_bone(&posed, bone, &mut draw), "{bone}");
        let expected = chain(names);
        assert!(
            draw.pose.abs_diff_eq(expected, 1e-5),
            "{bone}: {} is not {expected}",
            draw.pose
        );
    }

    let mut draw = PoseRecorder::default();
    assert!(!model.move_to_bone(&posed, "tail", &mut draw));
    let bare = ModelPart::new(Vec::new(), Vec::new(), PartPose::ZERO);
    assert!(!model.move_to_bone(&bare, "right_hand", &mut draw));
    assert_eq!((draw.calls, draw.pose), (0, Mat4::IDENTITY));
}

#[test]
fn every_truncated_prefix_of_a_file_is_an_error() {
    let full = HUMANOID.trim_end().as_bytes();
    for end in 0..full.len() {
        assert!(parse_geo_model(&full[..end], None).is_err(), "{end} bytes");
    }
}

/// Every cube feature this reader takes, by hand: box and per-face UV, inflate and mirror of a
/// cube and of a bone, and cubes turned about a pivot and about their centre.
const EVERY_FEATURE: &str = r#"{
  "format_version": "1.12.0",
  "minecraft:geometry": [{
    "description": {"identifier": "geometry.features", "texture_width": 64, "texture_height": 64},
    "bones": [
      {"name": "body", "pivot": [0, 24, 0], "inflate": 0.25, "cubes": [
        {"origin": [-4, 12, -2], "size": [8, 12, 4], "uv": [16, 16]},
        {"origin": [-3, 26, -3], "size": [6, 6, 6], "inflate": 0, "uv": {
          "north": {"uv": [35, 42], "uv_size": [8, 6], "material_instance": "face"},
          "east": {"uv": [0, 20], "uv_size": [6, 6]},
          "up": {"uv": [6, 14], "uv_size": [6, 6]},
          "down": {"uv": [12, 20], "uv_size": [6, -6], "uv_rotation": 0}
        }}
      ]},
      {"name": "left_arm", "parent": "body", "pivot": [5, 22, 0], "mirror": true, "cubes": [
        {"origin": [4, 12, -2], "size": [4, 12, 4], "uv": [40, 16]},
        {"origin": [4, 20, -3], "size": [5, 7, 0], "pivot": [4, 21, 0], "rotation": [0, -25, 0],
         "uv": [34, 43], "mirror": false},
        {"origin": [5, 10, -1], "size": [2, 2, 2], "rotation": [45, 0, 30], "inflate": 0.5}
      ]}
    ]
  }]
}"#;

#[test]
fn every_truncated_prefix_of_a_file_with_every_cube_feature_is_an_error() {
    let full = EVERY_FEATURE.trim_end().as_bytes();
    let model = parse_geo_model(full, None).unwrap();
    let body = model.root.get_child("body").unwrap();
    assert_eq!(body.polygons.len(), 6 + 4);
    assert_eq!(body.get_child("left_arm").unwrap().polygons.len(), 18);
    for end in 0..full.len() {
        assert!(parse_geo_model(&full[..end], None).is_err(), "{end} bytes");
    }
}
