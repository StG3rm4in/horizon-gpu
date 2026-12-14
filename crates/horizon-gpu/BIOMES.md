# Biomes on the GPU

## What it costs

`biome_chunk_or_busy` (horizon-world, generator.rs) builds the `BiomeChunk` of a chunk: 4 × 4 × 96
quarts in the overworld (1,536). For each one, the six climate fields (temperature, humidity,
continentalness, erosion, depth, weirdness), sampled as a volume on the CPU, then the search for the
closest biome in the climate tree (`ClimateIndex`). Profile of 15/11, everything else on the GPU:
**8.6% of the CPU**, of which 2.0% in `distance_until` and 0.7% in `search`.

## What the GPU does

`HORIZON_GPU_BIOMES=1`: for a multi-noise source, the GPU computes a region of R × R chunks
(`HORIZON_GPU_BIOMES_REGION`, 8 by default) at once, at the first chunk of the region asked for.

1. `kbi_climate`, one thread per column of quarts: the six climate roots of the router in point mode
   (`ClimateSampler::sample`: position = quart << 2), through a generated function
   (`Gen::column_points`, codegen.rs). As in the surface descent, the Y-free subgraphs
   (`domain_axes`) are computed once before the loop over the Y quarts, and shared between the six
   roots: five of the six fields, and the part of the depth that is not the Y gradient.
2. `kbi_search`, one thread per quart: the quantization `(v * 10000f) as i64` (saturating, NaN → 0),
   then the tree search **without a starting point**: depth first, children in order, a node is
   visited only if its distance is strictly below the best one. The kernel keeps the first leaf at
   the minimum, and that minimum.
3. `kbi_order`, one block per chunk: the CPU search starts from the chunk's previous result
   (`ClimateSearch::last`, a fresh resolver per chunk). It returns that previous result if its
   distance equals the minimum of the quart, otherwise the first leaf at the minimum, the one a
   search without a starting point finds: every leaf seen before it is farther, and its ancestors are
   at most at its distance. So the block applies `last` quart by quart, in fill order (sections from
   bottom to top, then x, y, z), by tiles of 128 quarts in shared memory, and writes the biome id.

The tree comes from `ClimateIndex::tree` (index.rs): per node, the six intervals and the squared
offset distance; and the links (first child and number of children; for a leaf: its entry and 0).
The distance is the CPU's, in modular 64-bit arithmetic; the early exit of `distance_until` does not
change any comparison.

On the CPU side (`gpu_biome_chunk`): one region per `OnceLock`, in a cache of the last 128 regions
(`GpuBiomeRegions`). The first worker that needs it computes it; the others wait, or return "busy"
when `biome_chunk_or_busy` is called without waiting. Each `BiomeChunk` is filled from the region, in
`fill` order.

Fallback to the CPU:

- a chunk that blends with an old world (non-empty blender);
- an entry without a biome id (the CPU raises the error);
- a failed region (traversal stack, search without a result, CUDA error);
- a source that is not multi-noise, with or without mod biome regions (the End's, a fixed or
  checkerboard source, a mod's registered source).

Legacy randomness no longer keeps the biomes on the CPU: the Nether's multi-noise source runs on the
GPU too (NETHER_END.md).

## Mod biome regions

A world whose multi-noise source (Overworld, Nether) has mod biome regions
(`ResolvedBiomeSource::Regions`, `Registrar::declare_biome_region`, design in
`docs/design/mod-api/mod-biome-regions.md`) keeps both stages on the GPU: the biome chunks
(`BiomeGpu::with_regions`) and the biome searches (`LocateGpu::with_regions`, see `locate.rs`). On
the CPU, `RegionResolver` picks the region that owns each column of quarts (`RegionSelector::owner`,
selector version 1), then searches the quart in that region's own climate index; the GPU does both.

1. `kbi_owner` (regions.cu, biome_regions.cu), one thread per column: the owner. Cells of `cell`
   quarts (128 in selector version 1, as the world's saved layout says); the column's cell and the
   8 around it; each cell draws from `at(cx, 0, cz)` of the stream
   `from_hash_of("horizon:biome_region").fork_positional()` of the generator's root: Xoroshiro in
   the Overworld (`aq_at`, `aq_next_int_bound` of random.cu), legacy in the Nether (`lg_at` and a
   port of `LegacyRandomSource.nextInt(bound)`, power of two and rejection loop). Three draws in
   that order: jitter x, jitter z (`next_int(cell)`), pick (`next_int(total weight)`). The owner is
   the nearest jitter point in squared quarts (64-bit, no wrapping for cells of at most 2^30), the
   first in (dz, dx) order on a tie, as `best.0 > distance` keeps the first. The pick's slot is the
   first whose cumulative end is above it; the slot's tree is its index (`RegionBiomeSource::routes`:
   a substituted region's is vanilla's). Only integers: no floating point is involved.
2. `kbi_search_rg`: `kbi_search` below the root of the column's tree. Every tree (vanilla's index
   first, then each resolving region's) is in one numbering (`Forest`, biomes.rs): a tree's rows,
   links and entry ids follow the previous trees', its links moved by as much.
3. `kbi_order_rg`: `kbi_order` with one previous leaf per tree. A chunk's resolver keeps one climate
   search per index, each with its own previous leaf, and sends a quart to its column's: the block
   applies, quart by quart in fill order, the previous leaf of the quart's tree, then sets it.

The biome searches (`kbl_owner`, `kbl_search_rg` in locate_regions.cu) give each answer's tree
(`LocateSamples::trees`) with its first leaf in that tree's own numbering, and the CPU replays the
quart with that index's climate search (`/locate biome`, the map previews, the boxes and lists of
quarts of the structures).

