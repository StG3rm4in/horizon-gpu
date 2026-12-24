//! What the GPU gives for a chunk's terrain, in the place it takes in Minecraft 26.4's one walk per
//! column (`material_stage::build_terrain_fused`): the fill's block codes, which stand for the
//! density and the aquifer; the carving mask with the substances of its cells; or the final states
//! of the whole walk.
use super::*;
use crate::worldgen::{
    aquifer::AquiferError,
    carver::generate_carving_mask_seeded,
    carving::CarvedSubstance,
    terrain::{
        TerrainError, check_noise_sections, check_noise_states, fill_noise_codes,
        fill_noise_sections, fill_noise_states,
    },
};
use horizon_core::{carving::CarvingMask, density::Beardifier};

/// The fill of a chunk from the GPU (`GpuFinalDensity::chunk_blocks`).
pub(super) struct GpuFill {
    /// The code of each cell, in the volume's order: 0 positive density, 1 air, 2 default fluid,
    /// 3 lava, 8 solid by the aquifer's pressure, plus 4 for a scheduled fluid update.
    pub(super) codes: Vec<i8>,
    /// The Y above which a non-positive density is air, with aquifers.
    air_above: Option<i32>,
    /// What codes 1, 2 and 3 write.
    fluids: [BlockStateId; 3],
    /// HORIZON_GPU_SURFACE: the final states of the whole walk (`fill_noise_states`).
    states: Option<Vec<u32>>,
    /// HORIZON_GPU_SECTIONS: the same as compact sections (`fill_noise_sections`).
    sections: Option<Vec<u32>>,
}
impl GpuFill {
    /// A density of the sign the walk reads for each cell: positive for a solid one, else negative,
    /// so that the walk asks [`CodeAquifer`]. False when the volume is not the codes'.
    pub(super) fn density(&self, out: &mut [f32]) -> bool {
        if out.len() != self.codes.len() {
            return false;
        }
        for (value, &code) in out.iter_mut().zip(&self.codes) {
            *value = if code == 0 { 1.0 } else { -1.0 };
        }
        true
    }
}

/// The substance a code stands for (`fluids`: what 1, 2 and 3 write), and whether its fluid update
/// is scheduled.
fn substance(code: i8, fluids: [BlockStateId; 3]) -> CarvedSubstance {
    let state = match code & 3 {
        _ if code & 8 != 0 => None,
        0 => None,
        kind => Some(fluids[kind as usize - 1]),
    };
    (state, code & 4 != 0)
}

/// The substances the GPU's aquifer computed for the cells of its carving mask, by their rank in the
/// mask's bit order.
pub(super) struct CarvedCodes<'a> {
    codes: &'a [i8],
    words: &'a [u64],
    /// The cells before each word.
    ranks: Vec<u32>,
    min_y: i32,
    height: i32,
    corner: [i32; 2],
}
impl<'a> CarvedCodes<'a> {
    fn new(codes: &'a [i8], mask: &'a CarvingMask, pos: ChunkPos) -> Self {
        let words = mask.words();
        let mut before = 0u32;
        let ranks = words
            .iter()
            .map(|word| {
                let rank = before;
                before += word.count_ones();
                rank
            })
            .collect();
        Self {
            codes,
            words,
            ranks,
            min_y: mask.min_y(),
            height: mask.height(),
            corner: [pos.x.wrapping_shl(4), pos.z.wrapping_shl(4)],
        }
    }
    /// The code of a cell of the mask.
    fn code(&self, [x, y, z]: [i32; 3]) -> i8 {
        let column = (z - self.corner[1]) + (x - self.corner[0]) * 16;
        let index = (y - self.min_y + column * self.height) as usize;
        let before = self.words[index / 64] & ((1u64 << (index % 64)) - 1);
        self.codes[(self.ranks[index / 64] + before.count_ones()) as usize]
    }
}

