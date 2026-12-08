//! Bedrock and GeckoLib entity geometry (`*.geo.json`, `format_version` 1.12.0 or a later 1.x)
//! read into a [`ModelPart`] tree in vanilla's model frame, which
//! `BlockEntityDrawContext::model_part` draws as it draws a baked `LayerDefinition`. This is what
//! GeckoLib's `BakedModelFactory` does for its own renderer; here the result is an ordinary part
//! tree, posed each frame and animated as vanilla's models are.
//!
//! # Frames
//!
//! A file's coordinates are texels with +y up and the feet at y = 0. Vanilla's model frame is in
//! texels with +y down and the feet at y = 24. Both put the front towards -z and share x and z, so
//! the file's point (x, y, z) is (x, 24 - y, z) in vanilla's frame. Read with that:
//!
//! - A bone becomes a part of its name, under its `parent`'s part or, without one, under
//!   [`GeoModel::root`], in file order. Its [`PartPose`] puts it at its `pivot`, measured from
//!   its parent's pivot (from the root's origin for a bone without a parent), so it turns about
//!   its pivot as the file's bone does. A missing `pivot` or `rotation` is zero.
//! - A cube from `origin` to `origin + size` becomes a box measured from its bone's pivot: x from
//!   `origin.x - pivot.x`, y from `pivot.y - origin.y - size.y` (the cube's top in the file is its
//!   least y in vanilla's frame), z from `origin.z - pivot.z`, with the same size.
//! - Box UV (`"uv": [u, v]`, or no `uv` for `[0, 0]`) lays the six faces out on the texture as
//!   `CubeListBuilder` lays them from `tex_offs(u, v)`. The net's strips are the cube's size
//!   rounded down to whole texels, as GeckoLib lays box UV out, so a fractional cube keeps a
//!   whole-texel net.
//! - Per-face UV (`"uv": {"north": {"uv": [u, v], "uv_size": [w, h]}, ...}`) gives each face it
//!   names the texture's rectangle from (u, v) to (u + w, v + h), a negative size running back,
//!   its corners taking that rectangle as a box-UV face takes its strip; a face it does not name
//!   is not drawn. Faces are named as Blockbench names them: `north` and `south` are vanilla's
//!   north and south faces (least and greatest z), `east` is the face at the least x (vanilla's
//!   west face, the strip box UV lays first), `west` the one at the greatest x, `up` the file's
//!   top (vanilla's down face, at the least y of its y-down frame) and `down` its bottom. Box UV
//!   written out per face as Blockbench writes it (`east` at `[u, v + d]` of `[d, h]`, `north` at
//!   `[u + d, v + d]` of `[w, h]`, `west` at `[u + d + w, v + d]`, `south` at
//!   `[u + 2d + w, v + d]`, `up` at `[u + d, v]` of `[w, d]`, `down` at `[u + d + w, v + d]` of
//!   `[w, -d]`) gives the same faces as box UV.
//! - `inflate`, the cube's or else its bone's, grows the box by that many texels on every side, as
//!   `CubeDeformation` does; its faces keep the texture rectangles of the cube's own size.
//! - `mirror`, the cube's or else its bone's, mirrors the box as `CubeListBuilder::mirror` does:
//!   its least and greatest x swap, each face's corners run the other way and its normal's x is
//!   negated, so the texture reads right to left. A per-face cube is mirrored the same way.
//! - A cube's own `rotation` turns its eight corners and its faces' normals about its `pivot`
//!   (measured as a bone's pivot is; the box's centre when it has none), with the mapping of a
//!   bone's rotation, before its faces are built.
//! - A bone's `rotation` in degrees becomes the part's rotation in radians, signs unchanged.
//!
//! Texture coordinates are the file's texels over the texture's size, as written: a face past the
//! texture's edge (`"uv": [-18, 25]`, or 60 + 8 across a texture 64 wide) is read, neither clamped
//! nor wrapped. `model_part` maps them linearly into the sprite it draws with, so such a face
//! shows what lies past that sprite's edge, not a wrapped copy of it.
//!
//! # Rotations
//!
//! A [`PartPose`] turns about z, then y, then x: x first on the point, `Rz(z)·Ry(y)·Rx(x)`. A
//! file's rotation is taken to turn in the same order, as GeckoLib applies it
//! (`RenderUtils.rotateMatrixAroundBone`) and Blockbench writes it. GeckoLib's own frame negates
//! the file's x, and it negates the x and y angles; in the file's frame its turn is therefore
//! `Rz(-z)·Ry(y)·Rx(-x)`, and in vanilla's frame, which negates the file's y, it is
//! `Rz(z)·Ry(y)·Rx(x)`: a `PartPose` with the same angles. That order and those signs come from
//! GeckoLib and Blockbench, not from Mojang's Bedrock renderer. This module's tests hold them to
//! GeckoLib's arithmetic, for bones and for cubes alike; an asymmetric model checked in game
//! settles them. Animations convert their rotation keyframes with the same mapping.
//!
//! # Refused and ignored
//!
//! A per-face entry without `uv` or `uv_size`, or with a `uv_rotation` other than 0, is refused,
//! naming its bone. `material_instance`, `locators`, `poly_mesh`, `texture_meshes`, `binding` and
//! the visible bounds are ignored. A geometry has at most 256 bones and 4,096 cubes, and its bones
//! nest at most 8 deep (a bone without a parent is 1 deep): a part 9 deep with faces is past the
//! 32 nested JSON containers a [`ModelPart`] crosses the mod wire with, so a wasm mod could not
//! draw it.
//!
//! # Usage
//!
//! ```rust,ignore
//! use mod_api::{EquipmentSlot, GeoModel, Identifier, ItemDisplayContext, PackType};
//! use mod_api::parse_geo_model;
//!
//! // Once, in `client_setup`: read and convert the file, and keep the model.
//! let id = Identifier::parse("mymod:geckolib/models/entity/foliot.geo.json").unwrap();
//! let bytes = host.resource(PackType::ClientResources, &id).unwrap_or_default();
//! let mut foliot: GeoModel = parse_geo_model(&bytes, None)?;
//!
//! // Each frame, in the mob's submit hook: pose the parts as `setupAnim` does, then draw them in
//! // the model's frame, as `LivingEntityRenderer` does.
//! foliot.root.reset_all_poses();
//! if let Some(head) = foliot.root.get_child_mut("head") {
//!     head.y_rot = head_yaw.to_radians();
//! }
//! draw.scale([1.0, -1.0, -1.0]);
//! draw.translate([0.0, -1.501, 0.0]);
//! draw.model_part(&foliot.root, "mymod:entity/foliot", 0xFFFFFF);
//!
//! // Its held item, on the bone the file holds it with, as `ItemInHandLayer` puts it in a hand.
//! draw.push();
//! if foliot.move_to_bone(&foliot.root, "right_hand", draw) {
//!     draw.equipment(EquipmentSlot::MainHand, ItemDisplayContext::ThirdPersonRightHand);
//! }
//! draw.pop();
//! ```