The vanilla path does not change: the region kernels are in files of their own, appended (with
random.cu) to the biome and search modules of a world with regions only; `generate_biomes` and
`generate_locate` write the modules they wrote.

On the CPU side, `GpuRegionTrees` (generator.rs) gives the trees, the slots' trees and the cells'
factory (`RegionSelector::cell_stream`, the Xoroshiro state or the legacy seed). The regions stay on
the CPU, with a `no biomes on the GPU with mod regions` line, for a selector version other than 1
(a new version must come with its kernel), more than 64 trees (`REGION_TREES`: one previous leaf
per tree in `kbi_order_rg`), a selector whose cells draw from another random (none in the engine),
or a pick the kernels do not take (cell, weights, slots).

Checks (14/12/2026, RTX 3080):

- `the_cell_stream_rebuilds_the_cells_draws` (horizon-world): the stream `cell_stream` names gives
  every cell's draws and owner, Xoroshiro and legacy roots, on the CPU.
- `the_generated_stages_compile_with_nvrtc` (horizon-gpu): both region modules compile.
- `mod_biome_regions_on_the_cpu_and_the_gpu` (horizon-world, ignored: it needs the GPU and both
  variables): `example_layout` in the Overworld and the Nether, cells of 16 and 128 quarts. Each
  column's tree from `kbi_owner` against `RegionSelector::owner` over 64 regions of 8 x 8 chunks
  (around 0, at the world border, where the quarts wrap past `i32`, and 60 spread over 60,000
  chunks); 18,688 biome chunks against `fill_biomes_cpu`, 0 differ, every index reached;
  54 `/locate biome` searches from three origins (biomes of the regions, and `mushroom_fields`,
  vanilla's only), a map preview of 65,536 quarts, a box of 3,200 quarts each searched on its own
  and 24 lists of 3,249 quarts: the same answers.
- The probe with `HORIZON_TEST_REGIONS` (16 and 128) on 3 Overworld and 2 Nether zones of 256
  chunks: everything on the GPU and the GPU test modes byte-identical to the CPU in all 10 cases;
  4,840 chunks compared in `HORIZON_GPU_BIOMES=test`, 0 mismatches; `HORIZON_GPU_LOCATE=test`:
  the ocean monument boxes compared, 0 mismatches.
- The vanilla chain on the same build: probe of `tools/gpu_worldgen.py` (10 zones, 3 dimensions)
  identical in every mode, vanilla parity with everything on the GPU 0 differences on 785 chunks.

Measurements (14/12/2026). No mod declares regions yet, so the `chunk_dump` probe with
`HORIZON_TEST_REGIONS=128` stands in for a server: profile `fast`, full phase, one thread, every
other stage on the GPU, 1,024 chunks a run, two fresh zones (`zone_neuve.sh`), two runs per variant
and zone in ABBA order. CPU = user + system time of the process, its start and its text dump
included, so the difference per chunk is the figure to read:

| Zone (chunks) | World | Biomes on the CPU | Biomes on the GPU | Difference |
|---|---|---|---|---|
| 468750/−470000 | test regions | 6.10 ms | 5.86 ms | −0.25 ms (−4.0%) |
| 468750/−470000 | vanilla | 6.12 ms | 5.88 ms | −0.25 ms (−4.0%) |
| −470625/471250 | test regions | 7.32 ms | 7.06 ms | −0.26 ms (−3.5%) |
| −470625/471250 | vanilla | 7.82 ms | 7.53 ms | −0.29 ms (−3.7%) |

The regions cost the GPU what vanilla does: 840 to 968 us per region of 8 x 8 chunks with them,
846 to 893 us without, in the same zones. In the engine test, the biome stage alone of 8,192
Overworld chunks takes 1,304 ms on the CPU (`fill_biomes_cpu`, 0.16 ms a chunk) and 130 ms through
the GPU (wall time, the wait included).

## Variables

- `HORIZON_GPU_BIOMES=1`: biomes on the GPU.
- `HORIZON_GPU_BIOMES=test`: both paths, compared section by section; the CPU is authoritative.
  `GPU biomes test:` lines are written to latest.log at powers of two, with the first 16 mismatches.
- `HORIZON_GPU_BIOMES_REGION`: side of a region in chunks (8).
- `HORIZON_GPU_DUMP_BIOMES=file`: the generated CUDA source.
- `HORIZON_TEST_REGIONS=CELL` (the `chunk_dump` probe only): the test layout of mod biome regions
  (`example_layout`: the regions of `docs/modding/examples/src/biome_regions.rs` and a few more, all
  of vanilla biomes) over the Overworld or the Nether, with cells of CELL quarts. A test fixture,
  not a world's layout.

## Checks

- `chunk_dump` probe (seed 12345, full phase, everything on the GPU) on 3 zones of 256 chunks:
  byte-identical to the CPU, in `test` as in `1`; 484 chunks per zone compared in test mode,
  0 mismatches.
- Vanilla parity: overworld in test mode, 627 chunks, **0 differences**, 5,473 biome chunks compared,
  0 mismatches; full, everything on the GPU, **0 differences on 785 chunks**. The Nether (legacy
  randomness) stays on the CPU: 0 differences on 113 chunks.
- `/pregen` in test mode (radius 800, fresh zones 2600000/−2620000 then 2650000/−2670000): more than
  8,192 chunks compared, 0 mismatches.

## Measurements

GPU time of a region of 8 × 8 chunks (nsys, probe on 32 × 32 chunks):

| Version | Climate | Search | Order | Whole region |
|---|---|---|---|---|
| 1: climate and search per quart, order by one thread per chunk | 3.46 ms (with the search) | | 0.97 ms | ~5 ms |
| 2: climate per column, order by tiles | 0.11 ms | 0.33 ms | 0.23 ms | ~1.0 ms (max 1.4) |

The noise is in f64, which the 3080 computes slowly: in version 1, the climate evaluated at every
quart was the cost. With regions of 16 × 16, a region takes 2.0 ms: less per chunk, but a longer wait
for the first chunk asked for; 8 stays the default.

Benches (release, radius 1,600 blocks, fresh zones, everything else on the GPU,
sections included):

| Zone | CPU biomes | GPU biomes | CPU per chunk |
|---|---|---|---|
| 2700000/−2720000 | 1,669 chunks/s | 1,648 (−1.2%) | 5.43 → 5.29 ms (−2.6%) |
| −2730000/2740000 | 1,435 chunks/s | 1,485 (+3.5%) | 6.46 → 6.05 ms (−6.3%) |
| 2750000/−2770000 | 1,415 chunks/s | 1,393 (−1.5%) | 6.56 → 6.39 ms (−2.6%) |

The throughput does not move: `/pregen` is not limited by the CPU (8.4 to 9.2 cores busy out of
12). The CPU per chunk drops by 2.6 to 6.3% depending on the zone.

Profile (zone 2800000/−2820000, 1,714 chunks/s with the profiling binaries):

- `biome_chunk_or_busy` goes from 5.7% of the CPU to 0.1%, and the GPU path (`gpu_biome_chunk`,
  `BiomeGpu::region`) costs 0.18%;
- the "biomes and climate" category goes from 8.6% to 2.8%. The rest comes from calls outside the
  biome chunks: `fold` 1.4%, `carver_biome` 0.4%, `biome_id` 0.3%.
- The biggest items are now:

| Item | Share of the CPU |
|---|---|
| Decorations | 29.6% |
| Saving | 17.9% |
| GPU wait and driver | 11.2% |
| zlib | 9.9% |
| Main thread | 7.8% |
| Generation (rest) | 6.3% |
| Structures | 5.1% |
