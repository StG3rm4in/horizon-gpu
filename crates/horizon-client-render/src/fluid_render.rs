// Still-fluid tiling follows Catnip/Ponder 1.0.82 FluidRenderHelper.renderTiledFace.
// Copyright (c) 2022 The Create Team
// Fluid cuboid faces follow Mantle 1.11 (Minecraft 1.20.1) FluidRenderer.putTexturedQuad.
// Copyright (c) 2022 SlimeKnights
//
// Both are distributed under the MIT License:
//
// Permission is hereby granted, free of charge, to any person obtaining a copy
// of this software and associated documentation files (the "Software"), to deal
// in the Software without restriction, including without limitation the rights
// to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
// copies of the Software, and to permit persons to whom the Software is
// furnished to do so, subject to the following conditions:
//
// The above copyright notice and this permission notice shall be included in all
// copies or substantial portions of the Software.
//
// THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
// IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
// FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
// AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
// LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
// OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
// SOFTWARE.

use horizon_core::geometry::Direction;

/// Controls a still-fluid box. The tint is stack ARGB, independent of biome tint.
#[derive(Clone, Copy, Debug)]
pub struct NativeFluidRenderOptions {
    pub argb: Option<u32>,
    pub render_bottom: bool,
    /// TextureAtlasSprite.uvShrinkRatio: 4 / the largest stitched atlas dimension.
    /// Explicit because Horizon's block sprites occupy arrays rather than a stitched atlas.
    pub uv_shrink_ratio: f32,
}

/// A corner before the caller's pose, with UVs within its sprite, and its outward normal.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FluidVertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub normal: [i8; 3],
    /// The UVs are within the fluid's flowing sprite, not its still one.
    pub flowing: bool,
}

/// One face of a [`fluid_cuboid`]: Mantle's `FluidCuboid.FluidFace`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CuboidFace {
    /// Tiles the flowing sprite, half of it to a block, in place of the still one.
    pub flowing: bool,
    /// Degrees the texture turns: 0, 90, 180 or 270.
    pub rotation: u16,
}

/// The faces a [`fluid_cuboid`] draws, in [`Direction::ALL`] order.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CuboidFaces {
    pub faces: [Option<CuboidFace>; 6],
    /// Each face is emitted a second time facing in: corners reversed, normal negated.
    pub double_sided: bool,
}

/// Preserve sky light and increase block light to the fluid's luminosity (native light packing).
pub fn fluid_light(light: u32, luminosity: u8) -> u32 {
    (light & 0xf0) | (((light >> 8 & 0xf0).max(u32::from(luminosity.min(15)) * 16)) << 8)
}

/// Emit whole tiled quads, or refuse invalid/unreasonably large geometry before emitting anything.
/// Negative coordinates and exact integer boundaries retain the source's local UV fractions.
pub fn fluid_box(
    bounds: [f32; 6],
    options: NativeFluidRenderOptions,
    mut emit: impl FnMut(FluidVertex),
) -> bool {
    let Some(tiles) = block_columns(bounds, options.uv_shrink_ratio) else {
        return false;
    };
    let quads = tiles[0] * tiles[1] * 2
        + tiles[1] * tiles[2] * 2
        + tiles[0] * tiles[2] * if options.render_bottom { 2 } else { 1 };
    if quads > 65_536 {
        return false;
    }
    let [x0, y0, z0, x1, y1, z1] = bounds;
    for (side, face) in [
        (Direction::Down, [x0, z0, x1, z1, y0]),
        (Direction::Up, [x0, z0, x1, z1, y1]),
        (Direction::North, [x0, y0, x1, y1, z0]),
        (Direction::South, [x0, y0, x1, y1, z1]),
        (Direction::West, [z0, y0, z1, y1, x0]),
        (Direction::East, [z0, y0, z1, y1, x1]),
    ] {
        if side != Direction::Down || options.render_bottom {
            tiled_face(&mut emit, side, face, options.uv_shrink_ratio);
        }
    }
    true
}

/// Each axis's count of whole-block columns the bounds touch, or `None` for bounds or a shrink
/// ratio the draw refuses.
fn block_columns(bounds: [f32; 6], ratio: f32) -> Option<[u64; 3]> {
    if !ratio.is_finite()
        || !(0.0..=1.0).contains(&ratio)
        || bounds
            .iter()
            .any(|x| !x.is_finite() || x.abs() > 1_048_576.0)
        || (0..3).any(|i| bounds[i] > bounds[i + 3])
    {
        return None;
    }
    Some(std::array::from_fn(|i| {
        (bounds[i + 3].ceil() - bounds[i].floor()) as u64
    }))
}