use crate::{BlockEntityDrawContext, ModelPart, ModelPolygon, ModelVertex, PartPose};
use glam::{EulerRot, Quat, Vec3};
use horizon_core::geometry::Direction;
use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[cfg(test)]
#[path = "bedrock_model_tests.rs"]
mod tests;

/// The most bones one geometry has.
const MAX_BONES: usize = 256;
/// The most cubes one geometry has, all its bones together.
const MAX_CUBES: usize = 4096;
/// How deep bones nest, a bone without a parent being 1 deep. A part `d` deep with faces is
/// `3 * d + 6` nested JSON containers on the mod wire, which carries 32 (`wire::MAX_DEPTH`).
const MAX_DEPTH: usize = 8;

/// A box's faces in `ModelPart.Cube`'s order (down, up, west, north, east, south), each with
/// its corners among the box's eight.
const FACES: [(Direction, [usize; 4]); 6] = [
    (Direction::Down, [5, 4, 0, 1]),
    (Direction::Up, [2, 3, 7, 6]),
    (Direction::West, [0, 4, 7, 3]),
    (Direction::North, [1, 0, 3, 2]),
    (Direction::East, [5, 1, 2, 6]),
    (Direction::South, [4, 5, 6, 7]),
];

/// What a cube's `uv` is when it is neither shape.
const BAD_UV: &str = "uv is neither [u, v] nor one entry per face";

