//! Rain and snow columns around the camera (`WeatherEffectRenderer`).
//!
//! Vanilla draws each column as one camera-facing quad whose texture
//! coordinates run past 0..1 (`v` advances a quarter of the texture per block,
//! so `rain.png` repeats every 4 blocks) and relies on a repeating sampler.
//! The live renderer repeats UVs inside the atlas sprite in its shader, using
//! cached coordinate-only [`Parameters`]. The reference [`tile`] path splits
//! at whole repeats and remains available for CPU callers and parity probes.
//!
//! A client mod's [`Storm`] (`sky_environment`'s `density` and `wind`) draws more layers of
//! quads a column and leans and speeds them up, all on the CPU ([`storm_vertices`]): the shader
//! is vanilla's, and [`Storm::VANILLA`] emits vanilla's quads.
use horizon_core::random::{LegacyRandom, RandomSource};

/// `WeatherEffectRenderer.ColumnInstance`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Column {
    pub x: i32,
    pub z: i32,
    pub bottom_y: i32,
    pub top_y: i32,
    pub u_offset: f32,
    pub v_offset: f32,
    /// Vanilla packed light (`LightCoordsUtil.pack`: block << 4 | sky << 20).
    pub light_coords: i32,
}

/// One vertex of a column quad, in vanilla's emission order.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ColumnVertex {
    /// Camera-relative position.
    pub pos: [f32; 3],
    /// Texture coordinates before wrapping (the sampler repeats).
    pub uv: [f32; 2],
    /// ARGB (`ARGB.white(alpha)`).
    pub color: u32,
    pub light_coords: i32,
}

/// The random seed of a column (`extractRenderState`).
pub fn column_seed(x: i32, z: i32) -> i32 {
    (x.wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971)))
        ^ (z.wrapping_mul(z)
            .wrapping_mul(418_711)
            .wrapping_add(z.wrapping_mul(13761)))
}

/// The column's random source, seeded as `random.setSeed(seed)`.
pub fn column_random(x: i32, z: i32) -> LegacyRandom {
    LegacyRandom::new(i64::from(column_seed(x, z)))
}

/// Coordinate-only random values. Keep the snow bases as doubles: rounding them
/// before adding the float drift changes vanilla's UVs at rounding boundaries.
#[derive(Clone, Copy, Debug)]
pub struct Parameters {
    pub rain_speed: f32,
    pub rain_tick_offset: f32,
    pub snow_base: [f64; 2],
    pub snow_drift: [f32; 2],
}
impl Parameters {
    pub fn new(x: i32, z: i32) -> Self {
        let rain_speed = 3.0 + column_random(x, z).next_float();
        let mut random = column_random(x, z);
        let u = random.next_double();
        let du = random.next_gaussian() as f32;
        let v = random.next_double();
        let dv = random.next_gaussian() as f32;
        Self {
            rain_speed,
            rain_tick_offset: (x
                .wrapping_mul(x)
                .wrapping_mul(3121)
                .wrapping_add(x.wrapping_mul(45_238_971))
                .wrapping_add(z.wrapping_mul(z).wrapping_mul(418_711))
                .wrapping_add(z.wrapping_mul(13761))
                & 255) as f32,
            snow_base: [u, v],
            snow_drift: [du, dv],
        }
    }

    /// CPU reference for fixtures and GPU differential tests. The public random
    /// source helpers below retain their original draw/advancement semantics.
    #[allow(clippy::too_many_arguments)]
    pub fn column(
        self,
        snow: bool,
        ticks: i64,
        x: i32,
        bottom_y: i32,
        top_y: i32,
        z: i32,
        light_coords: i32,
        partial: f32,
    ) -> Column {
        let time = (ticks & 131_071) as f32 + partial;
        let (u_offset, v_offset, light_coords) = if snow {
            let u = (self.snow_base[0] + f64::from(time * 0.01 * self.snow_drift[0])) as f32;
            let v = (self.snow_base[1] + f64::from(time * self.snow_drift[1] * 0.001)) as f32;
            let fall = -((ticks & 511) as f32 + partial) / 512.0;
            let (block, sky) = (light_coords >> 4 & 15, light_coords >> 20 & 15);
            (
                u,
                fall + v,
                ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20,
            )
        } else {
            let offset = -(((ticks & 131_071) as f32 + self.rain_tick_offset) + partial) / 32.0
                * self.rain_speed;
            (0.0, offset % 32.0, light_coords)
        };
        Column {
            x,
            z,
            bottom_y,
            top_y,
            u_offset,
            v_offset,
            light_coords,
        }
    }
}

/// Direct-mapped 32x32 cache: at most 1024 coordinate keys, including after
/// teleports or radius changes. Full keys disambiguate collisions and wrapping.
/// Nothing world-dependent is cached, so dimension/biome/pack changes need no
/// invalidation; the caller still samples heights, precipitation and light.
pub struct ParameterCache {
    entries: Box<[Option<((i32, i32), Parameters)>]>,
}
impl Default for ParameterCache {
    fn default() -> Self {
        Self {
            entries: vec![None; 32 * 32].into_boxed_slice(),
        }
    }
}
impl ParameterCache {
    pub fn get(&mut self, x: i32, z: i32) -> Parameters {
        let index = ((z as u32 & 31) * 32 + (x as u32 & 31)) as usize;
        let entry = &mut self.entries[index];
        if let Some((key, parameters)) = entry
            && *key == (x, z)
        {
            return *parameters;
        }
        let parameters = Parameters::new(x, z);
        *entry = Some(((x, z), parameters));
        parameters
    }
}