/// Emit the given faces of a Mantle fluid cuboid (`FluidRenderer.renderCuboid`), each cut at
/// whole-block lines as [`fluid_box`] cuts, or refuse before emitting anything. Mantle draws one
/// quad a face, which is the same for a cuboid within one block. The shrink ratio is applied as in
/// [`fluid_box`]; Mantle applies none, so 0.0 gives its UVs.
pub fn fluid_cuboid(
    bounds: [f32; 6],
    faces: CuboidFaces,
    uv_shrink_ratio: f32,
    mut emit: impl FnMut(FluidVertex),
) -> bool {
    let Some(tiles) = block_columns(bounds, uv_shrink_ratio) else {
        return false;
    };
    let mut quads = 0;
    for (side, face) in Direction::ALL.into_iter().zip(faces.faces) {
        let Some(face) = face else { continue };
        if !matches!(face.rotation, 0 | 90 | 180 | 270) {
            return false;
        }
        let [a, b] = face_axes(side);
        quads += tiles[a] * tiles[b];
    }
    if faces.double_sided {
        quads *= 2;
    }
    if quads > 65_536 {
        return false;
    }
    for (side, face) in Direction::ALL.into_iter().zip(faces.faces) {
        let Some(face) = face else { continue };
        let [axis_a, axis_b] = face_axes(side);
        let mut a = bounds[axis_a];
        while a < bounds[axis_a + 3] {
            let end_a = (a.floor() + 1.0).min(bounds[axis_a + 3]);
            let mut b = bounds[axis_b];
            while b < bounds[axis_b + 3] {
                let end_b = (b.floor() + 1.0).min(bounds[axis_b + 3]);
                let mut tile = bounds;
                (tile[axis_a], tile[axis_a + 3]) = (a, end_a);
                (tile[axis_b], tile[axis_b + 3]) = (b, end_b);
                textured_quad(
                    &mut emit,
                    tile,
                    side,
                    face,
                    faces.double_sided,
                    uv_shrink_ratio,
                );
                b = end_b;
            }
            a = end_a;
        }
    }
    true
}

/// The two axes a face spans, in the order [`fluid_cuboid`] tiles them.
fn face_axes(side: Direction) -> [usize; 2] {
    match side {
        Direction::Down | Direction::Up => [0, 2],
        Direction::North | Direction::South => [0, 1],
        Direction::West | Direction::East => [2, 1],
    }
}

fn outward(side: Direction) -> [i8; 3] {
    match side {
        Direction::Down => [0, -1, 0],
        Direction::Up => [0, 1, 0],
        Direction::North => [0, 0, -1],
        Direction::South => [0, 0, 1],
        Direction::West => [-1, 0, 0],
        Direction::East => [1, 0, 0],
    }
}

/// `FluidRenderer.boundUV`: the fraction of `value`, a whole number being 1 as the upper UV.
fn bound_uv(value: f32, upper: bool) -> f32 {
    if value == value.floor() {
        if upper { 1.0 } else { 0.0 }
    } else {
        value - value.floor()
    }
}