/// Each face's rectangle on the texture in texels, `[u0, v0, u1, v1]` as `ModelPart.Polygon`
/// takes it, in [`FACES`]' order; a face without one is not drawn.
type Regions = [Option<[f32; 4]>; 6];

/// A `*.geo.json` geometry, read by [`parse_geo_model`]. Draw [`GeoModel::root`] with
/// `BlockEntityDrawContext::model_part` in the model's frame; pose its parts each frame first.
#[derive(Clone, Debug, PartialEq)]
#[non_exhaustive]
// no wire: a mod reads and keeps it; its root crosses as a `ModelPart` when drawn.
pub struct GeoModel {
    /// Its `description.identifier` (`geometry.foliot`).
    pub identifier: String,
    /// Its texture's width and height in texels (`texture_width`, `texture_height`), which its
    /// faces' texture coordinates are fractions of.
    pub texture_size: [u32; 2],
    /// A part with no faces at the model's origin, whose children are the bones without a
    /// parent, each with the bones under it, by name.
    pub root: ModelPart,
}

impl GeoModel {
    /// Replays `ModelPart.translateAndRotate` on `draw`, with `translate`, `rotate_about` and
    /// `scale`, for each part from the root down to the bone named `bone`, so that what is drawn
    /// next sits on that bone, as `HumanoidModel.translateToHand` puts an item in a hand. The
    /// bone is found among this model's bones as `AnimationHolder::bake` finds bones (a bone
    /// named `root` is that bone, not [`GeoModel::root`]); the transforms are those of the same
    /// parts in `posed`, this model's root or a copy of it posed for the frame. Push the pose
    /// first and pop it after the item. False when the model has no such bone or `posed` lacks
    /// a part on the way to it; `draw` is then untouched.
    pub fn move_to_bone(
        &self,
        posed: &ModelPart,
        bone: &str,
        draw: &mut dyn BlockEntityDrawContext,
    ) -> bool {
        let Some(names) = bone_names(&self.root, bone) else {
            return false;
        };
        let mut part = posed;
        let mut parts = vec![part];
        for name in names {
            let Some(child) = part.get_child(name) else {
                return false;
            };
            part = child;
            parts.push(part);
        }
        for part in parts {
            translate_and_rotate(part, draw);
        }
        true
    }
}

/// The names of the parts from one of `part`'s children down to the part named `name`, looked
/// for as `ModelPart::descendant_path` looks (each part's children before their own children),
/// but never `part` itself.
fn bone_names<'a>(part: &'a ModelPart, name: &str) -> Option<Vec<&'a str>> {
    if let Some((found, _)) = part.children().find(|(child, _)| *child == name) {
        return Some(vec![found]);
    }
    part.children().find_map(|(child_name, child)| {
        let mut names = bone_names(child, name)?;
        names.insert(0, child_name);
        Some(names)
    })
}

/// `ModelPart.translateAndRotate` as draw calls: the game's `part_transform`, which `model_part`
/// applies before a part's faces, in blocks.
fn translate_and_rotate(part: &ModelPart, draw: &mut dyn BlockEntityDrawContext) {
    if [part.x, part.y, part.z] != [0.0; 3] {
        draw.translate([part.x / 16.0, part.y / 16.0, part.z / 16.0]);
    }
    let turns = [
        ([0.0, 0.0, 1.0], part.z_rot),
        ([0.0, 1.0, 0.0], part.y_rot),
        ([1.0, 0.0, 0.0], part.x_rot),
    ];
    for (axis, angle) in turns {
        if angle != 0.0 {
            draw.rotate_about(axis, angle.to_degrees(), [0.0; 3]);
        }
    }
    let scale = [part.x_scale, part.y_scale, part.z_scale];
    if scale != [1.0; 3] {
        draw.scale(scale);
    }
}

