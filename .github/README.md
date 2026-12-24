# Horizon GPU

World generation on the GPU and a faster server tick, for Horizon.

[Français (`gpu-worldgen`)](https://github.com/StG3rm4in/horizon-gpu/blob/gpu-worldgen/.github/README.fr.md)

This is a fork of [Horizon](https://github.com/horizon-rust/horizon), a Rust reimplementation of Minecraft: Java Edition 26.4.1 with a client, server and launcher. The `parallel-mobs` branch adds opt-in mob islands and natural spawning on helper threads to the GPU generation and tick work on `gpu-worldgen`.

1. **World generation on the GPU.** The Overworld can use NVIDIA CUDA for final density, aquifers, the beardifier, surface rules, ore work, amethyst geode cells, carving, compact section construction, lighting for generated chunks and multi-noise biomes. The Nether also supports GPU density, surface rules, carving and biomes. The End supports GPU density; its biomes and its surface, plain end stone, stay on the CPU. Both dimensions use the global fluid picker in place of enabled aquifers. Minecraft 26.4 fills, dresses and carves each column in one walk, and the surface stage does that whole walk. See the [surface notes](../crates/horizon-gpu/SURFACE.md) and the [Nether and End notes](../crates/horizon-gpu/NETHER_END.md).
2. **A faster dedicated server tick.** `exact` shares eligible work while keeping the serial random streams. The optional islands mode can group eligible mobs and run natural spawning in lanes. These paths can use their own random streams, which can produce different draws from vanilla.

## Results

**Every figure below was measured on Minecraft 26.3.** No server figure has been measured since the move to 26.4.1. Upstream's CPU generation has changed since, and so has the surface stage, so do not read these figures as the speed of the current build. The one comparison made on 26.4.1 is the CPU time of a chunk's terrain alone, in the [surface notes](../crates/horizon-gpu/SURFACE.md).

The benchmark server has an Intel i5-10600K (6 cores, 12 threads), 32 GB of dual-channel RAM and an NVIDIA RTX 3080.

### World generation (`/pregen`, fresh servers)

The 17 November 2026 comparison used the same fork build for CPU-only and CPU + GPU runs, with two repetitions.

| Dimension | CPU only | CPU + GPU | Throughput ratio |
|---|---:|---:|---:|
| Overworld | 853 chunks/s, 12.92 ms CPU/chunk | **2,287 chunks/s, 3.37 ms CPU/chunk** | ×2.68 |
| Nether | 1,340 chunks/s | 3,183 chunks/s | ×2.38 |
| End | 3,586 chunks/s | 6,879 chunks/s | ×1.92 |

In the profiled Overworld GPU runs, throughput is limited by the 6 physical CPU cores rather than GPU saturation.

### Dedicated server tick, 100 bots

Each number is one run's mean tick time. At 20 ticks per second the budget is 50 ms per tick.

| Build and mode | Date | Mean ms per tick |
|---|---|---:|
| Historical baseline | 16 Nov 2026 | 241 (~4 TPS) |
| `gpu-worldgen`, native, `exact` | 23 Nov 2026 | 42.6 / 42.9 |
| Fork build, fresh PGO, `exact` | 24 Nov 2026 | 37.8 / 38.1 |
| `parallel-mobs` (`508f77de87`), native, islands and spawning lanes enabled | 24 Nov 2026 | 33.5 / 33.3 |
| `parallel-mobs`, fresh PGO, islands and spawning lanes enabled | 24 Nov 2026 | **30.1 / 30.2** |

The 23–24 November timings used 100 bots in the `mixed` workload, A–B–B–A comparisons, and a 4.9 GHz CPU clock during timing runs. The improvement since the initial baseline spans both fork changes and upstream merges.

## How exactness is checked

- **World generation.** `tools/test_chunk_generation_parity.py` compares sampled chunks with a Java oracle using the vanilla server JAR. On Minecraft 26.4.1 the project recorded zero differences on the CPU and GPU paths for a sample of 785 chunks across 27 biomes and 74 structure sites, using seed 12345 and a Nether regression site. Pure upstream Horizon on the CPU is the second reference: the dumps of 73 zones (three dimensions, two seeds, and the amplified and large biomes presets) are identical with every supported stage on the GPU. `tools/gpu_worldgen.py probe` compares CPU and GPU chunk dumps from sampled zones in all three dimensions, and density also has a startup self-test alongside stage comparison modes. A stage runs only on the Minecraft version its kernels were compared on (`crates/horizon-gpu/src/proved.rs`); on any other it stays on the CPU and the log says why. These checks verify the sampled chunks and zones rather than universal vanilla equivalence or saved-world reproducibility across repeated runs. See the [benchmark and verification guide](../crates/horizon-gpu/BENCHMARKS.md).
- **Server tick.** The dedicated game engine includes a digest harness (`tools/tick_digest.py`, controlled by `HORIZON_TICK_DIGEST`). Validation runs cover 600 ticks and 100 simulated players across two scenes—creative daytime flight in the Overworld, and hard nighttime survival with combat, spawners, hazards, and Nether and End travel—with full section block and light checkpoints every 50 ticks. The digest hashes selected state from ticking levels and tracked entities: RNG state, recorded block writes, scheduled block and fluid ticks, loaded chunks, normalized block-entity NBT, tracked player save data, and normalized fixture packets. **This is a regression check between Horizon builds in the same mode (serial vs. serial, `exact` vs. `exact`), not a comparison with vanilla**; vanilla parity is checked on world generation with the Java oracle above.
- **Mob islands.** With islands compiled in and eligible groups available, `HORIZON_PARALLEL_TICK=verify` compares multiple groups against a single-group reference using replayed seeds. The project recorded zero differences over 200 checked grouped ticks on 23 November 2026. This checks grouping within that mode, distinct from the normal serial path and vanilla.

## What was optimized

- The GPU generation stages use CPU paths when the GPU backend is unavailable or the work falls outside a stage's coverage. Optional GPU work outside chunk generation includes biome searches and explosion exposure rays.
- CPU generation and saving use faster decoration paths, direct chunk NBT writing and inline storage for small palette ID lists.
- The tick uses fast paths for stationary mobs on full blocks and some block-entity proximity checks, and reuses work within natural-spawning passes, reducing lookups and allocations in hot paths. For block contacts, random-tick masks and the collision bodies of players, the fork now uses upstream's own versions.
- **Natural spawning in lanes** uses a per-chunk random stream. Lanes propose spawns against the caps at the start of the pass, and the server commits results in pass order. Eligibility depends on the mode, available lanes, chunk count, spawn hooks and seed replay.
- **Mob islands** group eligible mobs for helper threads. Mob turns can use per-mob random streams. The code falls back to serial work when the grouping plan or the tick's conditions require it, including too few available lanes or callbacks into the game.
- The build can use profile-guided optimization (PGO). In the matched 24 November `exact` comparison (Minecraft 26.3), mean tick time fell by about 12% across the paired runs. On Linux, the dedicated tick thread can also be pinned.

## Branches

| Branch | What it holds |
|---|---|
| `gpu-worldgen` (default) | GPU world generation and the `exact` tick optimizations |
| `parallel-mobs` | The shared code plus opt-in mob islands and natural spawning in lanes on helper threads |
| `main` | Upstream Horizon, advanced by fast-forward |

## Using it

Follow the [upstream README](../README.md) for setup. The game build enables `cuda` by default; if you build the dedicated game engine with `--no-default-features`, add `--features cuda` for GPU support, and the CUDA driver and NVRTC are loaded at runtime. To compile in `parallel-mobs` paths, build with `horizon-client/upstream-parallel-mob-islands` (which implies `upstream-parallel-mobs`) for both mob islands and spawning lanes, or `horizon-client/upstream-parallel-mobs` for spawning lanes alone.

| Variable | Values | Requires / Precedence | Effect |
|---|---|---|---|
| `HORIZON_GPU_DENSITY` | `1`, `wait`, `test` | CUDA runtime | Enables supported GPU final density (with aquifers and beardifier); `1` compiles in the background with CPU fallback meanwhile, `wait` blocks for initialization; `test` compares the densities and the aquifers with the CPU, which builds the chunks |
| `HORIZON_GPU_SURFACE` | `1`, `test` | `HORIZON_GPU_DENSITY` with its aquifers | Runs the walk of each column on the GPU: surface rules, carved cells, icebergs |
| `HORIZON_GPU_SECTIONS` | `1`, `test` | `HORIZON_GPU_SURFACE` | Builds the Overworld's compact sections on the GPU |
| `HORIZON_GPU_CAVES` | `1`, `test` | `HORIZON_GPU_DENSITY` for carved-cell substance | Enables supported GPU carving (carving masks can run without GPU density) |
| `HORIZON_GPU_ORES` | `1`, `test` | CUDA runtime | Enables supported GPU ore-blob and underground ore-vein work |
| `HORIZON_GPU_GEODES` | `1`, `test` | CUDA runtime | Enables GPU classification of amethyst geode cells (the `minecraft:amethyst_geode` decoration only; other geode features stay on the CPU); `test` compares every cell with the CPU |
| `HORIZON_GPU_LIGHT` | `1`, `test` | CUDA runtime | Enables GPU lighting for newly generated chunks |
| `HORIZON_GPU_BIOMES` | `1`, `test` | CUDA runtime | Enables GPU multi-noise biomes on eligible sources |
| `HORIZON_GPU_LOCATE` | `1`, `test` | CUDA runtime | Enables supported GPU biome searches (including `/locate biome`) |
| `HORIZON_GPU_TNT` | `1`, `test` | CUDA runtime | Lets a cost model select CUDA for explosion exposure rays |

In every stage's `test` mode, the GPU's results are compared with the CPU's, which are the ones used; the log counts the mismatches.

| Variable | Values | Requires / Precedence | Effect |
|---|---|---|---|
| `HORIZON_PARALLEL_TICK` | `1`, `auto`, `exact`, `0`, `verify` | `parallel-mobs` Cargo feature for `1`/`verify`; leave `[engine] parallel_tick` false to pass `exact`/`0` under the supervisor | `1` enables compiled-in islands and spawning lanes when eligible (outside `exact`); `exact` keeps serial random streams with islands and lanes inactive; `0` selects serial; `verify` checks eligible multi-group ticks against a single-group replayed-seed reference |
| `HORIZON_TICK_CPU` | `<cpu>` | Linux dedicated server; `HORIZON_SERVER_CORE=1` takes precedence | Pins the dedicated tick thread to a CPU core |

As an alternative to `HORIZON_PARALLEL_TICK=1`, set `parallel_tick = true` under `[engine]` in the dedicated supervisor's `server.toml` (which starts the engine with `HORIZON_PARALLEL_TICK=1`), or choose Parallel Tick **On** or an active **Auto** in single player. Both opt-in paths require active parallel ticking outside `exact` and still apply their eligibility checks.

## Notes

- Horizon and this fork are licensed under LGPL-3.0-or-later. Horizon prepares Minecraft resources from your own copy of the game.
- This is an unofficial community fork.
- The project notes credit work with Claude, Codex and Gemini under the repository owner's direction.