/// The aquifer of a chunk whose fill came from the GPU, for the walk: its codes answer for the cells
/// of the fill, and the GPU's substances, or the CPU's aquifer, for the carved ones.
pub(super) struct CodeAquifer<'a> {
    fill: &'a GpuFill,
    minimum: [i32; 3],
    height: i32,
    carved: Option<CarvedCodes<'a>>,
    cpu: Option<&'a mut (dyn TerrainAquifer + 'static)>,
    schedule: bool,
}
impl<'a> CodeAquifer<'a> {
    pub(super) fn new(
        fill: &'a GpuFill,
        volume: DensityVolume,
        carved: Option<CarvedCodes<'a>>,
        cpu: Option<&'a mut (dyn TerrainAquifer + 'static)>,
    ) -> Self {
        Self {
            fill,
            minimum: volume.minimum(),
            height: volume.sizes()[1] as i32,
            carved,
            cpu,
            schedule: false,
        }
    }
}
impl TerrainAquifer for CodeAquifer<'_> {
    fn compute_substance(
        &mut self,
        context: &mut SamplerContext,
        [x, y, z]: [i32; 3],
        density: f64,
    ) -> Result<Option<BlockStateId>, AquiferError> {
        // The walk asks for a carved cell with a density of 0, for one of the fill with the
        // density it read (`GpuFill::density`: never 0).
        let code = if density == 0.0 {
            match (&self.carved, self.cpu.as_deref_mut()) {
                (Some(carved), _) => carved.code([x, y, z]),
                (None, Some(cpu)) => {
                    let state = cpu.compute_substance(context, [x, y, z], density)?;
                    self.schedule = cpu.should_schedule_fluid_update();
                    return Ok(state);
                }
                (None, None) => return Err(AquiferError::InvalidGrid),
            }
        } else {
            let [bx, by, bz] = self.minimum;
            let index = ((z - bz) + (x - bx) * 16) * self.height + (y - by);
            self.fill.codes[index as usize]
        };
        let (state, schedule) = substance(code, self.fill.fluids);
        self.schedule = schedule;
        Ok(state)
    }
    fn should_schedule_fluid_update(&self) -> bool {
        self.schedule
    }
    fn air_above_y(&self) -> Option<i32> {
        self.fill.air_above
    }
    fn note_skipped(&mut self) {
        self.schedule = false;
    }
}

