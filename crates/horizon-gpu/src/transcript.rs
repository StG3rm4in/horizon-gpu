//! What the kernels compute, written again in Rust and compared bit for bit with the CPU.
//!
//! A kernel only runs on a card, where a wrong formula shows up as blocks that are almost right.
//! So each formula that changed with a version of the game is transcribed here as its kernel (or
//! `codegen`) writes it, operation for operation, and checked against Horizon's own function over
//! many inputs: drawn ones, and the edges (NaN, infinities, signed zeros, the borders of cells,
//! negative coordinates). These tests need no GPU and run with the others. What belongs to
//! `horizon-world`, which this crate cannot depend on, is copied next to its transcription, with
//! its lines.
//!
//! A transcription proves the formula, not what the card makes of the source. The tests of
//! `on_the_card` run the generated source and the kernels themselves on a CUDA device and compare
//! them with the same CPU functions:
//! `cargo test -p horizon-gpu --features cuda on_the_card -- --ignored`.
use crate::codegen::{self, Grid, Upscaling};
use horizon_core::density::graph::{
    DensityCompiler, DensityGraph, FunctionId, GraphBinary, GraphNode, UpscaleAxis, UpscaleMode,
};
use horizon_core::density::{
    CubicSpline, DensitySampler, GradientSampler, Interval, SampleError, SamplerContext,
    SplinePoint, SplineSampler, TilingMode, UpscaleSampler,
};
use horizon_core::geometry::{Axis, trig};
use horizon_core::noise::DensityVolume;
use std::sync::Arc;

const MODES: [UpscaleMode; 5] = [
    UpscaleMode::NearestNeighbor,
    UpscaleMode::InterpolateLinear,
    UpscaleMode::InterpolateCosine,
    UpscaleMode::InterpolateCubic,
    UpscaleMode::BSplineCubic,
];