/// `FluidRenderer.putTexturedQuad` for one face of the box `bounds`, within one block on the
/// face's axes: Mantle's UVs, flips, U/V swap and corner order.
fn textured_quad(
    out: &mut impl FnMut(FluidVertex),
    bounds: [f32; 6],
    side: Direction,
    face: CuboidFace,
    double_sided: bool,
    ratio: f32,
) {
    let [x1, y1, z1, x2, y2, z2] = bounds;
    // Mantle negates where 1 - UV is meant; `bound_uv` takes the fraction either way.
    let (mut u1, mut u2, mut v1, mut v2) = match side {
        Direction::Down => (x1, x2, z2, z1),
        Direction::Up => (x1, x2, -z1, -z2),
        Direction::North => (-x1, -x2, y1, y2),
        Direction::South => (x2, x1, y1, y2),
        Direction::West => (z2, z1, y1, y2),
        Direction::East => (-z1, -z2, y1, y2),
    };
    if matches!(face.rotation, 0 | 270) {
        (v1, v2) = (-v2, -v1);
    }
    if face.rotation >= 180 {
        (u1, u2) = (-u2, -u1);
    }
    let reverse = u1 > u2;
    (u1, u2) = (bound_uv(u1, reverse), bound_uv(u2, !reverse));
    let reverse = v1 > v2;
    (v1, v2) = (bound_uv(v1, reverse), bound_uv(v2, !reverse));
    // `size = flowing ? 8 : 16` texels to a block: a flowing face spans half its sprite.
    let scale = if face.flowing { 0.5 } else { 1.0 };
    let shrink = ratio * 0.25;
    let texel = |v: f32| {
        let v = v * scale;
        v + shrink * (0.5 - v)
    };
    let (min_u, max_u, min_v, max_v) = if matches!(face.rotation, 90 | 270) {
        (texel(v1), texel(v2), texel(u1), texel(u2))
    } else {
        (texel(u1), texel(u2), texel(v1), texel(v2))
    };
    let uvs = match face.rotation {
        90 => [
            [min_u, min_v],
            [max_u, min_v],
            [max_u, max_v],
            [min_u, max_v],
        ],
        180 => [
            [max_u, min_v],
            [max_u, max_v],
            [min_u, max_v],
            [min_u, min_v],
        ],
        270 => [
            [max_u, max_v],
            [min_u, max_v],
            [min_u, min_v],
            [max_u, min_v],
        ],
        _ => [
            [min_u, max_v],
            [min_u, min_v],
            [max_u, min_v],
            [max_u, max_v],
        ],
    };
    let positions = match side {
        Direction::Down => [[x1, y1, z2], [x1, y1, z1], [x2, y1, z1], [x2, y1, z2]],
        Direction::Up => [[x1, y2, z1], [x1, y2, z2], [x2, y2, z2], [x2, y2, z1]],
        Direction::North => [[x1, y1, z1], [x1, y2, z1], [x2, y2, z1], [x2, y1, z1]],
        Direction::South => [[x2, y1, z2], [x2, y2, z2], [x1, y2, z2], [x1, y1, z2]],
        Direction::West => [[x1, y1, z2], [x1, y2, z2], [x1, y2, z1], [x1, y1, z1]],
        Direction::East => [[x2, y1, z1], [x2, y2, z1], [x2, y2, z2], [x2, y1, z2]],
    };
    let (normal, flowing) = (outward(side), face.flowing);
    for (pos, uv) in positions.into_iter().zip(uvs) {
        out(FluidVertex {
            pos,
            uv,
            normal,
            flowing,
        });
    }
    if double_sided {
        let normal = normal.map(|n| -n);
        for (pos, uv) in positions.into_iter().zip(uvs).rev() {
            out(FluidVertex {
                pos,
                uv,
                normal,
                flowing,
            });
        }
    }
}

