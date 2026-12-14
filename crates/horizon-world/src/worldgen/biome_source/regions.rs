//! Weighted biome regions inside a multi-noise preset (Overworld, Nether): the layout a world
//! saved, which the region selector reads. Design: `docs/design/mod-api/mod-biome-regions.md`.
use crate::worldgen::climate::{IndexError, Parameter, ParameterPoint};

/// The salt of the region selector's random stream (`from_hash_of`), in selector version 1.
pub const REGION_SALT: &str = "horizon:biome_region";
/// The width of a region cell in quarts, in selector version 1.
pub const REGION_CELL: u32 = 128;
/// Vanilla's default weight, in selector version 1.
pub const VANILLA_REGION_WEIGHT: u32 = 10;
/// The selector version this build writes for a new world.
pub const REGION_SELECTOR_VERSION: u32 = 1;

/// How a world's regions are chosen. Read from the world's saved layout, never from the
/// constants above at generation time, so a later version can exist beside version 1.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SelectorParams {
    /// Version 1 fixes the 3x3 neighbourhood; a different neighbourhood needs a new version.
    pub version: u32,
    /// Cell width in quarts.
    pub cell: u32,
    /// The name hashed into the selector's random stream.
    pub salt: String,
    /// Vanilla's region weight.
    pub vanilla_weight: u32,
}
impl SelectorParams {
    /// Version 1's parameters: what a new world records.
    pub fn current() -> Self {
        Self {
            version: REGION_SELECTOR_VERSION,
            cell: REGION_CELL,
            salt: REGION_SALT.to_owned(),
            vanilla_weight: VANILLA_REGION_WEIGHT,
        }
    }
}

/// One biome's climate point in a region, as a mod declared it (`BiomePoint`).
#[derive(Clone, Debug, PartialEq)]
pub struct RegionPoint {
    pub biome: String,
    /// Temperature, humidity, continentalness, erosion, depth, weirdness: `(min, max)`.
    pub intervals: [(f32, f32); 6],
    pub offset: f32,
}
impl RegionPoint {
    /// The point as the climate index stores it (`Climate.parameters`).
    pub fn parameter_point(&self) -> Result<ParameterPoint, IndexError> {
        let mut coordinates = [Parameter::new(0, 0); 6];
        for (coordinate, &(min, max)) in coordinates.iter_mut().zip(&self.intervals) {
            *coordinate = Parameter::span(min, max)?;
        }
        Ok(ParameterPoint {
            coordinates,
            offset: crate::worldgen::climate::quantize(self.offset),
        })
    }
}

/// A mod's region in a saved layout.
#[derive(Clone, Debug, PartialEq)]
pub struct LayoutRegion {
    /// The declaring mod's id.
    pub owner: String,
    /// The region's namespaced id.
    pub id: String,
    /// The weight the world uses (the mod's declared one only as the default at creation).
    pub weight: u32,
    pub points: Vec<RegionPoint>,
    /// The owner chose to resolve this region through vanilla's layout (its mod is missing):
    /// the region keeps its slot and weight, so the other regions' borders do not move.
    pub substituted: bool,
}

/// One dimension's saved region layout: vanilla's region first, then `regions` in their saved
/// (sorted) order, each owning cells by weight.
#[derive(Clone, Debug, PartialEq)]
pub struct RegionLayout {
    pub selector: SelectorParams,
    pub regions: Vec<LayoutRegion>,
}

/// A test layout, not for worlds: the regions of the example mod
/// (`docs/modding/examples/src/biome_regions.rs`) and a few more, all of vanilla biomes so that
/// every generator knows them, for the probe (`HORIZON_TEST_REGIONS`) and the GPU's tests. In the
/// Overworld: the example's `frostlands` (weight 5), a `drylands` (3) and a substituted region
/// (2); in the Nether: the example's `ashlands` (5) and a `forests` region (4). `cell` is the cell
/// width in quarts (128 in selector version 1; smaller cells put more borders in a small area).
/// None for another dimension.
#[doc(hidden)]
pub fn example_layout(dimension: &str, cell: u32) -> Option<RegionLayout> {
    let all = (-1.0, 1.0);
    let point = |biome: &str, intervals: [(f32, f32); 6], offset: f32| RegionPoint {
        biome: biome.to_owned(),
        intervals,
        offset,
    };
    // The example's surface point: every temperature and weirdness, at depth 0.
    let surface = |biome: &str, humidity, continentalness, erosion| {
        point(
            biome,
            [all, humidity, continentalness, erosion, (0.0, 0.0), all],
            0.0,
        )
    };
    // Vanilla's Nether point: every interval a single value.
    let nether = |biome: &str, temperature: f32, humidity: f32, offset| {
        let at = |v| (v, v);
        let zero = (0.0, 0.0);
        point(
            biome,
            [at(temperature), at(humidity), zero, zero, zero, zero],
            offset,
        )
    };
    let region = |id: &str, weight, points| LayoutRegion {
        owner: "test".to_owned(),
        id: format!("test:{id}"),
        weight,
        points,
        substituted: false,
    };
    let inland = (-0.11, 1.0);
    let regions = match dimension {
        "minecraft:overworld" => vec![
            region(
                "frostlands",
                5,
                vec![
                    surface("minecraft:frozen_ocean", all, (-1.05, -0.19), all),
                    surface("minecraft:snowy_beach", all, (-0.19, -0.11), all),
                    surface("minecraft:frozen_peaks", all, inland, (-1.0, -0.78)),
                    surface("minecraft:snowy_slopes", all, inland, (-0.78, -0.375)),
                    surface("minecraft:snowy_taiga", (0.1, 1.0), inland, (-0.375, 1.0)),
                    surface("minecraft:snowy_plains", (-1.0, 0.1), inland, (-0.375, 1.0)),
                ],
            ),
            region(
                "drylands",
                3,
                vec![
                    surface("minecraft:warm_ocean", all, (-1.2, -0.19), all),
                    surface("minecraft:desert", (-1.0, 0.0), inland, all),
                    surface("minecraft:badlands", (0.0, 1.0), inland, (-1.0, 0.0)),
                    surface("minecraft:savanna", (0.0, 1.0), inland, (0.0, 1.0)),
                    point(
                        "minecraft:dripstone_caves",
                        [all, all, (0.8, 1.0), all, (0.2, 0.9), all],
                        0.0,
                    ),
                ],
            ),
            LayoutRegion {
                substituted: true,
                ..region(
                    "missing",
                    2,
                    vec![surface("minecraft:mushroom_fields", all, all, all)],
                )
            },
        ],
        "minecraft:the_nether" => vec![
            region(
                "ashlands",
                5,
                vec![
                    nether("minecraft:basalt_deltas", -0.5, 0.0, 0.175),
                    nether("minecraft:soul_sand_valley", 0.0, -0.5, 0.0),
                ],
            ),
            region(
                "forests",
                4,
                vec![
                    nether("minecraft:crimson_forest", 0.4, 0.0, 0.0),
                    nether("minecraft:warped_forest", 0.0, 0.5, 0.375),
                    nether("minecraft:nether_wastes", 0.0, 0.0, 0.1),
                ],
            ),
        ],
        _ => return None,
    };
    Some(RegionLayout {
        selector: SelectorParams {
            cell,
            ..SelectorParams::current()
        },
        regions,
    })
}
