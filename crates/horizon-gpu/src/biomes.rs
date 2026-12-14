//! Biomes on the GPU (`HORIZON_GPU_BIOMES`): see BIOMES.md.
//!
//! The GPU computes the biomes of a region of R x R chunks at once: `kbi_climate` samples the
//! climate column by column, `kbi_search` searches each quart in the climate tree without a
//! starting point, then `kbi_order` applies, chunk by chunk and in fill order, the previous search
//! result (`ClimateSearch::last`). The CPU builds each `BiomeChunk` from the region.
use super::{Context, codegen, context, load_module, priority_stream};
use crate::cuda::driver::{
    CudaContext, CudaFunction, CudaModule, CudaSlice, CudaStream, LaunchConfig, PinnedHostSlice,
    PushKernelArg,
};
use horizon_core::density::graph::{BoxedDensityDomain, DensityCompiler, FunctionId};
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::Instant;

/// The climate search tree (`ClimateIndex::tree`) and the biome id of each entry.
pub struct BiomeTree<'a> {
    /// Per node: the six minimums, the six maximums, the squared offset distance.
    pub spaces: &'a [[i64; 13]],
    /// Per node: first child and number of children, or entry and 0 for a leaf.
    pub links: &'a [(u32, u32)],
    /// The id of each entry; `u32::MAX` if its name has none (the chunk that picks it falls back to
    /// the CPU, which raises the error).
    pub entry_ids: &'a [u32],
}

/// Which tree each column of quarts searches, in a world with mod biome regions (selector
/// version 1, `RegionSelector::owner`): see regions.cu.
#[derive(Clone, Copy, Debug)]
pub struct RegionPick<'a> {
    /// The factory the cells draw from (`RegionSelector::cell_stream`).
    pub stream: super::Positional,
    /// Cell width in quarts, 1..=2^30.
    pub cell: i32,
    /// Each slot's exclusive end on the cumulative weight line, vanilla's slot first.
    pub ends: &'a [i32],
    /// Per slot, the tree its columns search (vanilla's is 0).
    pub routes: &'a [u32],
}

/// Trees of a world with regions at most: `kbi_order_rg` keeps one previous leaf per tree.
pub const REGION_TREES: usize = 64;

impl RegionPick<'_> {
    /// What the kernels assume of the pick, for `trees` trees.
    pub(crate) fn check(&self, trees: usize) -> Result<(), String> {
        if !(1..=REGION_TREES).contains(&trees) {
            return Err(format!("{trees} region trees (1 to {REGION_TREES})"));
        }
        if !(1..=1 << 30).contains(&self.cell) {
            return Err(format!("region cell {}", self.cell));
        }
        let (Some(&first), Some(&total)) = (self.ends.first(), self.ends.last()) else {
            return Err("no region slot".into());
        };
        if first < 0 || total <= 0 || self.ends.windows(2).any(|w| w[0] > w[1]) {
            return Err("region weights".into());
        }
        if self.routes.len() != self.ends.len()
            || self.routes.iter().any(|&tree| tree as usize >= trees)
        {
            return Err("region routes".into());
        }
        Ok(())
    }
    /// The stream as the kernels take it: legacy or not, and its words (a legacy seed in `LO`).
    pub(crate) fn words(&self) -> (i32, u64, u64) {
        match self.stream {
            super::Positional::Xoroshiro(lo, hi) => (0, lo, hi),
            super::Positional::Legacy(seed) => (1, seed as u64, 0),
        }
    }
}