fn tiled_face(out: &mut impl FnMut(FluidVertex), side: Direction, face: [f32; 5], ratio: f32) {
    let [a0, b0, a1, b1, plane] = face;
    let positive = matches!(side, Direction::Up | Direction::South | Direction::East);
    let shrink = ratio * 0.25;
    let lerp = |v| v + shrink * (0.5 - v);
    let mut a = a0;
    while a < a1 {
        let end_a = (a.floor() + 1.0).min(a1);
        let (u0, u1) = if matches!(side, Direction::North | Direction::East) {
            (end_a.ceil() - end_a, end_a.ceil() - a)
        } else {
            (a - a.floor(), end_a - a.floor())
        };
        let (u0, u1) = (lerp(u0), lerp(u1));
        let mut b = b0;
        while b < b1 {
            let end_b = (b.floor() + 1.0).min(b1);
            let (v0, v1) = if side == Direction::Up {
                (b - b.floor(), end_b - b.floor())
            } else {
                (end_b.ceil() - end_b, end_b.ceil() - b)
            };
            let (v0, v1) = (lerp(v0), lerp(v1));
            let positions = match side {
                Direction::West | Direction::East => {
                    let (near, far) = if positive { (end_a, a) } else { (a, end_a) };
                    [
                        [plane, end_b, near],
                        [plane, b, near],
                        [plane, b, far],
                        [plane, end_b, far],
                    ]
                }
                Direction::North | Direction::South => {
                    let (near, far) = if positive { (a, end_a) } else { (end_a, a) };
                    [
                        [near, end_b, plane],
                        [near, b, plane],
                        [far, b, plane],
                        [far, end_b, plane],
                    ]
                }
                Direction::Down | Direction::Up => {
                    let (near, far) = if positive { (b, end_b) } else { (end_b, b) };
                    [
                        [a, plane, near],
                        [a, plane, far],
                        [end_a, plane, far],
                        [end_a, plane, near],
                    ]
                }
            };
            let normal = outward(side);
            for (pos, uv) in positions
                .into_iter()
                .zip([[u0, v0], [u0, v1], [u1, v1], [u1, v0]])
            {
                out(FluidVertex {
                    pos,
                    uv,
                    normal,
                    flowing: false,
                });
            }
            b = end_b;
        }
        a = end_a;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_tiling_is_outward_and_does_not_inset_geometry() {
        let bounds = [-1.25, 0.125, -0.25, 1.5, 1.125, 0.75];
        let mut result = Vec::new();
        assert!(fluid_box(
            bounds,
            NativeFluidRenderOptions {
                argb: None,
                render_bottom: false,
                uv_shrink_ratio: 4.0 / 2048.0,
            },
            |v| result.push(v),
        ));
        assert_eq!(result.len(), (4 * 2 * 2 + 2 * 2 * 2 + 4 * 2) * 4);
        for quad in result.as_chunks::<4>().0 {
            let [a, b, c, _] = quad.map(|v| glam::Vec3::from_array(v.pos));
            assert!(
                (b - a)
                    .cross(c - a)
                    .dot(glam::Vec3::from_array(quad[0].normal.map(f32::from)))
                    > 0.0
            );
            assert!(
                quad.iter()
                    .all(|v| (0..3).all(|i| v.pos[i] >= bounds[i] && v.pos[i] <= bounds[i + 3]))
            );
        }
        assert!(
            result
                .iter()
                .any(|v| v.pos == [bounds[0], bounds[4], bounds[2]])
        );
        assert!(!fluid_box(
            [0.0, 0.0, 0.0, 1_000.0, 1_000.0, 1_000.0],
            NativeFluidRenderOptions {
                argb: None,
                render_bottom: true,
                uv_shrink_ratio: 0.0,
            },
            |_| panic!("invalid geometry must fail before emitting"),
        ));
    }
    const STILL: CuboidFace = CuboidFace {
        flowing: false,
        rotation: 0,
    };

    fn cuboid(bounds: [f32; 6], faces: CuboidFaces, ratio: f32) -> Vec<FluidVertex> {
        let mut result = Vec::new();
        assert!(fluid_cuboid(bounds, faces, ratio, |v| result.push(v)));
        result
    }

    fn faces_its_normal(quad: &[FluidVertex; 4]) -> bool {
        let [a, b, c, _] = quad.map(|v| glam::Vec3::from_array(v.pos));
        (b - a)
            .cross(c - a)
            .dot(glam::Vec3::from_array(quad[0].normal.map(f32::from)))
            > 0.0
    }

    #[test]
    fn a_cuboid_of_still_faces_draws_what_fluid_box_draws() {
        let bounds = [-1.25, 0.125, -0.25, 1.5, 1.125, 0.75];
        let ratio = 4.0 / 2048.0;
        let mut boxed = Vec::new();
        assert!(fluid_box(
            bounds,
            NativeFluidRenderOptions {
                argb: None,
                render_bottom: true,
                uv_shrink_ratio: ratio,
            },
            |v| boxed.push(v),
        ));
        let faces = CuboidFaces {
            faces: [Some(STILL); 6],
            double_sided: false,
        };
        let cuboid = cuboid(bounds, faces, ratio);
        assert_eq!(cuboid.len(), boxed.len());
        // Mantle starts a side face two corners further round: the same quad, the same winding.
        for (boxed, cuboid) in boxed
            .as_chunks::<4>()
            .0
            .iter()
            .zip(cuboid.as_chunks::<4>().0)
        {
            assert!(
                (0..4).any(|k| (0..4).all(|i| boxed[i] == cuboid[(i + k) % 4])),
                "{boxed:?} != {cuboid:?}"
            );
        }
    }

    #[test]
    fn cuboid_faces_follow_mantle_put_textured_quad() {
        let bounds = [0.25, 0.0, 0.5, 0.75, 0.5, 1.0];
        let quad = |index: usize, flowing: bool, rotation: u16| {
            let mut faces = [None; 6];
            faces[index] = Some(CuboidFace { flowing, rotation });
            let faces = CuboidFaces {
                faces,
                double_sided: false,
            };
            cuboid(bounds, faces, 0.0)
                .into_iter()
                .map(|v| (v.pos, v.uv, v.normal, v.flowing))
                .collect::<Vec<_>>()
        };
        // Up only, still, unturned: u = x, v = z.
        assert_eq!(
            quad(1, false, 0),
            [
                ([0.25, 0.5, 0.5], [0.25, 0.5], [0, 1, 0], false),
                ([0.25, 0.5, 1.0], [0.25, 1.0], [0, 1, 0], false),
                ([0.75, 0.5, 1.0], [0.75, 1.0], [0, 1, 0], false),
                ([0.75, 0.5, 0.5], [0.75, 0.5], [0, 1, 0], false),
            ]
        );
        // North, flowing: 8 texels to a block, u = (1 - x) / 2, v = (1 - y) / 2.
        assert_eq!(
            quad(2, true, 0),
            [
                ([0.25, 0.0, 0.5], [0.375, 0.5], [0, 0, -1], true),
                ([0.25, 0.5, 0.5], [0.375, 0.25], [0, 0, -1], true),
                ([0.75, 0.5, 0.5], [0.125, 0.25], [0, 0, -1], true),
                ([0.75, 0.0, 0.5], [0.125, 0.5], [0, 0, -1], true),
            ]
        );
        // Up turned 90 degrees: no flip, then U and V swap, u = 1 - z, v = x.
        assert_eq!(
            quad(1, false, 90),
            [
                ([0.25, 0.5, 0.5], [0.5, 0.25], [0, 1, 0], false),
                ([0.25, 0.5, 1.0], [0.0, 0.25], [0, 1, 0], false),
                ([0.75, 0.5, 1.0], [0.0, 0.75], [0, 1, 0], false),
                ([0.75, 0.5, 0.5], [0.5, 0.75], [0, 1, 0], false),
            ]
        );
        for rotation in [45, 360] {
            let faces = CuboidFaces {
                faces: [Some(CuboidFace {
                    flowing: false,
                    rotation,
                }); 6],
                double_sided: false,
            };
            assert!(!fluid_cuboid(bounds, faces, 0.0, |_| panic!(
                "a refused cuboid emits nothing"
            )));
        }
    }

    #[test]
    fn a_double_sided_cuboid_emits_each_face_both_ways() {
        let faces = CuboidFaces {
            faces: [Some(STILL); 6],
            double_sided: true,
        };
        let result = cuboid([0.0, 0.0, 0.0, 1.0, 0.75, 1.0], faces, 0.0);
        let quads = result.as_chunks::<4>().0;
        assert_eq!(quads.len(), 12);
        for [outside, inside] in quads.as_chunks::<2>().0 {
            assert!(faces_its_normal(outside) && faces_its_normal(inside));
            assert_eq!(inside[0].normal, outside[0].normal.map(|n| -n));
            assert_eq!(
                inside.map(|v| (v.pos, v.uv)),
                [3, 2, 1, 0].map(|i| (outside[i].pos, outside[i].uv))
            );
        }
        let mut up = [None; 6];
        up[1] = Some(STILL);
        let wide = [0.0, 0.0, 0.0, 256.0, 1.0, 256.0];
        let mut vertices = 0;
        let one_sided = CuboidFaces {
            faces: up,
            double_sided: false,
        };
        assert!(fluid_cuboid(wide, one_sided, 0.0, |_| vertices += 1));
        assert_eq!(vertices, 65_536 * 4);
        let two_sided = CuboidFaces {
            faces: up,
            double_sided: true,
        };
        assert!(!fluid_cuboid(wide, two_sided, 0.0, |_| panic!(
            "65,537 quads or more are refused"
        )));
    }

    #[test]
    fn luminosity_changes_only_block_light() {
        assert_eq!(fluid_light(0x20a0, 15), 0xf0a0);
        assert_eq!(fluid_light(0x25a5, 15), 0xf0a0);
        assert_eq!(fluid_light(0xe030, 3), 0xe030);
    }
}