/// The same bits, or two NaNs: nothing reads the payload of one.
fn same(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

// ---------- drawn inputs ----------

fn mixed(mut v: u64) -> u64 {
    v = (v ^ (v >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    v = (v ^ (v >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    v ^ (v >> 31)
}

/// A reproducible sequence (SplitMix64).
struct Draws(u64);
impl Draws {
    fn bits(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        mixed(self.0)
    }
    /// From `low` to `high`, both included.
    fn within(&mut self, low: i32, high: i32) -> i32 {
        low + (self.bits() % (high - low + 1) as u64) as i32
    }
    /// From 0 to 1, without 1.
    fn unit(&mut self) -> f64 {
        (self.bits() >> 11) as f64 / (1u64 << 53) as f64
    }
}

const SPECIAL: [f32; 8] = [
    f32::NAN,
    f32::INFINITY,
    f32::NEG_INFINITY,
    0.0,
    -0.0,
    f32::MAX,
    f32::MIN_POSITIVE,
    1.0e-42,
];

/// A density without any structure: a value per block, drawn from the coordinates of `axes` (X 1,
/// Y 2, Z 4). `special`: one block in sixteen has a value of [`SPECIAL`]; without, every value is
/// finite and none is zero.
#[derive(Clone, Copy, Debug)]
struct Speckle {
    axes: u8,
    special: bool,
}
impl Speckle {
    fn at(self, block: [i32; 3]) -> f32 {
        let mut hash = 0x5117_cc1b_7272_20a9u64;
        for (i, coordinate) in block.into_iter().enumerate() {
            if self.axes & (1 << i) != 0 {
                hash = mixed(hash ^ u64::from(coordinate as u32) ^ ((i as u64 + 1) << 32));
            }
        }
        if self.special && hash & 15 == 0 {
            return SPECIAL[(hash >> 8) as usize % SPECIAL.len()];
        }
        let value = (hash >> 32) as i32 as f32 / 1.0e9;
        if value == 0.0 { 1.0 } else { value }
    }
}
impl DensitySampler for Speckle {
    fn sample_value(&self, _: &mut SamplerContext, block: [i32; 3]) -> Result<f32, SampleError> {
        Ok(self.at(block))
    }
}

/// A column of given values: block y has the y-th one.
#[derive(Clone, Debug)]
struct Listed(Vec<f32>);
impl DensitySampler for Listed {
    fn sample_value(
        &self,
        _: &mut SamplerContext,
        [_, y, _]: [i32; 3],
    ) -> Result<f32, SampleError> {
        Ok(self.0[y as usize])
    }
}

/// `sampler` over the column of `n` blocks a [`Listed`] fills.
fn over_the_list(sampler: &dyn DensitySampler, n: usize) -> Vec<f32> {
    let volume = DensityVolume::new([1, n as i32, 1], [0; 3], [1; 3]).unwrap();
    let mut values = vec![0.0; n];
    sampler
        .sample_volume(&mut SamplerContext::default(), &mut values, volume)
        .unwrap();
    values
}

// ---------- the upscales (codegen.rs, `Gen::upscale`) ----------

fn lerpu(alpha: f32, first: f32, second: f32) -> f32 {
    (1.0 - alpha) * first + alpha * second
}
fn affine(first: f32, second: f32, inverse: f32, blocks: f32) -> f32 {
    first + ((second - first) * inverse) * blocks
}

/// The values of a grid where and in the order its kernel (`k3d`) computes them.
fn grid_values(grid: &Grid, origin: [i32; 3], value: impl Fn([i32; 3]) -> f32) -> Vec<f32> {
    let [_, sy, sz] = grid.sizes;
    (0..grid.n() as i32)
        .map(|gi| {
            let ci = gi / sy;
            let at = [ci / sz, gi % sy, ci % sz];
            value(std::array::from_fn(|i| origin[i] + at[i] * grid.step[i]))
        })
        .collect()
}

/// What the code of an upscale node gives at `block` of a grid that starts at `origin`, from the
/// values of its grid of corners.
fn upscaled(
    axes: &[UpscaleAxis; 3],
    node: &Upscaling,
    corners: &[f32],
    origin: [i32; 3],
    block: [i32; 3],
) -> f32 {
    let Grid {
        sizes: [_, lsy, lsz],
        step: cell,
        fixed,
        ..
    } = node.corners;
    let [cx, cy, cz]: [i32; 3] = std::array::from_fn(|i| {
        if fixed[i] {
            0
        } else {
            block[i].div_euclid(cell[i]) - origin[i].div_euclid(cell[i])
        }
    });
    let inside: [i32; 3] = std::array::from_fn(|i| {
        if fixed[i] {
            0
        } else {
            block[i] - block[i].div_euclid(cell[i]) * cell[i]
        }
    });
    let corner = |a: i32, b: i32, c: i32| corners[((a * lsz + c) * lsy + b) as usize];
    let inverse = cell.map(|c| 1.0 / c as f32);
    if node.linear {
        let alpha = |i: usize| {
            if cell[i].count_ones() == 1 {
                inside[i] as f32 * inverse[i]
            } else {
                inside[i] as f32 / cell[i] as f32
            }
        };
        let along_x = |b: i32, c: i32| {
            if node.plan[0] {
                corner(cx, b, c)
            } else {
                lerpu(alpha(0), corner(cx, b, c), corner(cx + 1, b, c))
            }
        };
        let level = |b: i32| {
            let near = along_x(b, cz);
            if node.plan[2] {
                near
            } else if node.plan[1] {
                affine(near, along_x(b, cz + 1), inverse[2], inside[2] as f32)
            } else {
                lerpu(alpha(2), near, along_x(b, cz + 1))
            }
        };
        return if node.plan[1] {
            level(cy)
        } else {
            affine(level(cy), level(cy + 1), inverse[1], inside[1] as f32)
        };
    }
    let [nx, ny, nz] = axes.map(|axis| codegen::samples(axis.mode).0 as usize);
    let combine = |i: usize, values: &[f32]| {
        if axes[i].mode == UpscaleMode::NearestNeighbor {
            return values[0];
        }
        let weights = codegen::coefficients(axes[i].mode, inside[i] as f32 / cell[i] as f32);
        let mut sum = weights[0] * values[0];
        for (value, weight) in values.iter().zip(weights).skip(1) {
            sum += weight * value;
        }
        sum
    };
    let sample = |i: usize, c: i32, k: usize| if fixed[i] { 0 } else { c + k as i32 };
    let mut xs = [0.0f32; 16];
    for sz in 0..nz {
        for sy in 0..ny {
            let line: [f32; 4] = std::array::from_fn(|sx| {
                if sx < nx {
                    corner(sample(0, cx, sx), sample(1, cy, sy), sample(2, cz, sz))
                } else {
                    0.0
                }
            });
            xs[sy + sz * ny] = combine(0, &line[..nx]);
        }
    }
    let mut zs = [0.0f32; 4];
    if axes[2].mode == UpscaleMode::InterpolateLinear
        && axes[1].mode == UpscaleMode::NearestNeighbor
    {
        zs[0] = affine(xs[0], xs[ny], inverse[2], inside[2] as f32);
    } else {
        for sy in 0..ny {
            let line: [f32; 4] =
                std::array::from_fn(|sz| if sz < nz { xs[sy + sz * ny] } else { 0.0 });
            zs[sy] = combine(2, &line[..nz]);
        }
    }
    if axes[1].mode == UpscaleMode::InterpolateLinear {
        affine(zs[0], zs[ny - 1], inverse[1], inside[1] as f32)
    } else {
        combine(1, &zs[..ny])
    }
}

/// The block grid a program computes for upscales on top of each other (`stack`, the last one reads
/// `leaf`), which depends on the axes of `domain`. An error: `codegen` leaves the graph to the CPU.
fn transcribed(
    leaf: &dyn Fn([i32; 3]) -> f32,
    domain: u8,
    stack: &[[UpscaleAxis; 3]],
    block: Grid,
    min: [i32; 3],
) -> Result<Vec<f32>, String> {
    let mut grids = vec![block];
    let mut nodes = Vec::new();
    for axes in stack {
        let on = grids.len() - 1;
        let node = Upscaling::new(*axes, domain, grids[on], on)?;
        if !node.direct {
            grids.push(node.corners);
            nodes.push((axes, node));
        }
    }
    let origins = codegen::origins(&grids, min);
    let deepest = grids.len() - 1;
    let mut values = grid_values(&grids[deepest], origins[deepest], leaf);
    for (k, (axes, node)) in nodes.iter().enumerate().rev() {
        values = grid_values(&grids[k], origins[k], |at| {
            upscaled(axes, node, &values, origins[k], at)
        });
    }
    Ok(values)
}

/// Compares a region of `block`'s size at `min`, transcribed, with the volumes `UpscaleSampler`
/// samples for its chunks (`chunk` blocks along X and Z).
fn compare(
    leaf: Speckle,
    stack: &[[UpscaleAxis; 3]],
    block: Grid,
    min: [i32; 3],
    chunk: [i32; 2],
) -> Result<(), String> {
    let region = transcribed(&|at| leaf.at(at), leaf.axes, stack, block, min)?;
    let mut sampler: Arc<dyn DensitySampler> = Arc::new(leaf);
    for axes in stack.iter().rev() {
        sampler = Arc::new(UpscaleSampler::new(sampler, *axes).unwrap());
    }
    let mut context = SamplerContext::default();
    let [sx, sy, sz] = block.sizes;
    for cx in 0..sx / chunk[0] {
        for cz in 0..sz / chunk[1] {
            let corner = [min[0] + cx * chunk[0], min[1], min[2] + cz * chunk[1]];
            let volume = DensityVolume::new([chunk[0], sy, chunk[1]], corner, [1; 3]).unwrap();
            let mut cpu = vec![0.0; volume.size()];
            sampler
                .sample_volume(&mut context, &mut cpu, volume)
                .unwrap();
            for (i, &cpu) in cpu.iter().enumerate() {
                let (column, y) = (i as i32 / sy, i as i32 % sy);
                let (x, z) = (column / chunk[1], column % chunk[1]);
                let at = ((cx * chunk[0] + x) * sz + cz * chunk[1] + z) * sy + y;
                let gpu = region[at as usize];
                assert!(
                    same(cpu, gpu),
                    "{stack:?} over {leaf:?}, {block:?} from {min:?}, block {:?}: the CPU gives \
                     {cpu} ({:#010x}), the kernels {gpu} ({:#010x})",
                    [corner[0] + x, corner[1] + y, corner[2] + z],
                    cpu.to_bits(),
                    gpu.to_bits(),
                );
            }
        }
    }
    Ok(())
}

fn upscale(modes: [UpscaleMode; 3], cells: [i32; 3]) -> [UpscaleAxis; 3] {
    std::array::from_fn(|i| UpscaleAxis {
        mode: modes[i],
        cell_size: cells[i],
    })
}
fn linear(cells: [i32; 3]) -> [UpscaleAxis; 3] {
    upscale([UpscaleMode::InterpolateLinear; 3], cells)
}
fn every_mode() -> impl Iterator<Item = [UpscaleMode; 3]> {
    MODES
        .into_iter()
        .flat_map(|x| MODES.into_iter().map(move |y| (x, y)))
        .flat_map(|(x, y)| MODES.into_iter().map(move |z| [x, y, z]))
}

/// The volume of upscale.rs, `mode_matrix_matches_vanilla_bit_hashes`: its sizes, its origin, its
/// cells, and what the Java game hashes over it. The test's other hash is the one of
/// `sample_value`, which no kernel computes: `codegen` refuses an upscale at a point.
const MATRIX_SIZES: [i32; 3] = [3, 4, 5];
const MATRIX_ORIGIN: [i32; 3] = [-1, -2, -3];
const MATRIX_CELLS: [i32; 3] = [2, 3, 4];
const MATRIX_HASH: u64 = 9_952_779_190_136_777_205;

/// The hash of upscale.rs over every combination of modes, whose values `sample` gives in the order
/// of a volume.
fn matrix_hash(mut sample: impl FnMut([UpscaleAxis; 3]) -> Vec<f32>) -> u64 {
    const PRIME: u64 = 0x0000_0100_0000_01b3;
    let [sx, sy, sz] = MATRIX_SIZES.map(|size| size as usize);
    let mut aggregate = 0xcbf2_9ce4_8422_2325u64;
    for modes in every_mode() {
        let values = sample(upscale(modes, MATRIX_CELLS));
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for z in 0..sz {
            for x in 0..sx {
                for y in 0..sy {
                    let value = values[(x * sz + z) * sy + y];
                    hash = hash.wrapping_mul(PRIME) ^ u64::from(value.to_bits());
                }
            }
        }
        aggregate = aggregate.wrapping_mul(PRIME) ^ hash;
    }
    aggregate
}

#[test]
fn every_mode_of_an_upscale_hashes_as_in_the_game() {
    let ramp = |[x, y, z]: [i32; 3]| {
        let gradient = |v: i32| v.clamp(0, 4) as f32 * 0.25;
        (gradient(x) + gradient(y)) + gradient(z)
    };
    let hash = matrix_hash(|axes| {
        let block = Grid::block(MATRIX_SIZES, [1; 3]);
        transcribed(&ramp, 7, &[axes], block, MATRIX_ORIGIN).unwrap()
    });
    assert_eq!(hash, MATRIX_HASH);
}

/// Every combination of modes over a region of chunks, for cells a chunk is made of (with NaNs,
/// infinities and zeros among the samples) and for cells that cross its borders.
#[test]
fn every_mode_of_an_upscale_gives_the_volumes_of_its_chunks() {
    for (cells, special) in [([4, 8, 4], true), ([2, 3, 5], false)] {
        let leaf = Speckle { axes: 7, special };
        for modes in every_mode() {
            let block = Grid::block([32, 8, 32], [16, 8, 16]);
            let min = [-32, -16, 16];
            compare(leaf, &[upscale(modes, cells)], block, min, [16, 16]).unwrap();
        }
    }
}

/// The linear upscales, whose sampler is another one: those of the game's files, then cells of one
/// block along some axes (their samples all fall on corners), then cells that divide nothing.
#[test]
fn the_linear_upscales_give_the_volumes_of_their_chunks() {
    let whole = [
        [4, 8, 4],
        [8, 4, 8],
        [16, 1, 16],
        [4, 4, 4],
        [16, 16, 16],
        [2, 1, 8],
        [1, 1, 1],
        [1, 4, 1],
        [4, 1, 1],
        [1, 8, 4],
        [1, 1, 4],
    ];
    let odd = [[3, 5, 7], [12, 6, 10], [5, 1, 3], [17, 32, 9]];
    for (cells, special) in whole
        .into_iter()
        .map(|cells| (cells, true))
        .chain(odd.into_iter().map(|cells| (cells, false)))
    {
        for min in [[-48, -64, 32], [0, 0, 0], [-16, -32, -16], [160, 32, -480]] {
            let block = Grid::block([48, 32, 48], [16, 32, 16]);
            let leaf = Speckle { axes: 7, special };
            compare(leaf, &[linear(cells)], block, min, [16, 16]).unwrap();
        }
    }
}

/// The volumes of interpolation/tests.rs (`vanilla`), chunks cut short and unaligned ones, whether
/// or not the program knows what their origin is a multiple of.
#[test]
fn the_linear_upscales_give_the_volumes_of_the_interpolation_tests() {
    let leaf = Speckle {
        axes: 7,
        special: false,
    };
    for (min, sizes) in [
        ([-16, -64, 32], [16, 384, 16]),
        ([0, -64, 0], [16, 114, 16]),
        ([0, -64, 0], [16, 113, 16]),
        ([-8, 0, 8], [8, 8, 8]),
        ([4, 0, 0], [12, 16, 4]),
        ([1, 0, 0], [16, 16, 16]),
        ([0, 4, 0], [16, 16, 16]),
    ] {
        for (xz, y) in [(4, 8), (8, 4), (4, 4), (8, 8)] {
            for align in [min, [1; 3]] {
                let block = Grid::block(sizes, align);
                let chunk = [sizes[0], sizes[2]];
                compare(leaf, &[linear([xz, y, xz])], block, min, chunk).unwrap();
            }
        }
    }
}

/// An axis the input does not read: one sample, at coordinate 0, whatever the mode (the biomes'
/// and the surface's planes are such upscales).
#[test]
fn an_upscale_of_what_does_not_read_an_axis_is_taken_at_zero() {
    for axes in 1..7u8 {
        let read: [bool; 3] = std::array::from_fn(|i| axes & (1 << i) != 0);
        let sizes: [i32; 3] = std::array::from_fn(|i| if read[i] { [32, 16, 32][i] } else { 1 });
        let align: [i32; 3] = std::array::from_fn(|i| if read[i] { 16 } else { 0 });
        let min: [i32; 3] = std::array::from_fn(|i| if read[i] { [-16, -32, 48][i] } else { 0 });
        let chunk = [sizes[0].min(16), sizes[2].min(16)];
        let leaf = Speckle {
            axes,
            special: true,
        };
        for cells in [[4, 8, 16], [16, 4, 4]] {
            for modes in every_mode() {
                let block = Grid::block(sizes, align);
                compare(leaf, &[upscale(modes, cells)], block, min, chunk).unwrap();
            }
        }
    }
}

/// Upscales of upscales: the inner one is sampled at the corners of the outer one, where some of
/// its axes may fall on its own corners.
#[test]
fn an_upscale_of_an_upscale_gives_the_volumes_of_its_chunks() {
    use UpscaleMode::*;
    let mix = [InterpolateCubic, InterpolateCosine, BSplineCubic];
    let nearest = [NearestNeighbor, InterpolateLinear, NearestNeighbor];
    let stacks: [&[[UpscaleAxis; 3]]; 12] = [
        &[linear([4, 8, 4]), linear([8, 4, 8])],
        &[linear([4, 8, 4]), linear([16, 1, 16])],
        &[linear([16, 1, 16]), linear([4, 8, 4])],
        &[linear([4, 8, 4]), linear([2, 4, 2])],
        &[linear([4, 8, 4]), linear([2, 8, 8])],
        // Along X the outer step does not divide the inner cell: the CPU then samples every block
        &[linear([8, 4, 8]), linear([3, 4, 5])],
        &[linear([4, 8, 4]), linear([8, 8, 8]), linear([16, 1, 16])],
        &[linear([4, 8, 4]), upscale(mix, [3, 5, 6])],
        &[
            upscale(mix, [4, 4, 4]),
            upscale([BSplineCubic; 3], [8, 8, 8]),
        ],
        &[upscale(nearest, [4, 4, 4]), linear([8, 8, 8])],
        &[upscale(nearest, [6, 3, 5]), linear([4, 8, 4])],
        &[linear([4, 8, 4]), upscale(nearest, [8, 16, 8])],
    ];
    let leaf = Speckle {
        axes: 7,
        special: false,
    };
    for stack in stacks {
        for min in [[-32, -64, 16], [0, 0, 0], [48, -32, -96]] {
            let block = Grid::block([32, 32, 32], [16, 32, 16]);
            compare(leaf, stack, block, min, [16, 16]).unwrap();
        }
    }
}

/// Drawn modes, cells, sizes and origins: among other things, a grid of corners never misses one.
#[test]
fn drawn_upscales_give_the_volumes_of_their_chunks() {
    let mut draws = Draws(1);
    let leaf = Speckle {
        axes: 7,
        special: false,
    };
    // One time out of two every axis is linear, which has a sampler of its own
    let axes = |draws: &mut Draws, largest: i32| {
        let modes: [UpscaleMode; 3] = if draws.within(0, 1) == 0 {
            [UpscaleMode::InterpolateLinear; 3]
        } else {
            std::array::from_fn(|_| MODES[draws.within(0, 4) as usize])
        };
        let cells: [i32; 3] = std::array::from_fn(|_| draws.within(1, largest));
        upscale(modes, cells)
    };
    for _ in 0..400 {
        let stack = [axes(&mut draws, 17)];
        let sizes: [i32; 3] = std::array::from_fn(|_| draws.within(2, 20));
        let min: [i32; 3] = std::array::from_fn(|_| draws.within(-60, 60));
        let align = if draws.within(0, 1) == 0 { min } else { [1; 3] };
        let block = Grid::block(sizes, align);
        compare(leaf, &stack, block, min, [sizes[0], sizes[2]]).unwrap();
    }
    let mut refused = 0;
    for _ in 0..300 {
        let stack = [axes(&mut draws, 16), axes(&mut draws, 16)];
        let min = [
            16 * draws.within(-5, 5),
            16 * draws.within(-4, 4),
            16 * draws.within(-5, 5),
        ];
        let block = Grid::block([32, 16, 32], [16, min[1], 16]);
        refused += u32::from(compare(leaf, &stack, block, min, [16, 16]).is_err());
    }
    assert!(
        refused < 60,
        "{refused} pairs of upscales out of 300 refused"
    );
}

/// The two shapes where the CPU's formula depends on the chunk's own volume stay on the CPU.
#[test]
fn an_upscale_over_single_samples_is_refused() {
    let on = |sizes, step, align| {
        let mut grid = Grid::block(sizes, align);
        grid.step = step;
        grid
    };
    // One layer, on a corner for some origins only
    let layer = on([8, 1, 8], [4, 384, 4], [4, 384, 4]);
    assert!(Upscaling::new(linear([8, 5, 8]), 7, layer, 1).is_err());
    assert!(Upscaling::new(linear([8, 3, 8]), 7, layer, 1).is_ok());
    // One column per chunk, in cells its step does not divide, with Y on corners
    let columns = on([8, 9, 8], [16, 8, 16], [16, 8, 16]);
    assert!(Upscaling::new(linear([12, 4, 8]), 7, columns, 1).is_err());
    assert!(Upscaling::new(linear([12, 16, 8]), 7, columns, 1).is_ok());
}

// ---------- the order of the volumes ----------

/// `kchunk` cuts a chunk out of a region: both are in the order of a `DensityVolume` of 26.4 (X
/// outermost, then Z, then Y).
#[test]
fn a_chunk_comes_out_of_its_region_in_the_order_of_a_volume() {
    let (r, height) = (3, 24);
    let region = DensityVolume::new([16 * r, height, 16 * r], [0; 3], [1; 3]).unwrap();
    let chunk = DensityVolume::new([16, height, 16], [0; 3], [1; 3]).unwrap();
    for (cx, cz) in [(0, 0), (1, 2), (2, 1)] {
        for i in 0..256 * height {
            let (lc, iy) = (i / height, i % height);
            let (ix, iz) = (cx * 16 + (lc >> 4), cz * 16 + (lc & 15));
            let source = (ix * (16 * r) + iz) * height + iy;
            let at = [ix as usize, iy as usize, iz as usize];
            assert_eq!(region.index(at), Some(source as usize));
            let within = [
                (ix - cx * 16) as usize,
                iy as usize,
                (iz - cz * 16) as usize,
            ];
            assert_eq!(chunk.index(within), Some(i as usize));
        }
    }
}

// ---------- gradients (codegen.rs, `gradient_clamped` and `gradient_repeated`) ----------

fn gradient_repeated(coordinate: i32, from: i32, period: i32, mirrored: bool) -> i32 {
    let distance = coordinate.wrapping_sub(from);
    let (mut cycle, mut rest) = if period == -1 {
        (0i32.wrapping_sub(distance), 0)
    } else {
        (distance / period, distance % period)
    };
    if rest != 0 && (distance ^ period) < 0 {
        cycle -= 1;
        rest += period;
    }
    if mirrored && cycle & 1 != 0 {
        period.wrapping_sub(rest)
    } else {
        rest
    }
}

fn gradient(tiling: TilingMode, [from, to]: [i32; 2], [low, high]: [f32; 2], at: i32) -> f32 {
    let to = if from == to { from.wrapping_add(1) } else { to };
    let period = to.wrapping_sub(from);
    let factor = (high - low) / period as f32;
    let distance = match tiling {
        TilingMode::ClampToEdge => at.max(from.min(to)).min(from.max(to)).wrapping_sub(from),
        TilingMode::Repeat => gradient_repeated(at, from, period, false),
        TilingMode::MirroredRepeat => gradient_repeated(at, from, period, true),
    };
    low + distance as f32 * factor
}

#[test]
fn the_gradients_are_the_samplers() {
    let mut draws = Draws(2);
    let mut ends = vec![
        [-64, 320],
        [320, -64],
        [0, 4],
        [4, 0],
        [5, 5],
        [-7, -7],
        [0, -1],
        [0, 1],
        [i32::MIN, i32::MAX],
        [i32::MAX, i32::MIN],
        [i32::MAX, i32::MAX],
        [-2_000_000_000, 2_000_000_000],
        [2_000_000_000, -2_000_000_000],
    ];
    for _ in 0..200 {
        ends.push([draws.within(-400, 400), draws.within(-400, 400)]);
    }
    let mut coordinates = vec![i32::MIN, i32::MIN + 1, i32::MAX, -30_000_000, 30_000_000];
    coordinates.extend(-900..900);
    coordinates.extend((0..500).map(|_| draws.bits() as i32));
    let values = [
        [1.0, -1.0],
        [0.0, 1.0],
        [-0.0, 0.3],
        [1.5, 1.5],
        [0.1, 1.0e30],
    ];
    for tiling in [
        TilingMode::ClampToEdge,
        TilingMode::Repeat,
        TilingMode::MirroredRepeat,
    ] {
        for &[from, to] in &ends {
            for [low, high] in values {
                let sampler = GradientSampler::compile(Axis::Y, tiling, from, to, low, high);
                let near = [from, to].map(|end| (-2..=2).map(move |d| end.wrapping_add(d)));
                for at in coordinates
                    .iter()
                    .copied()
                    .chain(near.into_iter().flatten())
                {
                    let cpu = sampler.compute(at).unwrap();
                    let gpu = gradient(tiling, [from, to], [low, high], at);
                    assert!(
                        same(cpu, gpu),
                        "{tiling:?} {from}..{to} ({low} to {high}) at {at}: {cpu}, {gpu}"
                    );
                }
            }
        }
    }
}

// ---------- clamps (codegen.rs, the four forms of `GraphNode::Clamp` in a volume) ----------

fn jmin(a: f32, b: f32) -> f32 {
    if a.is_nan() || b.is_nan() {
        f32::NAN
    } else if a == 0.0 && b == 0.0 {
        f32::from_bits(a.to_bits() | b.to_bits())
    } else if a <= b {
        a
    } else {
        b
    }
}

fn clamp(v: f32, [low, high]: [f32; 2], range: Interval) -> f32 {
    match (low <= range.min(), high >= range.max()) {
        (true, true) => v,
        (false, true) => {
            if low > v {
                low
            } else {
                v
            }
        }
        (true, false) => {
            if high < v {
                high
            } else {
                v
            }
        }
        (false, false) => {
            if v < low {
                low
            } else {
                jmin(v, high)
            }
        }
    }
}

#[test]
fn the_clamps_are_the_compilers() {
    let mut draws = Draws(3);
    let bounds = [
        [-1.0, 1.0],
        [0.0, 1.0],
        [-0.0, 1.0],
        [-1.0, 0.0],
        [-1.0, -0.0],
        [0.0, 0.0],
        [-20.0, 1.0],
        [-1.0, 20.0],
        [0.0, 20.0],
        [-0.0, 20.0],
        [-20.0, 0.0],
        [-20.0, -0.0],
        [-20.0, 20.0],
        [-10.0, 10.0],
    ];
    let mut values: Vec<f32> = SPECIAL.to_vec();
    for edge in [-20.0f32, -10.0, -1.0, 1.0, 10.0, 20.0, f32::MIN_POSITIVE] {
        values.extend([edge.next_down(), edge, edge.next_up()]);
    }
    // A whole number of the widest SIMD registers
    while !values.len().is_multiple_of(64) {
        values.push((draws.unit() * 24.0 - 12.0) as f32);
    }
    let range = Interval::new(-10.0, 10.0).unwrap();
    for [low, high] in bounds {
        let mut graph = DensityGraph::default();
        let input = graph
            .bind(Arc::new(Listed(values.clone())), range, 7)
            .unwrap();
        let root = graph
            .insert(GraphNode::Clamp {
                input,
                min: low,
                max: high,
            })
            .unwrap();
        let sampler = DensityCompiler::new(graph).get_sampler(root).unwrap();
        for (&v, cpu) in values.iter().zip(over_the_list(&*sampler, values.len())) {
            let gpu = clamp(v, [low, high], range);
            assert!(
                same(cpu, gpu),
                "{v:?} clamped to {low:?}..{high:?}: {cpu:?}, {gpu:?}"
            );
        }
    }
}

// ---------- splines (codegen.rs, `Gen::spline_fn`) ----------

/// A generated spline function: `coordinates[i]` is the value of coordinate `i`.
fn spline(spline: &CubicSpline, coordinates: &[f32]) -> f32 {
    let node = match spline {
        CubicSpline::Constant(value) => return *value,
        CubicSpline::Multipoint(node) => node,
    };
    let value = |i: usize| self::spline(&node.points()[i].value, coordinates);
    let points = node.points();
    let (n, input) = (points.len(), coordinates[node.coordinate()]);
    if input.is_nan() {
        return f32::NAN;
    }
    for (end, reached) in [
        (0, input <= points[0].location),
        (n - 1, input >= points[n - 1].location),
    ] {
        if reached {
            let point = &points[end];
            let v = value(end);
            return if point.derivative == 0.0 {
                v
            } else {
                v + point.derivative * (input - point.location)
            };
        }
    }
    let first = (1..n - 1)
        .find(|&i| input < points[i].location)
        .unwrap_or(n - 1);
    let (l, r) = (&points[first - 1], &points[first]);
    let width = r.location - l.location;
    let alpha = (input - l.location) / width;
    let (lv, rv) = (value(first - 1), value(first));
    let lc = l.derivative * width - (rv - lv);
    let rc = -r.derivative * width + (rv - lv);
    let linear = lv + alpha * (rv - lv);
    let correction = lc + alpha * (rc - lc);
    linear + (alpha * (1.0 - alpha)) * correction
}

#[test]
fn the_splines_are_the_samplers() {
    let mut draws = Draws(4);
    let constant = CubicSpline::<usize>::Constant;
    let point = |location, value, derivative| SplinePoint {
        location,
        value,
        derivative,
    };
    let knots = |draws: &mut Draws, coordinate: usize, locations: &[f32]| {
        let points = locations
            .iter()
            .map(|&location| {
                let derivative = [0.0, 0.7, -1.3][draws.within(0, 2) as usize];
                point(
                    location,
                    constant((draws.unit() * 3.0 - 1.5) as f32),
                    derivative,
                )
            })
            .collect();
        CubicSpline::multipoint(coordinate, points).unwrap()
    };
    let twenty: Vec<f32> = (0..20u8).map(|i| f32::from(i) * 0.125 - 1.25).collect();
    let locations: [&[f32]; 9] = [
        &[0.25],
        &[-1.0, 1.0],
        &[-1.0, -0.4, 0.0, 0.3, 1.0],
        // Two points at the same place, then points out of order, then one nowhere
        &[-1.0, 0.0, 0.0, 1.0],
        &[-1.0, -1.0, 1.0, 1.0],
        &[-1.0, 0.6, 0.1, 1.0],
        &[1.0, 0.0, -1.0],
        &[-1.0, f32::NAN, 1.0],
        &twenty,
    ];
    let mut splines: Vec<CubicSpline> = locations
        .iter()
        .map(|locations| knots(&mut draws, 0, locations))
        .collect();
    // Values that are splines of the other coordinate, and of the same one
    let inner = [
        knots(&mut draws, 1, &[-0.5, 0.0, 0.5]),
        knots(&mut draws, 0, &[-1.0, 0.0, 1.0]),
        knots(&mut draws, 1, &twenty),
    ];
    splines.push(
        CubicSpline::multipoint(
            0,
            vec![
                point(-1.0, inner[0].clone(), 0.0),
                point(-0.2, constant(0.4), 0.9),
                point(0.3, inner[1].clone(), 0.0),
                point(1.0, inner[2].clone(), -0.6),
            ],
        )
        .unwrap(),
    );
    let mut inputs = vec![
        f32::NAN,
        f32::INFINITY,
        f32::NEG_INFINITY,
        0.0,
        -0.0,
        1.0e30,
    ];
    for &location in locations.iter().copied().flatten() {
        if !location.is_nan() {
            inputs.extend([location.next_down(), location, location.next_up()]);
        }
    }
    while inputs.len() < 512 {
        inputs.push((draws.unit() * 4.0 - 2.0) as f32);
    }
    // The second coordinate takes the same values in another order
    let mut others = inputs.clone();
    others.rotate_left(5);
    others.reverse();
    let coordinates: [Arc<dyn DensitySampler>; 2] = [
        Arc::new(Listed(inputs.clone())),
        Arc::new(Listed(others.clone())),
    ];
    for s in &splines {
        let sampler = SplineSampler::new(s, &coordinates).unwrap();
        let cpu = over_the_list(&sampler, inputs.len());
        for ((&a, &b), cpu) in inputs.iter().zip(&others).zip(cpu) {
            let gpu = spline(s, &[a, b]);
            assert!(same(cpu, gpu), "{s:?} at {a:?}, {b:?}: {cpu:?}, {gpu:?}");
        }
    }
}

// ---------- the carvers' sine (caves.cu, `cv_sin` and `cv_cos`) ----------

const SINE_SCALE: f64 = 10430.378350470453;

/// `__double2ll_rz`: saturating like Rust's conversion, but a NaN gives the smallest value.
fn to_long(v: f64) -> i64 {
    if v.is_nan() { i64::MIN } else { v as i64 }
}
fn cv_sin(table: &[f32], angle: f64) -> f32 {
    if angle >= 0.0 {
        table[(to_long(angle * SINE_SCALE + 0.5) & 65535) as usize]
    } else {
        -table[(to_long(-angle * SINE_SCALE + 0.5) & 65535) as usize]
    }
}
fn cv_cos(table: &[f32], angle: f64) -> f32 {
    let magnitude = if angle >= 0.0 { angle } else { -angle };
    table[(to_long(magnitude * SINE_SCALE + 16384.0 + 0.5) & 65535) as usize]
}

/// Angles of a carver, the borders between two entries of the table, and what no carver gives.
fn angles() -> Vec<f64> {
    let mut draws = Draws(5);
    let mut angles = vec![
        0.0,
        -0.0,
        f64::NAN,
        -f64::NAN,
        f64::INFINITY,
        f64::NEG_INFINITY,
        1.0e15,
        -1.0e15,
        1.0e300,
        f64::MIN_POSITIVE,
        -f64::MIN_POSITIVE,
    ];
    for _ in 0..2000 {
        let entry = f64::from(draws.within(0, 140_000));
        for border in [entry / SINE_SCALE, (entry + 0.5) / SINE_SCALE] {
            for angle in [border.next_down(), border, border.next_up()] {
                angles.extend([angle, -angle]);
            }
        }
    }
    for _ in 0..20_000 {
        let angle = draws.unit() * 40.0 - 20.0;
        // A carver's angles are floats
        angles.extend([angle, f64::from(angle as f32)]);
    }
    angles
}

#[test]
fn the_sines_of_the_carvers_are_the_games() {
    let table = trig::sine_table();
    for angle in angles() {
        let (sine, cosine) = (cv_sin(table, angle), cv_cos(table, angle));
        assert!(
            same(sine, trig::sin(angle)) && same(cosine, trig::cos(angle)),
            "{angle:?}: {sine:?} and {cosine:?}, {:?} and {:?}",
            trig::sin(angle),
            trig::cos(angle)
        );
    }
}

// ---------- the climates' distance (biomes.cu, `bi_distance_row`; locate.cu, `bl_distance`) ------

/// horizon-world, worldgen/climate/index.rs, `Parameter::distance` (26-35).
fn parameter_distance([min, max]: [i64; 2], value: i64) -> i64 {
    let above = value.wrapping_sub(max).wrapping_add(1);
    if above > 0 {
        above
    } else {
        min.wrapping_sub(value).max(0)
    }
}
/// horizon-world, worldgen/climate/index.rs, `ParameterPoint::fitness` (50-58), from the square of
/// the offset's distance.
fn fitness(intervals: &[[i64; 2]; 6], offset: i64, target: &[i64; 6]) -> i64 {
    intervals
        .iter()
        .zip(target)
        .fold(offset, |sum, (&interval, &value)| {
            let distance = parameter_distance(interval, value);
            sum.wrapping_add(distance.wrapping_mul(distance))
        })
}
/// A node of the uploaded tree: the six minimums, the six maximums, the offset.
fn row(intervals: &[[i64; 2]; 6], offset: i64) -> [i64; 13] {
    std::array::from_fn(|i| match i {
        0..=5 => intervals[i][0],
        6..=11 => intervals[i - 6][1],
        _ => offset,
    })
}
/// The two kernels' distance of a node.
fn row_distance(e: &[i64; 13], v: &[i64; 6]) -> i64 {
    let mut sum = e[12] as u64;
    for a in 0..6 {
        let above = (v[a] as u64).wrapping_sub(e[6 + a] as u64).wrapping_add(1) as i64;
        let distance = if above > 0 {
            above
        } else {
            ((e[a] as u64).wrapping_sub(v[a] as u64) as i64).max(0)
        };
        sum = sum.wrapping_add((distance as u64).wrapping_mul(distance as u64));
    }
    sum as i64
}

/// Nodes and targets around their borders, some with the largest values the quantization gives.
fn climates() -> Vec<([[i64; 2]; 6], i64, [i64; 6])> {
    let mut draws = Draws(6);
    let mut climates = Vec::new();
    for _ in 0..20_000 {
        let intervals: [[i64; 2]; 6] = std::array::from_fn(|_| {
            let (a, b) = (draws.within(-20_000, 20_000), draws.within(-20_000, 20_000));
            [i64::from(a.min(b)), i64::from(a.max(b))]
        });
        let target = std::array::from_fn(|i| {
            let [min, max] = intervals[i];
            let near = i64::from(draws.within(-2, 2));
            match draws.within(0, 9) {
                0..=2 => min + near,
                3..=5 => max + near,
                6 => i64::MIN,
                7 => i64::MAX,
                _ => i64::from(draws.within(-25_000, 25_000)),
            }
        });
        climates.push((intervals, i64::from(draws.within(0, 1000)), target));
    }
    climates
}

#[test]
fn the_distance_to_a_climate_is_the_trees() {
    // At its maximum a value is one unit away, unlike in 26.3; at its minimum it is inside
    let around = [-5, -4, 0, 7, 8, 9].map(|value| parameter_distance([-4, 8], value));
    assert_eq!(around, [1, 0, 0, 0, 1, 2]);
    for (intervals, offset, target) in climates() {
        assert_eq!(
            row_distance(&row(&intervals, offset), &target),
            fitness(&intervals, offset, &target),
            "{intervals:?}, {target:?}"
        );
    }
}

// ---------- the ores' blobs (ores.cu) ----------

/// The input of `OreFeature::blob_rows`.
#[derive(Clone, Debug)]
struct Blob {
    start: [i32; 3],
    size_xz: i32,
    size_y: i32,
    segment: f64,
    level: [i32; 2],
    spheres: Vec<[f64; 4]>,
}

/// horizon-world, worldgen/ore_feature.rs, `prune_spheres` (576-608).
fn prune_spheres(data: &mut [[f64; 4]], segment: f64) {
    let size = data.len();
    let mut max_radius = 0.0f64;
    for &[_, _, _, r] in &*data {
        if r > max_radius {
            max_radius = r;
        }
    }
    for i1 in 0..size.saturating_sub(1) {
        if data[i1][3] <= 0.0 {
            continue;
        }
        let r1 = data[i1][3];
        for i2 in i1 + 1..size {
            if data[i2][3] <= 0.0 {
                continue;
            }
            let d = (i2 - i1) as f64 * segment;
            let dr = r1 - data[i2][3];
            if dr * dr > d * d {
                if dr > 0.0 {
                    data[i2][3] = -1.0;
                } else {
                    data[i1][3] = -1.0;
                    break;
                }
            }
            if d > max_radius {
                break;
            }
        }
    }
}

/// horizon-world, worldgen/ore_feature.rs, `OreFeature::blob_rows` (287-310) with
/// `TestedColumns::new` (620-670), `sphere_box` (684-712) and `sphere_column_range` (719-742).
fn blob_rows(blob: &Blob) -> Option<Vec<u32>> {
    let mut data = blob.spheres.clone();
    prune_spheres(&mut data, blob.segment);
    let (sx, sy) = (blob.size_xz, blob.size_y);
    let [x_start, y_start, z_start] = blob.start;
    let (x_bound, z_bound) = (x_start + sx - 1, z_start + sx - 1);
    let mut low = vec![i32::MAX; (sx * sx) as usize];
    let mut high = vec![i32::MIN; (sx * sx) as usize];
    for [cx, cy, cz, r] in data {
        if r < 0.0 {
            continue;
        }
        let x_lo = ((cx - r).floor() as i32).max(x_start);
        let z_lo = ((cz - r).floor() as i32).max(z_start);
        if x_lo > x_bound || z_lo > z_bound {
            return None;
        }
        let x_hi = ((cx + r).floor() as i64).clamp(i64::from(x_lo), i64::from(x_bound)) as i32;
        let z_hi = ((cz + r).floor() as i64).clamp(i64::from(z_lo), i64::from(z_bound)) as i32;
        for x in x_lo..=x_hi {
            for z in z_lo..=z_hi {
                let dx = f64::from(x) + 0.5 - cx;
                let rem_x = r * r - dx * dx;
                if rem_x <= 0.0 {
                    continue;
                }
                let dz = f64::from(z) + 0.5 - cz;
                let rem_xz = rem_x - dz * dz;
                if rem_xz <= 0.0 {
                    continue;
                }
                let dy = rem_xz.sqrt();
                let y_lo = ((cy - 0.5 - dy).floor() as i32 + 1).max(blob.level[0]);
                let y_hi = ((cy - 0.5 + dy).ceil() as i32 - 1).min(blob.level[1]);
                if y_lo <= y_hi {
                    let index = ((x - x_start) * sx + z - z_start) as usize;
                    low[index] = low[index].min(y_lo);
                    high[index] = high[index].max(y_hi);
                }
            }
        }
    }
    let mut rows = vec![0u32; (sx * sy) as usize];
    for x in 0..sx {
        for z in 0..sx {
            let index = (x * sx + z) as usize;
            if low[index] == i32::MAX {
                continue;
            }
            for y in low[index]..=high[index] {
                let y = y - y_start;
                if y < 0 || y >= sy {
                    return None;
                }
                rows[(x * sy + y) as usize] |= 1 << z;
            }
        }
    }
    Some(rows)
}

/// `kore_blobs`, its threads one after the other between two barriers.
fn kernel_rows(blob: &Blob) -> Option<Vec<u32>> {
    let n = blob.spheres.len();
    let (sx, sy) = (blob.size_xz, blob.size_y);
    let s = blob.start;
    let mut radii: Vec<f64> = blob.spheres.iter().map(|v| v[3]).collect();
    for i1 in 0..n.saturating_sub(1) {
        let r1 = radii[i1];
        if r1 <= 0.0 {
            continue;
        }
        for j0 in (i1 + 1..n).step_by(32) {
            // The 32 threads read the radii before any of them writes one
            let before = radii.clone();
            let lane = |t: usize| {
                let i2 = j0 + t;
                if i2 >= n || before[i2] <= 0.0 {
                    return (false, false);
                }
                let d = (i2 - i1) as f64 * blob.segment;
                let dr = r1 - before[i2];
                let further = dr * dr > d * d;
                (further && dr > 0.0, further && dr <= 0.0)
            };
            let first_mine = (0..32).find(|&t| lane(t).1).unwrap_or(32);
            for t in 0..first_mine {
                if lane(t).0 {
                    radii[j0 + t] = -1.0;
                }
            }
            if first_mine < 32 {
                radii[i1] = -1.0;
                break;
            }
        }
    }
    let (xb, zb) = (s[0] + sx - 1, s[2] + sx - 1);
    let mut low = vec![i32::MAX; (sx * sx) as usize];
    let mut high = vec![i32::MIN; (sx * sx) as usize];
    for (&[cx, cy, cz, _], &r) in blob.spheres.iter().zip(&radii) {
        if r < 0.0 {
            continue;
        }
        let xl = ((cx - r).floor() as i32).max(s[0]);
        let zl = ((cz - r).floor() as i32).max(s[2]);
        if xl > xb || zl > zb {
            return None;
        }
        let nx = ((cx + r).floor() as i32).max(xl).min(xb) - xl + 1;
        let nz = ((cz + r).floor() as i32).max(zl).min(zb) - zl + 1;
        for k in 0..nx * nz {
            let (x, z) = (xl + k / nz, zl + k % nz);
            let dx = (f64::from(x) + 0.5) - cx;
            let rx = r * r - dx * dx;
            if rx <= 0.0 {
                continue;
            }
            let dz = (f64::from(z) + 0.5) - cz;
            let rxz = rx - dz * dz;
            if rxz <= 0.0 {
                continue;
            }
            let (dy, middle) = (rxz.sqrt(), cy - 0.5);
            let lo = ((middle - dy).floor() as i32 + 1).max(blob.level[0]);
            let hi = ((middle + dy).ceil() as i32 - 1).min(blob.level[1]);
            if lo > hi {
                continue;
            }
            let column = ((x - s[0]) * sx + (z - s[2])) as usize;
            low[column] = low[column].min(lo);
            high[column] = high[column].max(hi);
        }
    }
    if low
        .iter()
        .zip(&high)
        .any(|(&lo, &hi)| lo != i32::MAX && (lo < s[1] || hi - s[1] >= sy))
    {
        return None;
    }
    Some(
        (0..sx * sy)
            .map(|r| {
                let (x, y) = (r / sy, s[1] + r % sy);
                (0..sx).fold(0u32, |bits, z| {
                    let column = (x * sx + z) as usize;
                    bits | u32::from(low[column] <= y && y <= high[column]) << z
                })
            })
            .collect(),
    )
}

/// Blobs as `OreFeature` draws them (its `blob`, `spheres`, `Blob::ends` and `Blob::segment`, with
/// the draws of this test), high and low enough to be cut by the level, then blobs it never draws:
/// spheres on the borders of cells, equal radii, a segment of zero, spheres out of the box.
fn blobs() -> Vec<Blob> {
    let mut draws = Draws(7);
    let mut blobs = Vec::new();
    for k in 0..1500 {
        let size = if k < 64 { k + 1 } else { draws.within(1, 64) };
        let origin = [
            draws.within(-300, 300),
            draws.within(-72, 326),
            draws.within(-300, 300),
        ];
        let direction = f64::from(draws.unit() as f32 * std::f32::consts::PI);
        let spread = f64::from(size as f32 / 8.0);
        let max_radius = ((size as f32 / 16.0 * 2.0 + 1.0) / 2.0).ceil() as i32;
        let ys = [0; 2].map(|_| f64::from(origin[1] + draws.within(0, 2) - 2));
        let (ox, oz) = (f64::from(origin[0]), f64::from(origin[2]));
        let xs = [ox + direction.sin() * spread, ox - direction.sin() * spread];
        let zs = [oz + direction.cos() * spread, oz - direction.cos() * spread];
        let spheres = (0..size)
            .map(|i| {
                let step = i as f32 / size as f32;
                let along = |[a, b]: [f64; 2]| a + f64::from(step) * (b - a);
                let ss = draws.unit() * f64::from(size) / 16.0;
                let sine = trig::sin(f64::from(std::f32::consts::PI * step));
                let r = (f64::from(sine + 1.0) * ss + 1.0) / 2.0;
                [along(xs), along(ys), along(zs), r]
            })
            .collect();
        let [dx, dy, dz] = [xs, ys, zs].map(|[a, b]| b - a);
        let reach = spread.ceil() as i32 + max_radius;
        blobs.push(Blob {
            start: [
                origin[0] - reach,
                origin[1] - 2 - max_radius,
                origin[2] - reach,
            ],
            size_xz: 2 * reach,
            size_y: 2 * (2 + max_radius),
            segment: (dx * dx + dy * dy + dz * dz).sqrt() / f64::from(size),
            level: [-64, 319],
            spheres,
        });
    }
    for k in 0..1500 {
        let (size_xz, size_y) = (draws.within(2, 26), draws.within(2, 14));
        let start = [
            draws.within(-40, 40),
            draws.within(-70, 320),
            draws.within(-40, 40),
        ];
        // Halves and quarters: many centres, radii and distances fall on a border
        let quarter = |draws: &mut Draws, low: i32, high: i32| {
            f64::from(draws.within(4 * low, 4 * high)) / 4.0
        };
        let margin = i32::from(k % 3 == 0) * 3;
        let spheres = (0..draws.within(1, 64))
            .map(|_| {
                [
                    quarter(&mut draws, start[0] - margin, start[0] + size_xz + margin),
                    quarter(&mut draws, start[1] + 1, start[1] + size_y - 1),
                    quarter(&mut draws, start[2] - margin, start[2] + size_xz + margin),
                    quarter(&mut draws, 0, 3),
                ]
            })
            .collect();
        blobs.push(Blob {
            start,
            size_xz,
            size_y,
            segment: f64::from(draws.within(0, 8)) / 8.0,
            level: [-64, 319],
            spheres,
        });
    }
    blobs
}

#[test]
fn the_ores_cells_are_the_features() {
    let (mut placed, mut outside) = (0, 0);
    for blob in blobs() {
        let cpu = blob_rows(&blob);
        match &cpu {
            Some(rows) => placed += u32::from(rows.iter().any(|&bits| bits != 0)),
            None => outside += 1,
        }
        assert_eq!(cpu, kernel_rows(&blob), "{blob:?}");
    }
    // Both answers were met, or the comparison says nothing
    assert!(
        placed > 1000 && outside > 50,
        "{placed} blobs, {outside} out of their box"
    );
}

// ---------- graphs whose generated source is compiled, then run on a card ----------

/// A graph under construction.
#[derive(Default)]
struct Draft(DensityGraph);
impl Draft {
    fn add(&mut self, node: GraphNode) -> FunctionId {
        self.0.insert(node).unwrap()
    }
    fn gradient(
        &mut self,
        axis: Axis,
        tiling: TilingMode,
        [from, to]: [i32; 2],
        [low, high]: [f32; 2],
    ) -> FunctionId {
        self.add(GraphNode::Gradient {
            axis,
            tiling,
            from,
            to,
            low,
            high,
        })
    }
    fn binary(&mut self, kind: GraphBinary, left: FunctionId, right: FunctionId) -> FunctionId {
        self.add(GraphNode::Binary { kind, left, right })
    }
    fn upscale(&mut self, input: FunctionId, axes: [UpscaleAxis; 3]) -> FunctionId {
        self.add(GraphNode::Upscale { input, axes })
    }
    /// A density that reads X and Z and repeats itself nowhere near.
    fn plane(&mut self) -> FunctionId {
        let x = self.gradient(Axis::X, TilingMode::Repeat, [-3, 10], [-1.0, 0.7]);
        let z = self.gradient(Axis::Z, TilingMode::MirroredRepeat, [5, -12], [0.9, -1.1]);
        let product = self.binary(GraphBinary::Multiply, x, z);
        let far = self.gradient(Axis::X, TilingMode::MirroredRepeat, [0, 57], [0.0, 0.31]);
        self.binary(GraphBinary::Add, product, far)
    }
    /// The same along the three axes.
    fn rough(&mut self) -> FunctionId {
        let plane = self.plane();
        let y = self.gradient(Axis::Y, TilingMode::MirroredRepeat, [2, 19], [0.9, -1.1]);
        let product = self.binary(GraphBinary::Multiply, plane, y);
        let far = self.gradient(Axis::Y, TilingMode::ClampToEdge, [-40, 70], [0.6, -0.8]);
        self.binary(GraphBinary::Subtract, product, far)
    }
}

/// The nodes 26.4 brings or changes, in graphs that read every axis.
pub(crate) fn graphs() -> Vec<(&'static str, DensityGraph, FunctionId)> {
    use UpscaleMode::*;
    let mut graphs = Vec::new();
    let mut graph = |name, build: &dyn Fn(&mut Draft) -> FunctionId| {
        let mut draft = Draft::default();
        let root = build(&mut draft);
        graphs.push((name, draft.0, root));
    };
    graph("gradients of every tiling", &|g| g.rough());
    graph("an interpolation of 4 and 8", &|g| {
        let input = g.rough();
        g.add(GraphNode::Interpolated { input, xz: 4, y: 8 })
    });
    graph("a linear upscale of 8, 4, 8", &|g| {
        let input = g.rough();
        g.upscale(input, linear([8, 4, 8]))
    });
    graph("a linear upscale of 16, 1, 16", &|g| {
        let input = g.rough();
        g.upscale(input, linear([16, 1, 16]))
    });
    graph("a linear upscale of 3, 5, 7", &|g| {
        let input = g.rough();
        g.upscale(input, linear([3, 5, 7]))
    });
    graph("upscales of mixed modes", &|g| {
        let input = g.rough();
        let first = [InterpolateCubic, InterpolateCosine, BSplineCubic];
        let second = [NearestNeighbor, InterpolateLinear, InterpolateCubic];
        let third = [BSplineCubic, NearestNeighbor, InterpolateLinear];
        let a = g.upscale(input, upscale(first, [4, 8, 5]));
        let b = g.upscale(input, upscale(second, [3, 4, 16]));
        let c = g.upscale(input, upscale(third, [8, 2, 4]));
        let sum = g.binary(GraphBinary::Add, a, b);
        g.binary(GraphBinary::Subtract, sum, c)
    });
    graph("upscales of columns", &|g| {
        let (plane, rough) = (g.plane(), g.rough());
        let a = g.upscale(plane, linear([16, 1, 16]));
        let b = g.upscale(plane, upscale([BSplineCubic; 3], [8, 4, 8]));
        let c = g.upscale(plane, upscale([InterpolateCosine; 3], [4, 4, 4]));
        let sum = g.binary(GraphBinary::Add, a, b);
        let sum = g.binary(GraphBinary::Subtract, sum, c);
        g.binary(GraphBinary::Add, sum, rough)
    });
    graph("an upscale of upscales", &|g| {
        let (plane, rough) = (g.plane(), g.rough());
        let columns = g.upscale(plane, linear([16, 1, 16]));
        let inner = [InterpolateCosine, InterpolateLinear, InterpolateCubic];
        let inner = g.upscale(rough, upscale(inner, [8, 4, 8]));
        let sum = g.binary(GraphBinary::Add, columns, inner);
        let outer = g.upscale(sum, linear([4, 8, 4]));
        let steps = g.upscale(rough, linear([3, 4, 5]));
        let steps = g.upscale(steps, linear([8, 4, 8]));
        g.binary(GraphBinary::Subtract, outer, steps)
    });
    graph("clamps and a spline", &|g| {
        let (plane, rough) = (g.plane(), g.rough());
        let both = g.add(GraphNode::Clamp {
            input: rough,
            min: -0.5,
            max: 0.25,
        });
        let below = g.add(GraphNode::Clamp {
            input: plane,
            min: -100.0,
            max: 0.0,
        });
        let point = |location, value, derivative| SplinePoint {
            location,
            value,
            derivative,
        };
        let inner = CubicSpline::multipoint(
            plane,
            vec![
                point(-0.5, CubicSpline::Constant(0.2), 0.0),
                point(0.1, CubicSpline::Constant(-0.7), 0.4),
                point(0.8, CubicSpline::Constant(0.5), -0.3),
            ],
        );
        let spline = CubicSpline::multipoint(
            rough,
            vec![
                point(-0.6, CubicSpline::Constant(1.0), 0.3),
                point(-0.1, inner.unwrap(), 0.0),
                point(0.2, CubicSpline::Constant(-0.4), 1.1),
                point(0.7, CubicSpline::Constant(0.9), 0.0),
            ],
        );
        let spline = g.add(GraphNode::Spline(spline.unwrap()));
        let sum = g.binary(GraphBinary::Add, both, below);
        g.binary(GraphBinary::Add, sum, spline)
    });
    // Intervals whose constants the driver sums wrongly when it is left to do it (`folds`)
    let mut interval = |name, [from, to]: [f32; 2], values: [f32; 2], derivatives: [f32; 2]| {
        graph(name, &|g| {
            let rough = g.rough();
            let points = [from, to].into_iter().zip(values).zip(derivatives);
            let points = points.map(|((location, value), derivative)| SplinePoint {
                location,
                value: CubicSpline::Constant(value),
                derivative,
            });
            let spline = CubicSpline::multipoint(rough, points.collect());
            g.add(GraphNode::Spline(spline.unwrap()))
        });
    };
    interval(
        "a spline of ties, rising",
        [-0.5, -0.1],
        [-0.7, 0.2],
        [0.7, -0.1],
    );
    interval(
        "a spline of ties, falling",
        [-0.4, -0.1],
        [0.6, -0.8],
        [-1.0, 0.3],
    );
    graphs
}

/// `codegen` writes every one of these graphs, without NVRTC or a card.
#[test]
fn the_nodes_of_26_4_have_a_translation() {
    for (name, graph, root) in graphs() {
        let compiler = DensityCompiler::new(graph);
        let program = codegen::generate(&compiler, root, 0, [32; 3], [16, 32, 16]);
        assert!(program.is_ok(), "{name}: {:?}", program.err());
    }
}

/// The kernels themselves, on a CUDA device.
#[cfg(feature = "cuda")]
mod on_the_card {
    use super::*;
    use crate::cuda::driver::{CudaContext, CudaModule, CudaSlice, CudaStream, PushKernelArg};
    use crate::{OreBlob, OreGpu, Volume, config, context, load_module};

    fn module(ctx: &Arc<CudaContext>, source: &str) -> Arc<CudaModule> {
        let (major, minor) = ctx.compute_capability().unwrap();
        let arch: &'static str = Box::leak(format!("sm_{major}{minor}").into_boxed_str());
        load_module(ctx, source, arch).unwrap()
    }

    /// A program on the card: its block grid at any origin.
    struct Card {
        volume: Volume,
        stream: Arc<CudaStream>,
        memory: CudaSlice<f32>,
        blocks: usize,
    }
    impl Card {
        fn new(program: codegen::Program) -> Self {
            let ctx = context().unwrap();
            let (major, minor) = ctx.compute_capability().unwrap();
            let arch: &'static str = Box::leak(format!("sm_{major}{minor}").into_boxed_str());
            let stream = ctx.new_stream().unwrap();
            let memory = stream.alloc_zeros::<f32>(program.size).unwrap();
            let blocks = program.grids[0].n();
            Self {
                volume: Volume::load(&ctx, arch, program).unwrap(),
                stream,
                memory,
                blocks,
            }
        }
        fn grid(&mut self, min: [i32; 3]) -> Vec<f32> {
            self.volume
                .grid(&self.stream, &mut self.memory, min)
                .unwrap();
            self.stream.synchronize().unwrap();
            self.stream
                .clone_dtoh(&self.memory.slice(0..self.blocks))
                .unwrap()
        }
    }

    #[test]
    #[ignore = "needs a CUDA device"]
    fn every_mode_of_an_upscale_hashes_as_in_the_game() {
        let hash = matrix_hash(|axes| {
            let mut g = Draft::default();
            let ramp = [Axis::X, Axis::Y, Axis::Z]
                .map(|axis| g.gradient(axis, TilingMode::ClampToEdge, [0, 4], [0.0, 1.0]));
            let sum = g.binary(GraphBinary::Add, ramp[0], ramp[1]);
            let sum = g.binary(GraphBinary::Add, sum, ramp[2]);
            let root = g.upscale(sum, axes);
            let compiler = DensityCompiler::new(g.0);
            let program = codegen::generate(&compiler, root, 0, MATRIX_SIZES, [1; 3]).unwrap();
            Card::new(program).grid(MATRIX_ORIGIN)
        });
        assert_eq!(hash, MATRIX_HASH);
    }

    /// The generated source of each graph gives, over regions of 2 x 2 chunks, the densities the
    /// CPU samples chunk by chunk.
    #[test]
    #[ignore = "needs a CUDA device"]
    fn the_nodes_of_26_4_give_the_volumes_of_the_cpu() {
        let sizes = [32, 32, 32];
        for (name, graph, root) in graphs() {
            let mut compiler = DensityCompiler::new(graph);
            let program = codegen::generate(&compiler, root, 0, sizes, [16, 32, 16]).unwrap();
            let sampler = compiler.get_sampler(root).unwrap();
            let mut context = SamplerContext::default();
            let mut card = Card::new(program);
            for min in [[-32, -64, 16], [0, 0, 0], [48, -32, -96], [-512, 32, 992]] {
                let region = card.grid(min);
                for (cx, cz) in [(0, 0), (0, 1), (1, 0), (1, 1)] {
                    let corner = [min[0] + 16 * cx, min[1], min[2] + 16 * cz];
                    let volume = DensityVolume::new([16, sizes[1], 16], corner, [1; 3]).unwrap();
                    let mut cpu = vec![0.0; volume.size()];
                    sampler
                        .sample_volume(&mut context, &mut cpu, volume)
                        .unwrap();
                    for (i, cpu) in cpu.into_iter().enumerate() {
                        let (column, y) = (i as i32 / sizes[1], i as i32 % sizes[1]);
                        let (x, z) = (cx * 16 + column / 16, cz * 16 + column % 16);
                        let gpu = region[((x * sizes[2] + z) * sizes[1] + y) as usize];
                        assert!(
                            same(cpu, gpu),
                            "{name}, block {:?}: the CPU gives {cpu:?}, the card {gpu:?}",
                            [min[0] + x, min[1] + y, min[2] + z]
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[ignore = "needs a CUDA device"]
    fn the_sines_of_the_carvers_are_the_games() {
        const KERNEL: &str = r#"
extern "C" __global__ void t_sines(const float *T, const double *A, float *OUT, int n) {
  int i = blockIdx.x * blockDim.x + threadIdx.x;
  if (i >= n) return;
  OUT[2 * i] = cv_sin(T, A[i]);
  OUT[2 * i + 1] = cv_cos(T, A[i]);
}
"#;
        let angles = angles();
        let ctx = context().unwrap();
        let module = module(&ctx, &format!("{}{KERNEL}", include_str!("caves.cu")));
        let kernel = module.load_function("t_sines").unwrap();
        let st = ctx.new_stream().unwrap();
        let table = st.clone_htod(trig::sine_table()).unwrap();
        let given = st.clone_htod(&angles).unwrap();
        let mut out = st.alloc_zeros::<f32>(2 * angles.len()).unwrap();
        let n = angles.len() as i32;
        let mut launch = st.launch_builder(&kernel);
        launch.arg(&table).arg(&given).arg(&mut out).arg(&n);
        unsafe { launch.launch(config(angles.len())) }.unwrap();
        st.synchronize().unwrap();
        let out = st.clone_dtoh(&out).unwrap();
        for (angle, [sine, cosine]) in angles.iter().zip(out.as_chunks::<2>().0) {
            assert!(
                same(*sine, trig::sin(*angle)) && same(*cosine, trig::cos(*angle)),
                "{angle:?}: {sine:?} and {cosine:?}"
            );
        }
    }

    #[test]
    #[ignore = "needs a CUDA device"]
    fn the_distance_to_a_climate_is_the_trees() {
        let climates = climates();
        let nodes: Vec<i64> = climates
            .iter()
            .flat_map(|(intervals, offset, _)| row(intervals, *offset))
            .collect();
        let targets: Vec<i64> = climates.iter().flat_map(|climate| climate.2).collect();
        // The kernels need the climate's fields, of any density
        let mut g = Draft::default();
        let root = g.rough();
        let compiler = DensityCompiler::new(g.0);
        let sources = [
            (
                "bi_distance",
                codegen::generate_biomes(&compiler, [root; 6], 0).unwrap(),
            ),
            (
                "bl_distance",
                codegen::generate_locate(&compiler, [root; 6], 0).unwrap(),
            ),
        ];
        let ctx = context().unwrap();
        for (function, source) in sources {
            let kernel = format!(
                r#"
extern "C" __global__ void t_distances(const long long *E, const long long *V, long long *OUT, int n) {{
  int i = blockIdx.x * blockDim.x + threadIdx.x;
  if (i < n) OUT[i] = {function}(E, i, V + 6 * (size_t)i);
}}
"#
            );
            let module = module(&ctx, &format!("{source}{kernel}"));
            let kernel = module.load_function("t_distances").unwrap();
            let st = ctx.new_stream().unwrap();
            let (e, v) = (
                st.clone_htod(&nodes).unwrap(),
                st.clone_htod(&targets).unwrap(),
            );
            let mut out = st.alloc_zeros::<i64>(climates.len()).unwrap();
            let n = climates.len() as i32;
            let mut launch = st.launch_builder(&kernel);
            launch.arg(&e).arg(&v).arg(&mut out).arg(&n);
            unsafe { launch.launch(config(climates.len())) }.unwrap();
            st.synchronize().unwrap();
            let out = st.clone_dtoh(&out).unwrap();
            for ((intervals, offset, target), distance) in climates.iter().zip(out) {
                assert_eq!(
                    distance,
                    fitness(intervals, *offset, target),
                    "{function}: {intervals:?}, {target:?}"
                );
            }
        }
    }

    #[test]
    #[ignore = "needs a CUDA device"]
    fn the_ores_cells_are_the_features() {
        let ores = OreGpu::load().unwrap();
        for blobs in blobs().chunks(200) {
            let mut spheres = Vec::new();
            let batch: Vec<OreBlob> = blobs
                .iter()
                .map(|blob| {
                    let first = spheres.len() as u32;
                    spheres.extend_from_slice(&blob.spheres);
                    OreBlob {
                        first,
                        count: blob.spheres.len() as u32,
                        start: blob.start,
                        size_xz: blob.size_xz,
                        size_y: blob.size_y,
                        segment: blob.segment,
                        level: blob.level,
                    }
                })
                .collect();
            let mut job = ores.submit(&batch, &spheres).unwrap();
            assert!(ores.wait(&mut job));
            for (i, blob) in blobs.iter().enumerate() {
                assert_eq!(
                    ores.rows(&job, i).map(<[u32]>::to_vec),
                    blob_rows(blob),
                    "{blob:?}"
                );
            }
            ores.finish(job);
        }
    }
}