/// One unsplit camera-relative weather vertex. UV animation and atlas-local
/// repetition happen in the weather shader, rather than rebuilding tiled quads.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Vertex {
    pub pos: [f32; 3],
    pub uv: [f32; 2],
    pub rect: [f32; 4],
    pub animation: [f32; 4],
    pub bases: [u32; 4],
    pub color: u32,
    pub light: u32,
    pub snow: u32,
}

/// Current ticks are masked on the CPU before conversion to float, including
/// negative/large tick values. Do not use the renderer's unbounded game_time.
#[repr(C)]
#[derive(Clone, Copy, Debug, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Time {
    pub values: [f32; 4],
}
impl Time {
    pub fn new(ticks: i64, partial: f32) -> Self {
        Self {
            values: [(ticks & 131_071) as f32, (ticks & 511) as f32, partial, 0.0],
        }
    }
}

/// Emit a single quad, retaining column_quad's position, fade, UV rounding and
/// light semantics. The zero phase leaves the shader to animate both UV axes.
pub fn vertices(
    column: &Column,
    parameters: Parameters,
    snow: bool,
    camera: [f64; 3],
    radius: i32,
    intensity: f32,
    rect: [f32; 4],
) -> [Vertex; 4] {
    let quad = column_quad(
        column,
        camera,
        if snow { 0.8 } else { 1.0 },
        radius,
        intensity,
    );
    let lc = column.light_coords;
    let light = ((lc >> 20 & 15) * 16) as u32 | (((lc >> 4 & 15) * 16) as u32) << 8;
    let [u, v] = parameters.snow_base.map(f64::to_bits);
    quad.map(|q| Vertex {
        pos: q.pos,
        uv: q.uv,
        rect,
        animation: [
            parameters.rain_speed,
            parameters.rain_tick_offset,
            parameters.snow_drift[0],
            parameters.snow_drift[1],
        ],
        bases: [u as u32, (u >> 32) as u32, v as u32, (v >> 32) as u32],
        color: q.color,
        light,
        snow: u32::from(snow),
    })
}

/// The densest fall a client mod may ask for (`sky_environment`'s `density`): four times
/// vanilla's heaviest, so at most four quads a column.
pub const MAX_DENSITY: f32 = 4.0;
/// The most layers of quads a column draws: one for each whole step of [`MAX_DENSITY`].
pub const MAX_LAYERS: usize = 4;
/// How far rain leans at full wind: blocks sideways for each block of fall.
const RAIN_SLANT: f32 = 0.4;
/// How far snow leans at full wind: lighter, it is carried further than rain.
const SNOW_SLANT: f32 = 1.0;
/// How much faster rain's streaks run at full wind: 1.5 times vanilla's.
const RAIN_SPEEDUP: f32 = 0.5;
/// How much faster snow falls at full wind, in vanilla's falls (1/512 of the texture a tick):
/// four times vanilla's.
const SNOW_SPEEDUP: f32 = 3.0;
/// A layer fainter than this would round to no alpha at all and is not drawn.
const MIN_LAYER_WEIGHT: f32 = 1.0 / 255.0;
/// Where each layer's quads stand from the column's centre, in blocks (x, z). Layer 0 is
/// vanilla's; the others stay within the half block [`column_bounds`] pads for.
const LAYER_OFFSETS: [[f32; 2]; MAX_LAYERS] =
    [[0.0, 0.0], [0.375, -0.25], [-0.25, 0.375], [-0.375, -0.375]];

/// A client mod's storm for one frame (`sky_environment`'s `density` and `wind`), as the
/// weather renderer draws it. [`Storm::VANILLA`] draws vanilla's quads bit for bit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Storm {
    /// How many times vanilla's heaviest fall: 1 to [`MAX_DENSITY`]. Each whole step past 1
    /// draws another layer of quads in every column, the last one as faint as the fraction.
    pub density: f32,
    /// Where the wind blows to, east (+x) and south (+z); its length is the strength, 0 (still
    /// air) to 1 (a gale). Rain and snow lean into it and fall faster.
    pub wind: [f32; 2],
}
impl Default for Storm {
    fn default() -> Self {
        Self::VANILLA
    }
}
impl Storm {
    /// Vanilla's weather: one layer, no wind.
    pub const VANILLA: Self = Self {
        density: 1.0,
        wind: [0.0, 0.0],
    };

    /// A storm from what a mod asked for: a density that isn't finite draws 1, others are
    /// clamped to 1..=[`MAX_DENSITY`]; a wind with a part that isn't finite is still air, and
    /// one longer than 1 is shortened to 1 in the same direction.
    pub fn new(density: f32, wind: [f32; 2]) -> Self {
        let density = if density.is_finite() {
            density.clamp(1.0, MAX_DENSITY)
        } else {
            1.0
        };
        let wind = if wind.iter().all(|w| w.is_finite()) {
            let length = wind[0].hypot(wind[1]);
            if length > 1.0 {
                wind.map(|w| w / length)
            } else {
                wind
            }
        } else {
            [0.0; 2]
        };
        Self { density, wind }
    }