/// Why [`parse_geo_model`] can't read a geometry.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: `parse_geo_model` returns it to the mod that reads the file.
pub enum GeoModelError {
    /// Not JSON, or not the shape of a geometry file: a missing or mistyped field, a vector of
    /// the wrong length, or a texture size that isn't a whole number from 1.
    Json(String),
    /// Its `format_version` (empty when missing or not a string) is not 1.12.0 or a later 1.x.
    Version(String),
    /// It has no geometry of the identifier asked for (`Some`), or none at all (`None`).
    NoGeometry(Option<String>),
    /// A bone, or one of its cubes, can't be read.
    Bone {
        /// The bone's name.
        bone: String,
        /// What is wrong with it.
        reason: String,
    },
    /// The geometry has more than 256 bones or 4,096 cubes.
    TooLarge {
        /// Its cubes, all bones together.
        cubes: usize,
        /// Its bones.
        bones: usize,
    },
}

impl std::fmt::Display for GeoModelError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(error) => write!(f, "not a geometry file: {error}"),
            Self::Version(version) => write!(
                f,
                "format_version {version:?} is not 1.12.0 or a later 1.x version"
            ),
            Self::NoGeometry(Some(id)) => write!(f, "the file has no geometry {id:?}"),
            Self::NoGeometry(None) => write!(f, "the file has no geometry"),
            Self::Bone { bone, reason } => write!(f, "bone {bone:?}: {reason}"),
            Self::TooLarge { cubes, bones } => write!(
                f,
                "{bones} bones and {cubes} cubes: a geometry has at most {MAX_BONES} bones and \
                 {MAX_CUBES} cubes"
            ),
        }
    }
}

impl std::error::Error for GeoModelError {}

/// Reads the geometry `geometry` names (`minecraft:geometry[].description.identifier`; `None`
/// takes the file's first) from a `*.geo.json` file's bytes, as the module's documentation
/// describes. Pure and the same in a native and a wasm mod: read the file once and keep the
/// result, not each frame.
pub fn parse_geo_model(bytes: &[u8], geometry: Option<&str>) -> Result<GeoModel, GeoModelError> {
    let json = |error: serde_json::Error| GeoModelError::Json(error.to_string());
    let file: Value = serde_json::from_slice(bytes).map_err(json)?;
    check_version(file.get("format_version"))?;
    let file: FileJson = serde_json::from_value(file).map_err(json)?;
    let Some(GeometryJson { description, bones }) = file
        .geometry
        .into_iter()
        .find(|found| geometry.is_none_or(|id| found.description.identifier == id))
    else {
        return Err(GeoModelError::NoGeometry(geometry.map(str::to_owned)));
    };
    let (Some(width), Some(height)) = (
        texture_side(description.texture_width),
        texture_side(description.texture_height),
    ) else {
        return Err(GeoModelError::Json(format!(
            "geometry {:?}: texture_width and texture_height must be whole numbers from 1",
            description.identifier
        )));
    };
    let cubes = bones.iter().map(|bone| bone.cubes.len()).sum::<usize>();
    if bones.len() > MAX_BONES || cubes > MAX_CUBES {
        return Err(GeoModelError::TooLarge {
            cubes,
            bones: bones.len(),
        });
    }
    let (roots, children) = bone_tree(&bones)?;
    let texture = [width as f32, height as f32];
    let parts = roots
        .into_iter()
        .map(|bone| bone_part(&bones, &children, bone, [0.0; 3], texture))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(GeoModel {
        identifier: description.identifier,
        texture_size: [width, height],
        root: ModelPart::new(Vec::new(), parts, PartPose::ZERO),
    })
}

/// The one mapping from a Bedrock rotation in degrees, `[x, y, z]` as a bone, a cube or an
/// animation keyframe writes it, to a [`PartPose`]'s `x_rot`, `y_rot` and `z_rot` in radians:
/// the same angles, as the module's "Rotations" explains.
pub(crate) fn bedrock_rotation(degrees: [f32; 3]) -> [f32; 3] {
    degrees.map(f32::to_radians)
}

/// A point of the file in vanilla's model frame: y down from 24 texels up.
fn vanilla_point([x, y, z]: [f32; 3]) -> [f32; 3] {
    [x, 24.0 - y, z]
}