/// Trees in one numbering, for the region kernels: each tree's rows, links and entries after the
/// previous trees', its links moved by as much; and each tree's root.
pub(crate) struct Forest {
    pub(crate) e: Vec<i64>,
    pub(crate) l: Vec<u32>,
    pub(crate) ids: Vec<u32>,
    pub(crate) roots: Vec<u32>,
}
impl Forest {
    /// `ids`: whether the kernels read the entries' ids (the leaves' entries are then checked).
    pub(crate) fn new(trees: &[BiomeTree], ids: bool) -> Result<Self, String> {
        let mut forest = Self {
            e: Vec::new(),
            l: Vec::new(),
            ids: Vec::new(),
            roots: Vec::new(),
        };
        for tree in trees {
            let (n, ne) = (tree.links.len(), tree.entry_ids.len());
            if n == 0 || tree.spaces.len() != n {
                return Err("climate tree".into());
            }
            for &(a, k) in tree.links {
                let ok = if k == 0 {
                    !ids || (a as usize) < ne
                } else {
                    a as usize + k as usize <= n
                };
                if !ok {
                    return Err("climate tree links".into());
                }
            }
            let node = u32::try_from(forest.l.len() / 2).map_err(|_| "climate trees")?;
            let entry = u32::try_from(forest.ids.len()).map_err(|_| "climate trees")?;
            if node as usize + n > i32::MAX as usize {
                return Err("climate trees".into());
            }
            forest.roots.push(node);
            forest.e.extend(tree.spaces.iter().flatten());
            for &(a, k) in tree.links {
                forest
                    .l
                    .extend([if k == 0 { a + entry } else { a + node }, k]);
            }
            forest.ids.extend_from_slice(tree.entry_ids);
        }
        Ok(forest)
    }
}

/// Flags of `biomes.cu`: traversal stack too short, search without a result (the region falls back
/// to the CPU); entry without an id (only the chunks concerned fall back to the CPU).
const E_STACK: i32 = 1;
const E_EMPTY: i32 = 2;

/// Threads of a `kbi_order` block (BI_TILE in biomes.cu).
const TILE: u32 = 128;

struct Resources {
    st: Arc<CudaStream>,
    /// The six fields of each quart, by Y quart then column
    qf: CudaSlice<f32>,
    q: CudaSlice<i64>,
    best: CudaSlice<i32>,
    fmin: CudaSlice<i64>,
    out: CudaSlice<u32>,
    err: CudaSlice<i32>,
    h_out: PinnedHostSlice<u32>,
    h_err: PinnedHostSlice<i32>,
    /// With mod biome regions: each column's tree.
    owners: Option<CudaSlice<i32>>,
}

/// The region kernels and the pick of a world with mod biome regions ([`BiomeGpu::with_regions`]).
struct Regions {
    k_owner: CudaFunction,
    /// Each tree's root, in the trees' common numbering.
    tr: CudaSlice<u32>,
    ends: CudaSlice<i32>,
    rt: CudaSlice<u32>,
    legacy: i32,
    lo: u64,
    hi: u64,
    cell: i32,
    slots: i32,
    trees: i32,
}

#[derive(Default)]
struct Stats {
    regions: AtomicU64,
    ns: AtomicU64,
    ns_max: AtomicU64,
    errors: AtomicU64,
    chunks: AtomicU64,
    fallbacks: AtomicU64,
    compared: AtomicU64,
    mismatches: AtomicU64,
}

pub struct BiomeGpu {
    domain: BoxedDensityDomain,
    ctx: Arc<CudaContext>,
    _module: Arc<CudaModule>,
    k_climate: CudaFunction,
    k_search: CudaFunction,
    k_order: CudaFunction,
    e: CudaSlice<i64>,
    l: CudaSlice<u32>,
    ids: CudaSlice<u32>,
    /// Side of a region in chunks
    r: i32,
    /// First Y quart and number of Y quarts of a chunk
    qy0: i32,
    nqy: i32,
    pool: Mutex<Vec<Resources>>,
    stats: Stats,
    /// A world with mod biome regions: `k_search` and `k_order` are then the region kernels.
    regions: Option<Regions>,
}
impl std::fmt::Debug for BiomeGpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("BiomeGpu")
    }
}
impl Drop for BiomeGpu {
    fn drop(&mut self) {
        let s = &self.stats;
        if let Some(n) = std::num::NonZero::new(s.regions.load(Relaxed)) {
            eprintln!(
                "GPU biomes: {n} regions of {r} x {r} chunks, {} us per region (max {}); {} chunks from the GPU, {} by the CPU; {} regions failed; test mode: {} chunks compared, {} mismatches",
                s.ns.load(Relaxed) / n / 1000,
                s.ns_max.load(Relaxed) / 1000,
                s.chunks.load(Relaxed),
                s.fallbacks.load(Relaxed),
                s.errors.load(Relaxed),
                s.compared.load(Relaxed),
                s.mismatches.load(Relaxed),
                r = self.r,
            );
        }
    }
}