    /// The wind's strength, 0 to 1.
    pub fn strength(self) -> f32 {
        self.wind[0].hypot(self.wind[1]).min(1.0)
    }

    /// How many layers of quads each column draws: 1 for vanilla's, up to [`MAX_LAYERS`].
    pub fn layers(self) -> usize {
        (self.density.ceil() as usize).clamp(1, MAX_LAYERS)
    }

    /// How opaque layer `layer` is, times the rain level: 1 for every whole step of the density,
    /// the fraction for the last, 0 past it. Layer 0 is always 1.
    pub fn layer_weight(self, layer: usize) -> f32 {
        if layer == 0 {
            return 1.0;
        }
        (self.density - layer as f32).clamp(0.0, 1.0)
    }

    /// How far a streak leans, in blocks (x, z) sideways for each block above the camera: into
    /// the wind above it and with the wind below it, so that the fall around the camera's eyes
    /// stays where vanilla draws it. Zero without wind.
    pub fn slant(self, snow: bool) -> [f32; 2] {
        let lean = if snow { SNOW_SLANT } else { RAIN_SLANT };
        self.wind.map(|w| -w * lean)
    }

    /// `parameters` falling as fast as this wind blows them: at full strength rain's streaks run
    /// 1.5 times as fast and snow falls 4 times as fast (its downward drift grows; the sideways
    /// one stays). Unchanged without wind.
    pub fn faster(self, parameters: Parameters, snow: bool) -> Parameters {
        let strength = self.strength();
        if strength == 0.0 {
            return parameters;
        }
        let mut faster = parameters;
        if snow {
            // The shader adds `time * drift * 0.001` to v, and vanilla's fall is 1/512 a tick
            // downward (v decreasing): this much more drift adds SNOW_SPEEDUP falls.
            faster.snow_drift[1] -= SNOW_SPEEDUP * strength / 512.0 / 0.001;
        } else {
            faster.rain_speed *= 1.0 + RAIN_SPEEDUP * strength;
        }
        faster
    }

    /// The camera-relative box [`column_bounds`] made for a column, widened to hold its quads
    /// leant by the wind (snow's lean, the larger, so that it holds rain too).
    pub fn bounds(self, (lo, hi): ([f32; 3], [f32; 3])) -> ([f32; 3], [f32; 3]) {
        let slant = self.slant(true);
        if slant == [0.0; 2] {
            return (lo, hi);
        }
        let (mut lo, mut hi) = (lo, hi);
        for (axis, lean) in [(0, slant[0]), (2, slant[1])] {
            let (a, b) = (lean * lo[1], lean * hi[1]);
            lo[axis] += a.min(b).min(0.0);
            hi[axis] += a.max(b).max(0.0);
        }
        (lo, hi)
    }
}

impl Parameters {
    /// The parameters of a column's extra layer `layer` (1 and up): the column's own, moved
    /// along by a fixed step for each layer so that its streaks and flakes don't line up with
    /// the layer before. Rain's speed stays in vanilla's 3..4 and snow's bases in 0..1.
    pub fn layer(self, layer: usize) -> Self {
        let k = layer as f32;
        let shift = |base: f64, step: f64| (base + step * layer as f64).fract();
        Self {
            rain_speed: 3.0 + (self.rain_speed - 3.0 + 0.618_034 * k).fract(),
            rain_tick_offset: (self.rain_tick_offset + 97.0 * k) % 256.0,
            snow_base: [
                shift(self.snow_base[0], 0.381_966_011_250_105),
                shift(self.snow_base[1], 0.618_033_988_749_895),
            ],
            snow_drift: if layer % 2 == 1 {
                self.snow_drift.map(|d| -d)
            } else {
                self.snow_drift
            },
        }
    }
}

/// [`vertices`] for a column in `storm`: one quad for each of the storm's layers, handed to
/// `emit` in order. Layer 0 is the column's own quad, the others stand a little aside with
/// their own [`Parameters::layer`] and an alpha times their [`Storm::layer_weight`]; with wind
/// every quad leans ([`Storm::slant`]) and falls faster ([`Storm::faster`]).
/// [`Storm::VANILLA`] emits exactly [`vertices`].
#[allow(clippy::too_many_arguments)]
pub fn storm_vertices(
    column: &Column,
    parameters: Parameters,
    snow: bool,
    camera: [f64; 3],
    radius: i32,
    intensity: f32,
    rect: [f32; 4],
    storm: Storm,
    mut emit: impl FnMut([Vertex; 4]),
) {
    let slant = storm.slant(snow);
    let leans = slant != [0.0; 2];
    for (layer, offset) in LAYER_OFFSETS.iter().enumerate().take(storm.layers()) {
        let weight = storm.layer_weight(layer);
        if weight < MIN_LAYER_WEIGHT {
            continue;
        }
        let (parameters, intensity) = if layer == 0 {
            (parameters, intensity)
        } else {
            (parameters.layer(layer), intensity * weight)
        };
        let mut quad = vertices(
            column,
            storm.faster(parameters, snow),
            snow,
            camera,
            radius,
            intensity,
            rect,
        );
        if layer != 0 || leans {
            for vertex in &mut quad {
                let height = vertex.pos[1];
                vertex.pos[0] += offset[0] + slant[0] * height;
                vertex.pos[2] += offset[1] + slant[1] * height;
            }
        }
        emit(quad);
    }
}