/// `format_version` must be a string `1.<minor>` or `1.<minor>.<patch>` with a minor of 12 or
/// more.
fn check_version(version: Option<&Value>) -> Result<(), GeoModelError> {
    let Some(Value::String(text)) = version else {
        let found = version.map(Value::to_string).unwrap_or_default();
        return Err(GeoModelError::Version(found));
    };
    let numbers: Option<Vec<u32>> = text.split('.').map(|n| n.parse().ok()).collect();
    if matches!(numbers.as_deref(), Some([1, minor] | [1, minor, _]) if *minor >= 12) {
        Ok(())
    } else {
        Err(GeoModelError::Version(text.clone()))
    }
}

/// A texture side, a whole number of texels from 1.
fn texture_side(side: Option<f64>) -> Option<u32> {
    side.filter(|side| side.fract() == 0.0 && (1.0..=f64::from(u32::MAX)).contains(side))
        .map(|side| side as u32)
}

fn bone_error(bone: &str, reason: impl Into<String>) -> GeoModelError {
    GeoModelError::Bone {
        bone: bone.to_owned(),
        reason: reason.into(),
    }
}

/// The bones without a parent and each bone's children, both in file order, once every name is
/// unique, every parent is a bone, no parents loop and no bone is deeper than [`MAX_DEPTH`].
fn bone_tree(bones: &[BoneJson]) -> Result<(Vec<usize>, Vec<Vec<usize>>), GeoModelError> {
    let mut by_name = BTreeMap::new();
    for (at, bone) in bones.iter().enumerate() {
        if by_name.insert(bone.name.as_str(), at).is_some() {
            return Err(bone_error(&bone.name, "another bone has the same name"));
        }
    }
    let mut roots = Vec::new();
    let mut children = vec![Vec::new(); bones.len()];
    for (at, bone) in bones.iter().enumerate() {
        match bone.parent.as_deref() {
            None => roots.push(at),
            Some(parent) => match by_name.get(parent) {
                Some(&index) => children[index].push(at),
                None => {
                    return Err(bone_error(
                        &bone.name,
                        format!("its parent {parent:?} is not a bone of this geometry"),
                    ));
                }
            },
        }
    }
    // Each bone has one parent, so walking down from the roots meets each bone at most once; a
    // bone never met hangs from a loop of parents.
    let mut depth = vec![0; bones.len()];
    let mut pending: Vec<(usize, usize)> = roots.iter().map(|&root| (root, 1)).collect();
    while let Some((at, level)) = pending.pop() {
        if level > MAX_DEPTH {
            return Err(bone_error(
                &bones[at].name,
                format!(
                    "nested more than {MAX_DEPTH} bones deep, past what a model part crosses \
                     the mod wire with"
                ),
            ));
        }
        depth[at] = level;
        pending.extend(children[at].iter().map(|&child| (child, level + 1)));
    }
    if let Some(at) = depth.iter().position(|&level| level == 0) {
        return Err(bone_error(&bones[at].name, "its parents form a loop"));
    }
    Ok((roots, children))
}

/// Bone `at` and the bones under it as a part named after it, posed from `parent_pivot`, its
/// parent's pivot in vanilla's frame (the origin for a bone without a parent).
fn bone_part(
    bones: &[BoneJson],
    children: &[Vec<usize>],
    at: usize,
    parent_pivot: [f32; 3],
    texture: [f32; 2],
) -> Result<(String, ModelPart), GeoModelError> {
    let bone = &bones[at];
    let mut polygons = Vec::with_capacity(bone.cubes.len() * 6);
    for (index, cube) in bone.cubes.iter().enumerate() {
        cube_polygons(bone, index, cube, texture, &mut polygons)?;
    }
    let pivot = vanilla_point(bone.pivot);
    let [x_rot, y_rot, z_rot] = bedrock_rotation(bone.rotation);
    let pose = PartPose::offset_and_rotation(
        pivot[0] - parent_pivot[0],
        pivot[1] - parent_pivot[1],
        pivot[2] - parent_pivot[2],
        x_rot,
        y_rot,
        z_rot,
    );
    let pose_finite = [pose.x, pose.y, pose.z, pose.x_rot, pose.y_rot, pose.z_rot]
        .iter()
        .all(|value| value.is_finite());
    let faces_finite = polygons
        .iter()
        .flat_map(|polygon| polygon.vertices)
        .all(|vertex| {
            vertex.pos.iter().all(|value| value.is_finite())
                && vertex.u.is_finite()
                && vertex.v.is_finite()
        });
    if !(pose_finite && faces_finite) {
        return Err(bone_error(
            &bone.name,
            "a number or a sum of its numbers is out of range for a 32-bit float",
        ));
    }
    let parts = children[at]
        .iter()
        .map(|&child| bone_part(bones, children, child, pivot, texture))
        .collect::<Result<Vec<_>, _>>()?;
    Ok((bone.name.clone(), ModelPart::new(polygons, parts, pose)))
}