fn config(n: usize, threads: u32) -> LaunchConfig {
    LaunchConfig {
        grid_dim: ((n as u32).div_ceil(threads), 1, 1),
        block_dim: (threads, 1, 1),
        shared_mem_bytes: 0,
    }
}

impl BiomeGpu {
    /// `roots`: the six climate roots of the router (temperature, vegetation, continents, erosion,
    /// depth, ridges); `min_y` and `height`: those of the `BiomeChunk`s; `region`: side of a
    /// region.
    pub fn new(
        compiler: &DensityCompiler,
        roots: [FunctionId; 6],
        seed: i64,
        tree: &BiomeTree,
        min_y: i32,
        height: i32,
        region: i32,
    ) -> Result<Self, String> {
        let (n, ne) = (tree.links.len(), tree.entry_ids.len());
        if n == 0 || tree.spaces.len() != n {
            return Err("climate tree".into());
        }
        for &(a, k) in tree.links {
            let ok = if k == 0 {
                (a as usize) < ne
            } else {
                a as usize + k as usize <= n
            };
            if !ok {
                return Err("climate tree links".into());
            }
        }
        if min_y % 16 != 0 || height <= 0 || height % 16 != 0 || !(1..=32).contains(&region) {
            return Err("chunk height or region side".into());
        }
        let domain = compiler.boxed_density_domain(seed)?;
        let src = codegen::generate_biomes(compiler, roots, seed).map_err(|e| e.to_string())?;
        if let Some(f) = std::env::var_os("HORIZON_GPU_DUMP_BIOMES") {
            let _ = std::fs::write(f, &src);
        }
        let ctx = context()?;
        let (major, min) = ctx.compute_capability().ctx("GPU compute capability")?;
        let arch: &'static str = Box::leak(format!("sm_{major}{min}").into_boxed_str());
        let module = load_module(&ctx, &src, arch).ctx("biome module")?;
        let k_climate = module.load_function("kbi_climate").ctx("kbi_climate")?;
        let k_search = module.load_function("kbi_search").ctx("kbi_search")?;
        let k_order = module.load_function("kbi_order").ctx("kbi_order")?;
        let st = ctx.new_stream().ctx("CUDA stream")?;
        let flat: Vec<i64> = tree.spaces.iter().flatten().copied().collect();
        let e = st.clone_htod(&flat).ctx("climate tree")?;
        let links: Vec<u32> = tree.links.iter().flat_map(|&(a, k)| [a, k]).collect();
        let l = st.clone_htod(&links).ctx("tree links")?;
        let ids = st.clone_htod(tree.entry_ids).ctx("biome ids")?;
        st.synchronize().ctx("climate tree")?;
        Ok(Self {
            domain,
            ctx,
            _module: module,
            k_climate,
            k_search,
            k_order,
            e,
            l,
            ids,
            r: region,
            qy0: min_y >> 2,
            nqy: height >> 2,
            pool: Mutex::new(Vec::new()),
            stats: Stats::default(),
            regions: None,
        })
    }
    /// [`Self::new`] for a multi-noise source with mod biome regions: `trees`, vanilla's index
    /// first, then each resolving region's (`RegionBiomeSource::indices`), and `pick`, which tree
    /// each column of quarts searches. The chunks come out as `RegionResolver` fills them: see
    /// biome_regions.cu.
    #[allow(clippy::too_many_arguments)]
    pub fn with_regions(
        compiler: &DensityCompiler,
        roots: [FunctionId; 6],
        seed: i64,
        trees: &[BiomeTree],
        pick: &RegionPick,
        min_y: i32,
        height: i32,
        region: i32,
    ) -> Result<Self, String> {
        pick.check(trees.len())?;
        let forest = Forest::new(trees, true)?;
        if min_y % 16 != 0 || height <= 0 || height % 16 != 0 || !(1..=32).contains(&region) {
            return Err("chunk height or region side".into());
        }
        let domain = compiler.boxed_density_domain(seed)?;
        let src =
            codegen::generate_biome_regions(compiler, roots, seed).map_err(|e| e.to_string())?;
        if let Some(f) = std::env::var_os("HORIZON_GPU_DUMP_BIOMES") {
            let _ = std::fs::write(f, &src);
        }
        let ctx = context()?;
        let (major, min) = ctx.compute_capability().ctx("GPU compute capability")?;
        let arch: &'static str = Box::leak(format!("sm_{major}{min}").into_boxed_str());
        let module = load_module(&ctx, &src, arch).ctx("biome region module")?;
        let k_climate = module.load_function("kbi_climate").ctx("kbi_climate")?;
        let k_owner = module.load_function("kbi_owner").ctx("kbi_owner")?;
        let k_search = module.load_function("kbi_search_rg").ctx("kbi_search_rg")?;
        let k_order = module.load_function("kbi_order_rg").ctx("kbi_order_rg")?;
        let st = ctx.new_stream().ctx("CUDA stream")?;
        let e = st.clone_htod(&forest.e).ctx("climate trees")?;
        let l = st.clone_htod(&forest.l).ctx("tree links")?;
        let ids = st.clone_htod(&forest.ids).ctx("biome ids")?;
        let tr = st.clone_htod(&forest.roots).ctx("tree roots")?;
        let ends = st.clone_htod(pick.ends).ctx("region weights")?;
        let rt = st.clone_htod(pick.routes).ctx("region routes")?;
        st.synchronize().ctx("climate trees")?;
        let (legacy, lo, hi) = pick.words();
        Ok(Self {
            domain,
            ctx,
            _module: module,
            k_climate,
            k_search,
            k_order,
            e,
            l,
            ids,
            r: region,
            qy0: min_y >> 2,
            nqy: height >> 2,
            pool: Mutex::new(Vec::new()),
            stats: Stats::default(),
            regions: Some(Regions {
                k_owner,
                tr,
                ends,
                rt,
                legacy,
                lo,
                hi,
                cell: pick.cell,
                slots: pick.ends.len() as i32,
                trees: trees.len() as i32,
            }),
        })
    }
    /// Side of a region in chunks.
    pub fn region_side(&self) -> i32 {
        self.r
    }
    /// Quarts of a chunk: 16 per Y quart.
    pub fn quarters_per_chunk(&self) -> usize {
        16 * self.nqy as usize
    }
    /// A chunk built from the GPU, or falling back to the CPU (blending with an old world, entry
    /// without an id, failed region).
    pub fn note_chunk(&self, gpu: bool) {
        if gpu {
            self.stats.chunks.fetch_add(1, Relaxed);
        } else {
            self.stats.fallbacks.fetch_add(1, Relaxed);
        }
    }
    /// Test mode: a chunk compared with the CPU; returns the number of chunks compared.
    pub fn note_test(&self, gap: bool) -> u64 {
        if gap {
            self.stats.mismatches.fetch_add(1, Relaxed);
        }
        self.stats.compared.fetch_add(1, Relaxed) + 1
    }
    /// Mismatches with the CPU seen in test mode.
    /// GPU biome chunks, comparisons with the CPU, and mismatches.
    #[doc(hidden)]
    pub fn f11_biome_counts(&self) -> (u64, u64, u64) {
        (
            self.stats.chunks.load(Relaxed),
            self.stats.compared.load(Relaxed),
            self.stats.mismatches.load(Relaxed),
        )
    }