/// `createRainColumnInstance`.
#[allow(clippy::too_many_arguments)]
pub fn rain_column(
    random: &mut impl RandomSource,
    ticks: i64,
    x: i32,
    bottom_y: i32,
    top_y: i32,
    z: i32,
    light_coords: i32,
    partial: f32,
) -> Column {
    let wrapped_ticks = (ticks & 131_071) as i32;
    let tick_offset = x
        .wrapping_mul(x)
        .wrapping_mul(3121)
        .wrapping_add(x.wrapping_mul(45_238_971))
        .wrapping_add(z.wrapping_mul(z).wrapping_mul(418_711))
        .wrapping_add(z.wrapping_mul(13761))
        & 0xFF;
    let speed = 3.0 + random.next_float();
    let offset = -((wrapped_ticks + tick_offset) as f32 + partial) / 32.0 * speed;
    Column {
        x,
        z,
        bottom_y,
        top_y,
        u_offset: 0.0,
        v_offset: offset % 32.0,
        light_coords,
    }
}

/// `createSnowColumnInstance`: snow drifts sideways and is brightened.
#[allow(clippy::too_many_arguments)]
pub fn snow_column(
    random: &mut impl RandomSource,
    ticks: i64,
    x: i32,
    bottom_y: i32,
    top_y: i32,
    z: i32,
    light_coords: i32,
    partial: f32,
) -> Column {
    let wrapped_ticks = (ticks & 131_071) as i32;
    let time = wrapped_ticks as f32 + partial;
    let u = random.next_double();
    let u = (u + f64::from(time * 0.01 * random.next_gaussian() as f32)) as f32;
    let v = random.next_double();
    let v = (v + f64::from(time * random.next_gaussian() as f32 * 0.001)) as f32;
    let v_offset = -((ticks & 511) as f32 + partial) / 512.0;
    let (block, sky) = (light_coords >> 4 & 15, light_coords >> 20 & 15);
    Column {
        x,
        z,
        bottom_y,
        top_y,
        u_offset: u,
        v_offset: v_offset + v,
        light_coords: ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20,
    }
}

/// The constructor's 32x32 table of horizontal column half-widths, indexed
/// relative to the camera block. The camera's own column divides 0 by 0.
fn column_size(index: usize) -> (f32, f32) {
    static SIZES: std::sync::LazyLock<[(f32, f32); 32 * 32]> = std::sync::LazyLock::new(|| {
        std::array::from_fn(|index| {
            let delta_x = (index % 32) as f32 - 16.0;
            let delta_z = (index / 32) as f32 - 16.0;
            let distance = f64::from(delta_x * delta_x + delta_z * delta_z).sqrt() as f32;
            (-delta_z / distance, delta_x / distance)
        })
    });
    SIZES[index]
}

/// Camera-relative bounding box for a weather column, enclosing its
/// quad with padding for vertex rounding and sub-pixel jitter.
pub fn column_bounds(
    x: i32,
    bottom_y: i32,
    top_y: i32,
    z: i32,
    camera: [f64; 3],
) -> ([f32; 3], [f32; 3]) {
    let rel_x = (f64::from(x) + 0.5 - camera[0]) as f32;
    let rel_z = (f64::from(z) + 0.5 - camera[2]) as f32;
    let y0 = (f64::from(bottom_y) - camera[1]) as f32;
    let y1 = (f64::from(top_y) - camera[1]) as f32;
    (
        [rel_x - 1.0, y0, rel_z - 1.0],
        [rel_x + 1.0, y1, rel_z + 1.0],
    )
}

/// `prepareInstances` for one column: rain uses `max_alpha` 1, snow 0.8.
pub fn column_quad(
    column: &Column,
    camera: [f64; 3],
    max_alpha: f32,
    radius: i32,
    intensity: f32,
) -> [ColumnVertex; 4] {
    let radius_sq = (radius * radius) as f32;
    let relative_x = (f64::from(column.x) + 0.5 - camera[0]) as f32;
    let relative_z = (f64::from(column.z) + 0.5 - camera[2]) as f32;
    let distance_sq = relative_x * relative_x + relative_z * relative_z;
    let t = (distance_sq / radius_sq).min(1.0);
    let alpha = (max_alpha + t * (0.5 - max_alpha)) * intensity;
    let color = ((alpha * 255.0).floor() as i32 as u32) << 24 | 0xFF_FFFF;
    let index = (column.z - camera[2].floor() as i32 + 16) * 32
        + (column.x - camera[0].floor() as i32 + 16);
    let (size_x, size_z) = column_size(index as usize);
    let (half_x, half_z) = (size_x / 2.0, size_z / 2.0);
    let (x0, x1) = (relative_x - half_x, relative_x + half_x);
    let y1 = (f64::from(column.top_y) - camera[1]) as f32;
    let y0 = (f64::from(column.bottom_y) - camera[1]) as f32;
    let (z0, z1) = (relative_z - half_z, relative_z + half_z);
    let (u0, u1) = (column.u_offset, column.u_offset + 1.0);
    let v0 = column.bottom_y as f32 * 0.25 + column.v_offset;
    let v1 = column.top_y as f32 * 0.25 + column.v_offset;
    let vertex = |pos, uv| ColumnVertex {
        pos,
        uv,
        color,
        light_coords: column.light_coords,
    };
    [
        vertex([x0, y1, z0], [u0, v0]),
        vertex([x1, y1, z1], [u1, v0]),
        vertex([x1, y0, z1], [u1, v1]),
        vertex([x0, y0, z0], [u0, v1]),
    ]
}