/// Cube `index` of `bone` as its faces in the bone's part, added to `out`, built as
/// `ModelPart.Cube`'s constructor builds them: grown, mirrored, then turned.
fn cube_polygons(
    bone: &BoneJson,
    index: usize,
    cube: &CubeJson,
    texture: [f32; 2],
    out: &mut Vec<ModelPolygon>,
) -> Result<(), GeoModelError> {
    let regions = uv_regions(cube)
        .map_err(|reason| bone_error(&bone.name, format!("cube {index}: {reason}")))?;
    let size = cube.size;
    let from = [
        cube.origin[0] - bone.pivot[0],
        bone.pivot[1] - cube.origin[1] - size[1],
        cube.origin[2] - bone.pivot[2],
    ];
    let grow = cube.inflate.unwrap_or(bone.inflate);
    let [mut x0, y0, z0] = from.map(|start| start - grow);
    let [mut x1, y1, z1] = [0, 1, 2].map(|axis| from[axis] + size[axis] + grow);
    let mirror = cube.mirror.unwrap_or(bone.mirror);
    if mirror {
        std::mem::swap(&mut x0, &mut x1);
    }
    // The constructor's eight vertices, v7 v v1 v2 v3 v4 v5 v6.
    let mut corner = [
        [x0, y0, z0],
        [x1, y0, z0],
        [x1, y1, z0],
        [x0, y1, z0],
        [x0, y0, z1],
        [x1, y0, z1],
        [x1, y1, z1],
        [x0, y1, z1],
    ];
    // Its own rotation, about its pivot in the bone's frame, or else its centre.
    let turn = (cube.rotation != [0.0; 3]).then(|| {
        let pivot = match cube.pivot {
            Some([x, y, z]) => Vec3::new(x - bone.pivot[0], bone.pivot[1] - y, z - bone.pivot[2]),
            None => Vec3::from_array(from) + Vec3::from_array(size) / 2.0,
        };
        let [x_rot, y_rot, z_rot] = bedrock_rotation(cube.rotation);
        (Quat::from_euler(EulerRot::ZYX, z_rot, y_rot, x_rot), pivot)
    });
    if let Some((turn, pivot)) = turn {
        for point in &mut corner {
            *point = (pivot + turn * (Vec3::from_array(*point) - pivot)).to_array();
        }
    }
    for ((direction, corners), region) in FACES.into_iter().zip(regions) {
        let Some([ua, va, ub, vb]) = region else {
            continue;
        };
        // `Polygon`'s remap: right top, left top, left bottom, right bottom.
        let uv = [(ub, va), (ua, va), (ua, vb), (ub, vb)];
        let mut vertices = std::array::from_fn(|k| {
            ModelVertex::new(
                corner[corners[k]],
                uv[k].0 / texture[0],
                uv[k].1 / texture[1],
            )
        });
        let [nx, ny, nz] = direction.normal();
        let mut normal = Vec3::new(nx as f32, ny as f32, nz as f32);
        if mirror {
            vertices.reverse();
            normal.x = -normal.x;
        }
        if let Some((turn, _)) = turn {
            normal = turn * normal;
        }
        out.push(ModelPolygon::new(vertices, normal.to_array()));
    }
    Ok(())
}