    pub fn mismatches(&self) -> u64 {
        self.stats.mismatches.load(Relaxed)
    }
    fn resource(&self, n: usize) -> Result<Resources, String> {
        if let Some(r) = self.pool.lock().unwrap().pop() {
            return Ok(r);
        }
        let st = priority_stream(&self.ctx)?;
        Ok(Resources {
            qf: st.alloc_zeros::<f32>(6 * n).ctx("climate fields")?,
            q: st.alloc_zeros::<i64>(6 * n).ctx("climate values")?,
            best: st.alloc_zeros::<i32>(n).ctx("feuilles")?,
            fmin: st.alloc_zeros::<i64>(n).ctx("distances")?,
            out: st.alloc_zeros::<u32>(n).ctx("biomes")?,
            err: st.alloc_zeros::<i32>(1).ctx("flags")?,
            h_out: unsafe { self.ctx.alloc_pinned_with_flags::<u32>(n, 0) }.ctx("host buffer")?,
            h_err: unsafe { self.ctx.alloc_pinned_with_flags::<i32>(1, 0) }.ctx("host buffer")?,
            owners: match &self.regions {
                Some(_) => Some(
                    st.alloc_zeros::<i32>((self.r * self.r * 16) as usize)
                        .ctx("column trees")?,
                ),
                None => None,
            },
            st,
        })
    }
    pub fn eligible_region(&self, cx0: i32, cz0: i32) -> bool {
        super::boxed_density::chunk_square(
            &self.domain,
            [i64::from(cx0), i64::from(cz0)],
            i64::from(self.r),
        )
    }