impl<R: RandomSource + 'static> Pipeline<R>
where
    R::Positional: Clone + Send + Sync,
{
    /// The chunk's codes from the GPU, or `None` when the CPU fills it. With HORIZON_GPU_SURFACE and
    /// `biomes` (a chunk whose surface the walk builds), its final states too, carved by `mask`, the
    /// CPU's, or by the mask `caves` traces. The carvers of `caves` go along, for the substances of
    /// their cells. `aquifer`: the CPU's, when it is built already; it must agree on the chunk's air
    /// limit.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn gpu_fill(
        &self,
        gpu: &horizon_gpu::GpuFinalDensity,
        pos: ChunkPos,
        volume: DensityVolume,
        chunk: &TerrainChunk<'_, GenBlockStates>,
        beard: Option<&Beardifier>,
        biomes: Option<&SurfaceBiomeRegion>,
        mask: Option<&CarvingMask>,
        caves: &mut Option<horizon_gpu::CaveJob>,
        aquifer: Option<&dyn TerrainAquifer>,
    ) -> Option<GpuFill> {
        let registry = self.data.registry;
        let fluids = [
            chunk.air_state(),
            self.settings.default_fluid,
            registry.default_state("minecraft:lava")?,
        ];
        let mut codes = vec![0i8; volume.size()];
        let (mut states, mut sections) = (None, None);
        // HORIZON_GPU_SURFACE: the chunk's walk runs on the GPU stream of its codes, which do not go
        // back to the GPU. Not next to the box of a mod's density nodes.
        let surface = self
            .surface_gpu
            .as_ref()
            .filter(|sg| sg.eligible_chunk(pos.x, pos.z))
            .zip(biomes);
        let mask = mask.map(|mask| horizon_gpu::CpuMask {
            words: mask.words(),
            min_y: mask.min_y(),
            max_y: mask.min_y() + mask.height() - 1,
        });
        let quarters = surface.and_then(|(sg, biomes)| surface_quarters(sg, pos, biomes));
        let skip = match (surface, &quarters) {
            (Some((sg, _)), Some(quarters)) => {
                let mut out = vec![0u32; volume.size()];
                // HORIZON_GPU_SECTIONS: the GPU sends compact sections instead of the states, for a
                // fresh chunk of the whole height.
                let mut compact = (self.gpu_sections != 0
                    && volume.minimum()[1] == chunk.min_y()
                    && volume.sizes()[1] as i32 == chunk.height()
                    && chunk.is_fresh()
                    && sg.enable_sections(
                        self.section_flags.get_or_init(|| chunk.section_flags()),
                        chunk.air_state().0,
                        self.gpu_sections == 2 || self.surface_test,
                    ))
                .then(Vec::new);
                let (skip, issue) = gpu.chunk_blocks_surface(
                    pos.x,
                    pos.z,
                    beard,
                    &mut codes,
                    sg,
                    quarters,
                    &mut out,
                    mask,
                    caves.as_mut(),
                    self.surface_test,
                    compact.as_mut(),
                );
                if beard.is_some() && skip.is_none() {
                    gpu.note_cpu_fallback();
                }
                if issue == Some(true) {
                    if let Some(v) = &compact {
                        sg.note_sections(!v.is_empty());
                    }
                    states = Some(out);
                    sections = compact.filter(|v| !v.is_empty());
                } else {
                    sg.note_cpu_fallback();
                }
                skip
            }
            _ => {
                if let Some((sg, _)) = surface {
                    sg.note_cpu_fallback();
                }
                match beard {
                    Some(beard) => {
                        let skip =
                            gpu.chunk_blocks_beard(pos.x, pos.z, beard, &mut codes, caves.as_mut());
                        if skip.is_none() {
                            gpu.note_cpu_fallback();
                        }
                        skip
                    }
                    None => gpu.chunk_blocks(pos.x, pos.z, &mut codes, caves.as_mut()),
                }
            }
        }?;
        // A disabled aquifer has no air limit: the GPU took its picker everywhere.
        let limit = skip.max(self.settings.sea_level);
        if aquifer
            .and_then(|aquifer| aquifer.air_above_y())
            .is_some_and(|y| y != limit)
        {
            gpu.note_aquifer_mismatch();
            return None;
        }
        Some(GpuFill {
            codes,
            air_above: self.aquifer.is_some().then_some(limit),
            fluids,
            states,
            sections,
        })
    }
    /// HORIZON_GPU_DENSITY=test: compares the GPU's codes of a chunk with those of the CPU's density
    /// and `aquifer`. The chunk itself stays on the CPU.
    pub(super) fn test_gpu_codes(
        &self,
        gpu: &horizon_gpu::GpuFinalDensity,
        pos: ChunkPos,
        volume: DensityVolume,
        beard: Option<&Beardifier>,
        context: &mut SamplerContext,
        aquifer: &mut dyn TerrainAquifer,
    ) -> Result<(), GeneratorError> {
        let registry = self.data.registry;
        let (Some(air), Some(lava)) = (
            registry.default_state("minecraft:air"),
            registry.default_state("minecraft:lava"),
        ) else {
            return Ok(());
        };
        let mut density = vec![0f32; volume.size()];
        self.router
            .get(RouterField::FinalDensity)
            .sample_volume(context, &mut density, volume)
            .map_err(stage("noise"))?;
        let [min_x, min_y, min_z] = volume.minimum();
        let height = volume.sizes()[1];
        let mut codes = Vec::with_capacity(density.len());
        for (index, &value) in density.iter().enumerate() {
            if value > 0.0 {
                codes.push(0);
                continue;
            }
            let column = (index / height) as i32;
            let cell = [
                min_x + column / 16,
                min_y + (index % height) as i32,
                min_z + column % 16,
            ];
            let code = match aquifer
                .compute_substance(context, cell, f64::from(value))
                .map_err(stage("aquifer"))?
            {
                None => 8,
                Some(state) if state == air => 1,
                Some(state) => {
                    let fluid = if state == self.settings.default_fluid {
                        2
                    } else if state == lava {
                        3
                    } else {
                        return Err(resource("the aquifer gave neither air nor its fluids"));
                    };
                    fluid | (i8::from(aquifer.should_schedule_fluid_update()) * 4)
                }
            };
            codes.push(code);
        }
        gpu.test_codes(pos.x, pos.z, beard, &codes, aquifer.air_above_y());
        Ok(())
    }
    /// The GPU's final states of the whole walk, written once in its place; false when the CPU walks
    /// the chunk (HORIZON_GPU_SURFACE off or in test mode, or a condition the GPU cannot evaluate).
    pub(super) fn write_gpu_states(
        &self,
        chunk: &mut TerrainChunk<'_, GenBlockStates>,
        volume: DensityVolume,
        fill: &GpuFill,
    ) -> Result<bool, TerrainError> {
        if self.surface_test {
            return Ok(false);
        }
        if let (Some(data), 1) = (&fill.sections, self.gpu_sections) {
            fill_noise_sections(chunk, volume, data)?;
            return Ok(true);
        }
        let Some(states) = &fill.states else {
            return Ok(false);
        };
        fill_noise_states(chunk, volume, states)?;
        self.test_gpu_sections(chunk, fill);
        Ok(true)
    }
    /// HORIZON_GPU_SECTIONS=test: compares the GPU's sections of a chunk with those its states leave
    /// in `chunk`.
    fn test_gpu_sections(&self, chunk: &TerrainChunk<'_, GenBlockStates>, fill: &GpuFill) {
        if let (Some(data), Some(sg)) = (&fill.sections, &self.surface_gpu)
            && let Err(e) = check_noise_sections(chunk, data)
        {
            sg.note_sections_mismatch();
            static REPORTED: OnceLock<()> = OnceLock::new();
            if REPORTED.set(()).is_ok() {
                let pos = chunk.position();
                eprintln!("GPU sections: chunk {} {}: {e}", pos.x, pos.z);
            }
        }
    }
    /// HORIZON_GPU_SURFACE=test: compares the GPU's states of a chunk with what the CPU's walk just
    /// left in `chunk`, blocks and post-processing marks. The sections the GPU built from those states
    /// are compared, for HORIZON_GPU_SECTIONS, with a chunk filled from them.
    pub(super) fn test_gpu_states(
        &self,
        chunk: &TerrainChunk<'_, GenBlockStates>,
        volume: DensityVolume,
        fill: &GpuFill,
    ) -> Result<(), TerrainError> {
        let (Some(sg), Some(states)) = (&self.surface_gpu, &fill.states) else {
            return Ok(());
        };
        let pos = chunk.position();
        let result = check_noise_states(chunk, volume, states);
        sg.note_compared(result.is_ok());
        if let Err(e) = result {
            // The first chunks that differ, one line each
            static REPORTED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if REPORTED.fetch_add(1, std::sync::atomic::Ordering::Relaxed) < 8 {
                eprintln!("GPU surface: chunk {} {}: {e}", pos.x, pos.z);
            }
        }
        if fill.sections.is_some() {
            let mut filled = TerrainChunk::new(
                pos,
                self.settings.level_min_y,
                self.settings.level_height,
                self.data.registry,
                self.data.states.clone(),
            )?;
            fill_noise_states(&mut filled, volume, states)?;
            self.test_gpu_sections(&filled, fill);
        }
        Ok(())
    }
    /// `fill_noise` alone from the GPU's codes, for a chunk whose stages run apart (the End's
    /// identity surface).
    pub(super) fn fill_gpu_codes(
        &self,
        chunk: &mut TerrainChunk<'_, GenBlockStates>,
        volume: DensityVolume,
        fill: &GpuFill,
    ) -> Result<(), TerrainError> {
        let [_, fluid, lava] = fill.fluids;
        fill_noise_codes(
            chunk,
            volume,
            &fill.codes,
            self.settings.default_block,
            fluid,
            lava,
        )
    }
    /// The chunk's carving mask, empty unless it `carves`: the GPU's when it traced one (`caves`,
    /// `submit_caves`), else the CPU's. True for the GPU's, whose cells the job's substances then
    /// follow.
    pub(super) fn carving_mask(
        &self,
        worker: &mut WorkerState,
        pos: ChunkPos,
        generation: WorldGenerationContext,
        carves: bool,
        caves: &mut Option<horizon_gpu::CaveJob>,
    ) -> Result<(CarvingMask, bool), GeneratorError> {
        let mut traced = None;
        if let (Some(cg), Some(job)) = (&self.caves_gpu, caves.as_mut()) {
            if cg.wait(job)
                && let Some(words) = cg.mask(job)
            {
                let target = job.target();
                traced = CarvingMask::from_words(target.min_y, target.max_y, words.to_vec()).ok();
            }
            if traced.is_none() {
                cg.note_cpu_fallback();
            }
        }
        let seed_chunk = |origin: ChunkPos| match &self.coordinate_map {
            Some(map) => {
                let [x, z] = map.seed_chunk(origin.x, origin.z);
                ChunkPos::new(x, z)
            }
            None => origin,
        };
        let carvers = &self.data.biome_carvers;
        let cpu_mask = |worker: &mut WorkerState| {
            generate_carving_mask_seeded(
                self.seed,
                pos,
                generation,
                false,
                |origin| {
                    if !carves {
                        return Ok(&[][..]);
                    }
                    self.carver_biome(worker, origin)
                        .map(|id| carvers[id.0 as usize].as_slice())
                },
                &seed_chunk,
            )
            .map_err(stage("carvers"))
        };
        Ok(match traced {
            Some(gpu) if self.caves_test => {
                let cpu = cpu_mask(worker)?;
                if gpu.words() == cpu.words() {
                    (gpu, true)
                } else {
                    if let (Some(cg), Some(job)) = (&self.caves_gpu, caves.take()) {
                        cg.note_mismatch(true);
                        cg.finish(job);
                    }
                    (cpu, false)
                }
            }
            Some(gpu) => (gpu, true),
            None => (cpu_mask(worker)?, false),
        })
    }
    /// The GPU's substances of the cells of `mask`, the mask it traced. In test mode they are
    /// checked against `aquifer`, the CPU's, and dropped when one differs.
    pub(super) fn carved_codes<'a>(
        &self,
        pos: ChunkPos,
        fill: &GpuFill,
        mask: &'a CarvingMask,
        caves: Option<&'a horizon_gpu::CaveJob>,
        context: &mut SamplerContext,
        aquifer: Option<&mut Box<dyn TerrainAquifer>>,
    ) -> Result<Option<CarvedCodes<'a>>, GeneratorError> {
        let (Some(cg), Some(job)) = (&self.caves_gpu, caves) else {
            return Ok(None);
        };
        let cells: usize = mask.words().iter().map(|w| w.count_ones() as usize).sum();
        let Some(codes) = cg.codes(job, cells) else {
            return Ok(None);
        };
        let carved = CarvedCodes::new(codes, mask, pos);
        if let (true, Some(aquifer)) = (self.caves_test, aquifer) {
            for (w, &word) in carved.words.iter().enumerate() {
                let mut bits = word;
                while bits != 0 {
                    let index = (w * 64) as i32 + bits.trailing_zeros() as i32;
                    bits &= bits - 1;
                    let column = index / carved.height;
                    let cell = [
                        carved.corner[0] + ((column >> 4) & 15),
                        carved.min_y + index % carved.height,
                        carved.corner[1] + (column & 15),
                    ];
                    let state = aquifer
                        .compute_substance(context, cell, 0.)
                        .map_err(stage("carvers"))?;
                    // The CPU may leave its update flag up on an air cell, which the walk ignores
                    let expected = (
                        state,
                        aquifer.should_schedule_fluid_update() && state != Some(fill.fluids[0]),
                    );
                    if substance(carved.code(cell), fill.fluids) != expected {
                        cg.note_mismatch(false);
                        return Ok(None);
                    }
                }
            }
        }
        Ok(Some(carved))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The walk reads each code back as the substance it stands for: a cell of the fill from the
    /// codes in the volume's order, a carved cell from its rank in the mask.
    #[test]
    fn the_codes_answer_for_the_aquifer() {
        let fluids = [BlockStateId(1), BlockStateId(2), BlockStateId(3)];
        let volume = DensityVolume::new([16, 16, 16], [32, -16, -48], [1; 3]).unwrap();
        let mut fill = GpuFill {
            codes: vec![0; volume.size()],
            air_above: Some(63),
            fluids,
            states: None,
            sections: None,
        };
        let index = |x: usize, y: usize, z: usize| (z + x * 16) * 16 + y;
        fill.codes[index(1, 2, 3)] = 1;
        fill.codes[index(4, 5, 6)] = 2 + 4;
        fill.codes[index(7, 8, 9)] = 3;
        fill.codes[index(10, 11, 12)] = 8;
        let mut density = vec![f32::NAN; volume.size()];
        assert!(fill.density(&mut density));
        assert_eq!(density[index(0, 0, 0)], 1.0);
        assert_eq!(density[index(10, 11, 12)], -1.0);
        assert!(!fill.density(&mut density[1..]));

        let mut mask = CarvingMask::new(-15, 0).unwrap();
        mask.carve(1, -3, 0).unwrap();
        mask.carve(0, -10, 15).unwrap();
        mask.carve(15, 0, 15).unwrap();
        let carved = [3i8, 8, 2 + 4];
        let carved = CarvedCodes::new(&carved, &mask, ChunkPos::new(2, -3));
        let mut aquifer = CodeAquifer::new(&fill, volume, Some(carved), None);
        let mut context = SamplerContext::default();
        let mut ask = |x: i32, y: i32, z: i32, density: f64| {
            let state = aquifer
                .compute_substance(&mut context, [32 + x, y, -48 + z], density)
                .unwrap();
            (state, aquifer.should_schedule_fluid_update())
        };
        assert_eq!(ask(1, -14, 3, -1.0), (Some(fluids[0]), false));
        assert_eq!(ask(4, -11, 6, -1.0), (Some(fluids[1]), true));
        assert_eq!(ask(7, -8, 9, -1.0), (Some(fluids[2]), false));
        assert_eq!(ask(10, -5, 12, -1.0), (None, false));
        assert_eq!(ask(0, -10, 15, 0.0), (Some(fluids[2]), false));
        assert_eq!(ask(1, -3, 0, 0.0), (None, false));
        assert_eq!(ask(15, 0, 15, 0.0), (Some(fluids[1]), true));
    }
}