/// Split a column quad (vertices as [`column_quad`] emits them: top edge
/// `u0..u1` at `v0`, bottom edge at `v1`) at every whole texture repeat.
/// Each piece gets positions on the quad and texture coordinates in `0..=1`
/// of one repeat, ready to map onto an atlas sprite.
pub fn tile(quad: &[ColumnVertex; 4], mut emit: impl FnMut([[f32; 3]; 4], [[f32; 2]; 4])) {
    let [u0, v0] = quad[0].uv;
    let [u1, v1] = quad[2].uv;
    let (top_left, top_right) = (quad[0].pos, quad[1].pos);
    let (bottom_right, bottom_left) = (quad[2].pos, quad[3].pos);
    let lerp3 = |a: [f32; 3], b: [f32; 3], t: f32| -> [f32; 3] {
        std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
    };
    // Position at fraction s across (u) and t down (v) the quad.
    let at = |s: f32, t: f32| {
        lerp3(
            lerp3(top_left, top_right, s),
            lerp3(bottom_left, bottom_right, s),
            t,
        )
    };
    if !(u1 > u0 && v1 > v0) {
        return;
    }
    for (va, vb) in pieces(v0, v1) {
        let repeat_v = va.floor();
        let (ta, tb) = ((va - v0) / (v1 - v0), (vb - v0) / (v1 - v0));
        let (la, lb) = (va - repeat_v, vb - repeat_v);
        for (ua, ub) in pieces(u0, u1) {
            let repeat_u = ua.floor();
            let (sa, sb) = ((ua - u0) / (u1 - u0), (ub - u0) / (u1 - u0));
            let (ka, kb) = (ua - repeat_u, ub - repeat_u);
            emit(
                [at(sa, ta), at(sb, ta), at(sb, tb), at(sa, tb)],
                [[ka, la], [kb, la], [kb, lb], [ka, lb]],
            );
        }
    }
}