    /// The biomes of the R x R chunks from chunk (`cx0`, `cz0`): for each chunk (z * R + x), the id
    /// of its quarts in `BiomeChunk::fill` order (`u32::MAX`: entry without an id). Blocking.
    pub fn region(&self, cx0: i32, cz0: i32) -> Result<Vec<u32>, String> {
        if !self.eligible_region(cx0, cz0) {
            return Err("biome region intersects a native density box".into());
        }
        let t = Instant::now();
        let n = (self.r * self.r) as usize * self.quarters_per_chunk();
        let mut res = self.resource(n)?;
        let result = if let Some(rg) = &self.regions {
            self.region_with_owners(rg, &mut res, cx0, cz0, n)
        } else {
            self.region_vanilla(&mut res, cx0, cz0, n)
        };
        let ns = t.elapsed().as_nanos() as u64;
        self.stats.regions.fetch_add(1, Relaxed);
        self.stats.ns.fetch_add(ns, Relaxed);
        self.stats.ns_max.fetch_max(ns, Relaxed);
        match result {
            Ok(v) => {
                self.pool.lock().unwrap().push(res);
                Ok(v)
            }
            Err(e) => {
                self.stats.errors.fetch_add(1, Relaxed);
                let _ = res.st.synchronize();
                Err(e)
            }
        }
    }
    /// `region`'s kernels with a single tree (biomes.cu).
    fn region_vanilla(
        &self,
        res: &mut Resources,
        cx0: i32,
        cz0: i32,
        n: usize,
    ) -> Result<Vec<u32>, String> {
        (|| -> Result<Vec<u32>, String> {
            let st = res.st.clone();
            st.memset_zeros(&mut res.err).ctx("flags")?;
            let (r, qy0, nqy) = (self.r, self.qy0, self.nqy);
            let mut b = st.launch_builder(&self.k_climate);
            b.arg(&cx0)
                .arg(&cz0)
                .arg(&r)
                .arg(&qy0)
                .arg(&nqy)
                .arg(&mut res.qf);
            unsafe { b.launch(config((r * r * 16) as usize, 32)) }.ctx("climate")?;
            let mut b = st.launch_builder(&self.k_search);
            b.arg(&r)
                .arg(&nqy)
                .arg(&res.qf)
                .arg(&mut res.q)
                .arg(&mut res.best)
                .arg(&mut res.fmin);
            b.arg(&self.e).arg(&self.l).arg(&mut res.err);
            unsafe { b.launch(config(n, 128)) }.ctx("search")?;
            let mut b = st.launch_builder(&self.k_order);
            b.arg(&r)
                .arg(&nqy)
                .arg(&res.q)
                .arg(&res.best)
                .arg(&res.fmin)
                .arg(&self.e)
                .arg(&self.l);
            b.arg(&self.ids).arg(&mut res.out).arg(&mut res.err);
            let blocks = LaunchConfig {
                grid_dim: ((r * r) as u32, 1, 1),
                block_dim: (TILE, 1, 1),
                shared_mem_bytes: 0,
            };
            unsafe { b.launch(blocks) }.ctx("search order")?;
            st.memcpy_dtoh(
                &res.out,
                &mut res.h_out.as_mut_slice().ctx("host buffer")?[..n],
            )
            .ctx("biome readback")?;
            st.memcpy_dtoh(&res.err, res.h_err.as_mut_slice().ctx("host buffer")?)
                .ctx("flag readback")?;
            st.synchronize().ctx("biome wait")?;
            let err = res.h_err.as_slice().ctx("host buffer")?[0];
            if err & (E_STACK | E_EMPTY) != 0 {
                return Err(format!("climate search (flags {err})"));
            }
            Ok(res.h_out.as_slice().ctx("host buffer")?[..n].to_vec())
        })()
    }
    /// `region`'s kernels with mod biome regions (biome_regions.cu): the climate, each column's
    /// tree, the search in it, and the order with a previous leaf per tree.
    fn region_with_owners(
        &self,
        rg: &Regions,
        res: &mut Resources,
        cx0: i32,
        cz0: i32,
        n: usize,
    ) -> Result<Vec<u32>, String> {
        let st = res.st.clone();
        let Some(owners) = res.owners.as_mut() else {
            return Err("no column trees".into());
        };
        st.memset_zeros(&mut res.err).ctx("flags")?;
        let (r, qy0, nqy) = (self.r, self.qy0, self.nqy);
        let mut b = st.launch_builder(&self.k_climate);
        b.arg(&cx0)
            .arg(&cz0)
            .arg(&r)
            .arg(&qy0)
            .arg(&nqy)
            .arg(&mut res.qf);
        unsafe { b.launch(config((r * r * 16) as usize, 32)) }.ctx("climate")?;
        let mut b = st.launch_builder(&rg.k_owner);
        b.arg(&cx0).arg(&cz0).arg(&r);
        b.arg(&rg.legacy).arg(&rg.lo).arg(&rg.hi).arg(&rg.cell);
        b.arg(&rg.ends).arg(&rg.slots).arg(&rg.rt).arg(&mut *owners);
        unsafe { b.launch(config((r * r * 16) as usize, 64)) }.ctx("column trees")?;
        let mut b = st.launch_builder(&self.k_search);
        b.arg(&r)
            .arg(&nqy)
            .arg(&res.qf)
            .arg(&mut res.q)
            .arg(&mut res.best)
            .arg(&mut res.fmin);
        b.arg(&self.e)
            .arg(&self.l)
            .arg(&*owners)
            .arg(&rg.tr)
            .arg(&mut res.err);
        unsafe { b.launch(config(n, 128)) }.ctx("search")?;
        let mut b = st.launch_builder(&self.k_order);
        b.arg(&r)
            .arg(&nqy)
            .arg(&rg.trees)
            .arg(&res.q)
            .arg(&res.best)
            .arg(&res.fmin)
            .arg(&self.e)
            .arg(&self.l);
        b.arg(&*owners)
            .arg(&self.ids)
            .arg(&mut res.out)
            .arg(&mut res.err);
        let blocks = LaunchConfig {
            grid_dim: ((r * r) as u32, 1, 1),
            block_dim: (TILE, 1, 1),
            shared_mem_bytes: 0,
        };
        unsafe { b.launch(blocks) }.ctx("search order")?;
        st.memcpy_dtoh(
            &res.out,
            &mut res.h_out.as_mut_slice().ctx("host buffer")?[..n],
        )
        .ctx("biome readback")?;
        st.memcpy_dtoh(&res.err, res.h_err.as_mut_slice().ctx("host buffer")?)
            .ctx("flag readback")?;
        st.synchronize().ctx("biome wait")?;
        let err = res.h_err.as_slice().ctx("host buffer")?[0];
        if err & (E_STACK | E_EMPTY) != 0 {
            return Err(format!("climate search (flags {err})"));
        }
        Ok(res.h_out.as_slice().ctx("host buffer")?[..n].to_vec())
    }
    /// Each column's tree in the R x R chunks from chunk (`cx0`, `cz0`) (`kbi_owner` alone), at
    /// (chunk z * R + chunk x) * 16 + x * 4 + z: for tests against `RegionSelector::owner`. None
    /// without regions.
    #[doc(hidden)]
    pub fn column_trees(&self, cx0: i32, cz0: i32) -> Option<Result<Vec<i32>, String>> {
        let rg = self.regions.as_ref()?;
        let columns = (self.r * self.r * 16) as usize;
        Some((|| {
            let st = self.ctx.new_stream().ctx("CUDA stream")?;
            let mut owners = st.alloc_zeros::<i32>(columns).ctx("column trees")?;
            let r = self.r;
            let mut b = st.launch_builder(&rg.k_owner);
            b.arg(&cx0).arg(&cz0).arg(&r);
            b.arg(&rg.legacy).arg(&rg.lo).arg(&rg.hi).arg(&rg.cell);
            b.arg(&rg.ends).arg(&rg.slots).arg(&rg.rt).arg(&mut owners);
            unsafe { b.launch(config(columns, 64)) }.ctx("column trees")?;
            let out = st.clone_dtoh(&owners).ctx("column tree readback")?;
            st.synchronize().ctx("column tree wait")?;
            Ok(out)
        })())
    }
}