/// The faces' rectangles a cube's `uv` gives, or why it gives none.
fn uv_regions(cube: &CubeJson) -> Result<Regions, String> {
    let faces = match &cube.uv {
        None => return Ok(box_regions([0.0; 2], cube.size)),
        Some(uv @ Value::Array(_)) => {
            let uv = <[f32; 2]>::deserialize(uv).map_err(|_| BAD_UV.to_owned())?;
            return Ok(box_regions(uv, cube.size));
        }
        Some(faces @ Value::Object(_)) => {
            FacesJson::deserialize(faces).map_err(|error| format!("uv: {error}"))?
        }
        Some(_) => return Err(BAD_UV.to_owned()),
    };
    // Vanilla's down face is the file's top (`up`) and its west face the least x (`east`).
    let named = [
        ("up", faces.up),
        ("down", faces.down),
        ("east", faces.east),
        ("north", faces.north),
        ("west", faces.west),
        ("south", faces.south),
    ];
    let mut regions: Regions = [None; 6];
    for (region, (name, face)) in regions.iter_mut().zip(named) {
        let Some(face) = face else {
            continue;
        };
        if face.uv_rotation != 0.0 {
            return Err(format!(
                "face {name}: uv_rotation {} is not read",
                face.uv_rotation
            ));
        }
        let ([u, v], [w, h]) = (face.uv, face.uv_size);
        *region = Some([u, v, u + w, v + h]);
    }
    Ok(regions)
}

/// Box UV from `[u, v]`: the six faces' strips as `CubeListBuilder` lays them out, the cube's
/// size rounded down.
fn box_regions([u, v]: [f32; 2], size: [f32; 3]) -> Regions {
    let [w, h, d] = size.map(f32::floor);
    let (u1, u2, u3) = (u + d, u + d + w, u + d + w + w);
    let (u4, u5) = (u + d + w + d, u + d + w + d + w);
    let (v1, v2) = (v + d, v + d + h);
    [
        [u1, v, u2, v1],
        [u2, v1, u3, v],
        [u, v1, u1, v2],
        [u1, v1, u2, v2],
        [u2, v1, u4, v2],
        [u4, v1, u5, v2],
    ]
    .map(Some)
}

/// A `*.geo.json` file from 1.12.0 on: what this reader takes of it.
#[derive(serde::Deserialize)]
struct FileJson {
    #[serde(rename = "minecraft:geometry", default)]
    geometry: Vec<GeometryJson>,
}

/// One entry of `minecraft:geometry`.
#[derive(serde::Deserialize)]
struct GeometryJson {
    description: DescriptionJson,
    #[serde(default)]
    bones: Vec<BoneJson>,
}

/// A geometry's `description`.
#[derive(serde::Deserialize)]
struct DescriptionJson {
    #[serde(default)]
    identifier: String,
    texture_width: Option<f64>,
    texture_height: Option<f64>,
}

/// One entry of a geometry's `bones`.
#[derive(serde::Deserialize)]
struct BoneJson {
    name: String,
    parent: Option<String>,
    #[serde(default)]
    pivot: [f32; 3],
    #[serde(default)]
    rotation: [f32; 3],
    #[serde(default)]
    mirror: bool,
    #[serde(default)]
    inflate: f32,
    #[serde(default)]
    cubes: Vec<CubeJson>,
}

/// One entry of a bone's `cubes`.
#[derive(serde::Deserialize)]
struct CubeJson {
    origin: [f32; 3],
    size: [f32; 3],
    uv: Option<Value>,
    inflate: Option<f32>,
    mirror: Option<bool>,
    #[serde(default)]
    rotation: [f32; 3],
    pivot: Option<[f32; 3]>,
}

/// A cube's per-face `uv`, by the file's face names.
#[derive(serde::Deserialize)]
struct FacesJson {
    north: Option<FaceJson>,
    east: Option<FaceJson>,
    south: Option<FaceJson>,
    west: Option<FaceJson>,
    up: Option<FaceJson>,
    down: Option<FaceJson>,
}

/// One face of a per-face `uv`.
#[derive(serde::Deserialize)]
struct FaceJson {
    uv: [f32; 2],
    uv_size: [f32; 2],
    #[serde(default)]
    uv_rotation: f32,
}