/// `a..b` cut at every whole number in between, as consecutive pairs
/// (without allocating: this runs for every column of every frame).
fn pieces(a: f32, b: f32) -> impl Iterator<Item = (f32, f32)> {
    let first = a.floor() + 1.0;
    let cuts = move || {
        std::iter::once(a)
            .chain(
                (0..)
                    .map(move |k| first + k as f32)
                    .take_while(move |&k| k < b),
            )
            .chain(std::iter::once(b))
    };
    cuts().zip(cuts().skip(1))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_size_table_matches_original_arithmetic() {
        for z in 0..32 {
            for x in 0..32 {
                let delta_x = x as f32 - 16.0;
                let delta_z = z as f32 - 16.0;
                let distance = f64::from(delta_x * delta_x + delta_z * delta_z).sqrt() as f32;
                let expected = [-delta_z / distance, delta_x / distance];
                let actual = column_size(z * 32 + x);
                for (actual, expected) in [actual.0, actual.1].into_iter().zip(expected) {
                    if x == 16 && z == 16 {
                        assert!(expected.is_nan());
                        assert!(actual.is_nan());
                    } else {
                        assert_eq!(actual.to_bits(), expected.to_bits(), "column ({x}, {z})");
                    }
                }
            }
        }
    }

    #[test]
    fn cached_parameters_match_original_random_draws() {
        let mut cache = ParameterCache::default();
        for i in 0..2048i32 {
            let x = i.wrapping_mul(45_238_971);
            let z = i.wrapping_mul(-418_711).wrapping_add(i32::MIN);
            for ticks in [i64::MIN, -1, 0, 511, 512, 131_071, 131_072, i64::MAX] {
                for partial in [0.0, 0.5, 0.999] {
                    for snow in [false, true] {
                        let mut random = column_random(x, z);
                        let reference = if snow {
                            snow_column(&mut random, ticks, x, -64, 320, z, 0xf000f0, partial)
                        } else {
                            rain_column(&mut random, ticks, x, -64, 320, z, 0xf000f0, partial)
                        };
                        assert_eq!(
                            cache
                                .get(x, z)
                                .column(snow, ticks, x, -64, 320, z, 0xf000f0, partial),
                            reference
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn parameter_cache_reuses_full_keys_and_stays_bounded() {
        let mut cache = ParameterCache::default();
        let expected = cache.get(-1, i32::MAX);
        // A changed entry proves that a hit does not regenerate random values.
        let index = 31 * 32 + 31;
        cache.entries[index].as_mut().unwrap().1.rain_speed = 123.0;
        assert_eq!(cache.get(-1, i32::MAX).rain_speed, 123.0);
        // Colliding positions must replace the entry, rather than reuse it.
        cache.get(31, -1);
        assert_eq!(cache.get(-1, i32::MAX).rain_speed, expected.rain_speed);
        for i in 0..100_000i32 {
            cache.get(i.wrapping_mul(3121), i.wrapping_mul(418_711));
        }
        assert_eq!(cache.entries.len(), 1024);
        assert!(cache.entries.iter().flatten().count() <= 1024);
    }

    #[test]
    fn unsplit_vertices_keep_live_geometry_light_and_atlas_inputs() {
        let x = i32::MAX - 5;
        let z = i32::MIN + 5;
        let parameters = Parameters::new(x, z);
        let camera = [f64::from(x) - 2.25, 80.75, f64::from(z) + 0.25];
        for (bottom_y, top_y, light_coords, radius, intensity, rect) in [
            (64, 90, 0, 5, 0.25, [0.1, 0.2, 0.03, 0.04]),
            (85, 95, 0xf000f0, 10, 1.0, [0.5, 0.5, 0.1, 0.2]),
        ] {
            let column = Column {
                x,
                z,
                bottom_y,
                top_y,
                light_coords,
                u_offset: 0.0,
                v_offset: 0.0,
            };
            let quad = column_quad(&column, camera, 1.0, radius, intensity);
            let vertices = vertices(&column, parameters, false, camera, radius, intensity, rect);
            for (a, b) in vertices.iter().zip(quad) {
                assert_eq!(a.pos, b.pos);
                assert_eq!(a.uv, b.uv);
                assert_eq!(a.color, b.color);
                assert_eq!(a.rect, rect);
                assert_eq!(a.light, if light_coords == 0 { 0 } else { 0xf0f0 });
            }
        }
    }

    /// A column off the camera's, and the camera, for the storm tests.
    fn storm_column() -> (Column, [f64; 3]) {
        let column = Column {
            x: 4,
            z: -3,
            bottom_y: 60,
            top_y: 90,
            u_offset: 0.0,
            v_offset: 0.0,
            light_coords: 0xf000f0,
        };
        (column, [0.25, 72.5, 0.75])
    }

    /// Every quad `storm` emits for the storm column.
    fn storm_quads(storm: Storm, snow: bool) -> Vec<[Vertex; 4]> {
        let (column, camera) = storm_column();
        let parameters = Parameters::new(column.x, column.z);
        let mut quads = Vec::new();
        let rect = [0.25, 0.5, 0.015625, 0.03125];
        storm_vertices(
            &column,
            parameters,
            snow,
            camera,
            10,
            1.0,
            rect,
            storm,
            |q| quads.push(q),
        );
        quads
    }

    #[test]
    fn a_vanilla_storm_emits_vanillas_vertices_bit_for_bit() {
        let (column, camera) = storm_column();
        let parameters = Parameters::new(column.x, column.z);
        for snow in [false, true] {
            for intensity in [0.3, 1.0] {
                let rect = [0.1, 0.2, 0.03, 0.04];
                let expected = vertices(&column, parameters, snow, camera, 10, intensity, rect);
                for storm in [
                    Storm::VANILLA,
                    Storm::default(),
                    Storm::new(1.0, [-0.0, 0.0]),
                    Storm::new(f32::NAN, [f32::NAN, 1.0]),
                ] {
                    let mut quads = Vec::new();
                    storm_vertices(
                        &column,
                        parameters,
                        snow,
                        camera,
                        10,
                        intensity,
                        rect,
                        storm,
                        |q| quads.push(q),
                    );
                    assert_eq!(quads.len(), 1, "{storm:?}");
                    assert_eq!(
                        bytemuck::cast_slice::<Vertex, u8>(&quads[0]),
                        bytemuck::cast_slice::<Vertex, u8>(&expected),
                        "{storm:?}, snow {snow}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_storm_is_clamped_to_its_bounds() {
        assert_eq!(Storm::new(1.0, [0.0, 0.0]), Storm::VANILLA);
        assert_eq!(Storm::new(f32::NAN, [0.0; 2]).density, 1.0);
        assert_eq!(Storm::new(f32::INFINITY, [0.0; 2]).density, 1.0);
        assert_eq!(
            Storm::new(0.25, [0.0; 2]).density,
            1.0,
            "thinner is the rain level's"
        );
        assert_eq!(Storm::new(2.5, [0.0; 2]).density, 2.5);
        assert_eq!(Storm::new(9.0, [0.0; 2]).density, MAX_DENSITY);
        assert_eq!(Storm::new(1.0, [0.3, -0.4]).wind, [0.3, -0.4]);
        let gale = Storm::new(1.0, [3.0, 4.0]);
        assert!((gale.wind[0] - 0.6).abs() < 1e-6 && (gale.wind[1] - 0.8).abs() < 1e-6);
        assert!((gale.strength() - 1.0).abs() < 1e-6);
        assert_eq!(Storm::new(1.0, [f32::NAN, 0.5]).wind, [0.0; 2]);
        assert_eq!(Storm::new(1.0, [0.5, f32::NEG_INFINITY]).wind, [0.0; 2]);
    }

    #[test]
    fn density_draws_layers_the_last_one_as_faint_as_its_fraction() {
        let layers = |density: f32| Storm::new(density, [0.0; 2]).layers();
        assert_eq!(layers(1.0), 1);
        assert_eq!(layers(1.5), 2);
        assert_eq!(layers(2.0), 2);
        assert_eq!(layers(2.5), 3);
        assert_eq!(layers(MAX_DENSITY), MAX_LAYERS);
        let storm = Storm::new(2.5, [0.0; 2]);
        let weights: Vec<_> = (0..4).map(|l| storm.layer_weight(l)).collect();
        assert_eq!(weights, [1.0, 1.0, 0.5, 0.0]);
        // At most four quads a column, whatever is asked; the extra ones stand aside.
        for snow in [false, true] {
            let quads = storm_quads(Storm::new(100.0, [0.0; 2]), snow);
            assert_eq!(quads.len(), MAX_LAYERS);
            for (layer, quad) in quads.iter().enumerate().skip(1) {
                assert_ne!(quad[0].pos, quads[0][0].pos, "layer {layer}");
                assert_eq!(
                    quad[0].color, quads[0][0].color,
                    "a whole layer is as opaque"
                );
            }
            let half = storm_quads(Storm::new(2.5, [0.0; 2]), snow);
            assert_eq!(half.len(), 3);
            assert!(
                half[2][0].color >> 24 < half[0][0].color >> 24,
                "the fraction is fainter"
            );
        }
    }

    #[test]
    fn layer_parameters_stay_in_vanillas_ranges() {
        for i in 0..512i32 {
            let p = Parameters::new(i.wrapping_mul(45_238_971), i.wrapping_mul(-13_761));
            for layer in 1..MAX_LAYERS {
                let l = p.layer(layer);
                // As vanilla's `3 + nextFloat()`, which may round up to 4 in a float.
                assert!((3.0..=4.0).contains(&l.rain_speed), "{l:?}");
                assert!((0.0..256.0).contains(&l.rain_tick_offset), "{l:?}");
                for base in l.snow_base {
                    // The shader's double helper wants zero or at least 2^-53.
                    assert!(
                        base == 0.0 || (2.0f64.powi(-53)..1.0).contains(&base),
                        "{l:?}"
                    );
                }
                assert_eq!(l.snow_drift.map(f32::abs), p.snow_drift.map(f32::abs));
            }
        }
    }

    #[test]
    fn wind_leans_the_fall_around_the_camera_and_speeds_it_up() {
        let east = Storm::new(1.0, [1.0, 0.0]);
        assert_eq!(east.slant(false), [-RAIN_SLANT, -0.0]);
        assert_eq!(east.slant(true), [-SNOW_SLANT, -0.0]);
        for snow in [false, true] {
            let still = storm_quads(Storm::VANILLA, snow);
            let windy = storm_quads(east, snow);
            assert_eq!(windy.len(), 1);
            for (a, b) in windy[0].iter().zip(&still[0]) {
                let lean = east.slant(snow)[0] * b.pos[1];
                assert!((a.pos[0] - (b.pos[0] + lean)).abs() < 1e-5, "{a:?} {b:?}");
                assert_eq!((a.pos[1], a.pos[2]), (b.pos[1], b.pos[2]));
                assert_eq!((a.uv, a.color, a.light), (b.uv, b.color, b.light));
            }
            // Above the camera the fall comes from upwind (west of its column).
            let top = windy[0].iter().find(|v| v.pos[1] > 0.0).map(|v| v.pos[0]);
            let still_top = still[0].iter().find(|v| v.pos[1] > 0.0).map(|v| v.pos[0]);
            assert!(top < still_top);
        }
        let p = Parameters::new(7, 9);
        let half = Storm::new(1.0, [0.0, 0.5]);
        assert_eq!(Storm::VANILLA.faster(p, true).snow_drift, p.snow_drift);
        assert_eq!(Storm::VANILLA.faster(p, false).rain_speed, p.rain_speed);
        let rain = east.faster(p, false);
        assert!((rain.rain_speed - p.rain_speed * (1.0 + RAIN_SPEEDUP)).abs() < 1e-5);
        assert!((half.faster(p, false).rain_speed / p.rain_speed - 1.25).abs() < 1e-5);
        let snow = east.faster(p, true);
        assert_eq!(
            snow.snow_drift[0], p.snow_drift[0],
            "the sideways drift stays"
        );
        // The v drift the shader adds each tick: SNOW_SPEEDUP more of vanilla's 1/512 falls.
        let extra = (snow.snow_drift[1] - p.snow_drift[1]) * 0.001;
        assert!((extra + SNOW_SPEEDUP / 512.0).abs() < 1e-6, "{extra}");
    }

    #[test]
    fn storm_bounds_hold_leaning_layered_quads() {
        let camera = [10.25, 72.5, -15.75];
        let (cx, cz) = (10, -16);
        for storm in [
            Storm::new(MAX_DENSITY, [1.0, 0.0]),
            Storm::new(MAX_DENSITY, [-0.6, 0.8]),
            Storm::new(3.0, [0.0, -0.3]),
        ] {
            for snow in [false, true] {
                for (dx, dz) in [(-15, -15), (-3, 7), (1, 0), (12, -9), (15, 15)] {
                    let (x, z) = (cx + dx, cz + dz);
                    let column = Column {
                        x,
                        z,
                        bottom_y: 58,
                        top_y: 88,
                        u_offset: 0.0,
                        v_offset: 0.0,
                        light_coords: 0,
                    };
                    let (lo, hi) = storm.bounds(column_bounds(x, 58, 88, z, camera));
                    let p = Parameters::new(x, z);
                    let rect = [0.0; 4];
                    let check = |quad: [Vertex; 4]| {
                        for v in quad {
                            for axis in 0..3 {
                                assert!(
                                    v.pos[axis] >= lo[axis] && v.pos[axis] <= hi[axis],
                                    "{storm:?} ({dx}, {dz}) {v:?}"
                                );
                            }
                        }
                    };
                    storm_vertices(&column, p, snow, camera, 15, 1.0, rect, storm, check);
                }
            }
        }
        let still = column_bounds(3, 58, 88, 4, camera);
        assert_eq!(Storm::new(MAX_DENSITY, [0.0; 2]).bounds(still), still);
    }

    #[test]
    fn rain_repeats_every_four_blocks() {
        let column = Column {
            x: 3,
            z: 0,
            bottom_y: 60,
            top_y: 80,
            u_offset: 0.0,
            v_offset: 0.0,
            light_coords: 15 << 20,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 1.0, 10, 1.0);
        // 20 blocks of rain: five repeats of the texture, split at each seam.
        let mut pieces = Vec::new();
        tile(&quad, |pos, uv| pieces.push((pos, uv)));
        assert_eq!(pieces.len(), 5);
        for (pos, uv) in &pieces {
            assert!(((pos[0][1] - pos[3][1]) - 4.0).abs() < 1e-4);
            assert_eq!(uv[0], [0.0, 0.0]);
            assert_eq!(uv[2], [1.0, 1.0]);
        }
    }

    #[test]
    fn snow_drifts_across_one_seam() {
        let column = Column {
            x: 3,
            z: 2,
            bottom_y: 64,
            top_y: 66,
            u_offset: 0.25,
            v_offset: 0.0,
            light_coords: 0,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 0.8, 10, 1.0);
        let mut pieces = Vec::new();
        tile(&quad, |pos, uv| pieces.push((pos, uv)));
        assert_eq!(pieces.len(), 2);
        assert_eq!(pieces[0].1[0], [0.25, 0.0]);
        assert_eq!(pieces[1].1[2], [0.25, 0.5]);
    }

    #[test]
    fn pieces_cut_at_whole_numbers() {
        let all = |a, b| pieces(a, b).collect::<Vec<_>>();
        assert_eq!(all(0.25, 2.5), [(0.25, 1.0), (1.0, 2.0), (2.0, 2.5)]);
        assert_eq!(all(1.0, 2.0), [(1.0, 2.0)]);
        assert_eq!(all(-0.5, 0.5), [(-0.5, 0.0), (0.0, 0.5)]);
        assert_eq!(all(3.25, 3.75), [(3.25, 3.75)]);
    }

    #[test]
    fn camera_column_is_degenerate() {
        let column = Column {
            x: 0,
            z: 0,
            bottom_y: 60,
            top_y: 80,
            u_offset: 0.0,
            v_offset: 0.0,
            light_coords: 0,
        };
        let quad = column_quad(&column, [0.5, 70.0, 0.5], 1.0, 10, 1.0);
        for vertex in quad {
            assert!(vertex.pos[0].is_nan());
            assert!(vertex.pos[2].is_nan());
            assert!(vertex.pos[1].is_finite());
        }
    }

    #[test]
    fn column_bounds_strictly_encloses_all_quad_vertices() {
        let camera = [10.25, 72.5, -15.75];
        let cx = 10.25f64.floor() as i32;
        let cz = (-15.75f64).floor() as i32;
        for dx in -15..=15 {
            for dz in -15..=15 {
                let x = cx + dx;
                let z = cz + dz;
                let bottom_y = 60;
                let top_y = 90;
                let column = Column {
                    x,
                    z,
                    bottom_y,
                    top_y,
                    u_offset: 0.0,
                    v_offset: 0.0,
                    light_coords: 0,
                };
                let quad = column_quad(&column, camera, 1.0, 15, 1.0);
                let (lo, hi) = column_bounds(x, bottom_y, top_y, z, camera);
                for vertex in quad {
                    if vertex.pos[0].is_finite() {
                        assert!(vertex.pos[0] >= lo[0] && vertex.pos[0] <= hi[0]);
                        assert!(vertex.pos[1] >= lo[1] && vertex.pos[1] <= hi[1]);
                        assert!(vertex.pos[2] >= lo[2] && vertex.pos[2] <= hi[2]);
                    }
                }
            }
        }
    }
}
