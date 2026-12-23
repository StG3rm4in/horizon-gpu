//! Which game version each stage's kernels are proved for.
//!
//! A kernel follows one version's arithmetic and walk orders, bit for bit. After a change of game
//! version it still compiles and still answers, with blocks that are almost right. So each stage
//! names the version it was compared with the CPU for, block for block, and [`admit`] refuses it
//! for any other: the CPU does the work, and the log says so once per stage. A stage asked to run
//! in its `test` mode is let through whatever the version, since that mode only compares and the
//! chunk keeps the CPU's blocks: it is how a stage gets proved.
//!
//! To prove a stage: run its `test` mode over the parity zones (`tools/gpu_worldgen.py`), then turn
//! its line of [`KERNELS`] into `Proof::For("<version>")`, build, and compare whole worlds with the
//! stage on. There is no switch around the table: a build that runs an unproved stage says so in
//! its source.
use horizon_core::version::VERSION_ID;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};

/// A stage of the GPU. Each has its own variable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    /// final_density (`HORIZON_GPU_DENSITY`)
    Density,
    /// The aquifers' substances, with the density (`HORIZON_GPU_AQUIFERS=0` leaves them out)
    Aquifer,
    /// The walk of the columns: surface rules, veins, carved cells (`HORIZON_GPU_SURFACE`)
    Surface,
    /// Compact sections, built from the surface's states (`HORIZON_GPU_SECTIONS`)
    Sections,
    /// The ores' blobs (`HORIZON_GPU_ORES`)
    Ores,
    /// The carving mask (`HORIZON_GPU_CAVES`)
    Caves,
    /// The biomes of regions of chunks (`HORIZON_GPU_BIOMES`)
    Biomes,
    /// Biome searches (`HORIZON_GPU_LOCATE`)
    Locate,
    /// Chunk light (`HORIZON_GPU_LIGHT`)
    Light,
    /// Geodes (`HORIZON_GPU_GEODES`)
    Geodes,
    /// Explosion exposure rays (`HORIZON_GPU_TNT`)
    Exposure,
}

/// What a stage does: nothing, the work, or the work next to the CPU's to compare them (the chunk
/// then keeps the CPU's result).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageMode {
    Off,
    On,
    Test,
}

/// What is known of a stage's kernels.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Proof {
    /// Compared with the CPU, block for block, for this version.
    For(&'static str),
    /// Written after this version's CPU code, not compared with it yet.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "no stage between a port and its proof now")
    )]
    Ported(&'static str),
    /// Written for this version, whose stage no longer exists as such: not even a comparison makes
    /// sense, `test` is refused too.
    #[cfg_attr(
        not(test),
        allow(dead_code, reason = "every stage exists in this version")
    )]
    Gone(&'static str),
}

/// A line of the table: the stage, its name in the log, its variable, what is known of it.
type Kernels = (Stage, &'static str, &'static str, Proof);

/// Every stage, in the order of [`Stage`].
static KERNELS: [Kernels; 11] = [
    (
        Stage::Density,
        "final_density",
        "HORIZON_GPU_DENSITY",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Aquifer,
        "aquifers",
        "HORIZON_GPU_DENSITY",
        Proof::For("26.4.1"),
    ),
    // 26.4 fuses the fill, the surface rules and the carvers into one walk per column
    // (`ChunkTerrainBuilder.fillChunk`): the surface's kernels do that whole walk.
    (
        Stage::Surface,
        "surface",
        "HORIZON_GPU_SURFACE",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Sections,
        "sections",
        "HORIZON_GPU_SECTIONS",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Ores,
        "ores",
        "HORIZON_GPU_ORES",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Caves,
        "caves",
        "HORIZON_GPU_CAVES",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Biomes,
        "biomes",
        "HORIZON_GPU_BIOMES",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Locate,
        "locate",
        "HORIZON_GPU_LOCATE",
        Proof::For("26.4.1"),
    ),
    // 26.4 leaves light.cu, geodes.cu and exposure.cu as they were for 26.3.
    (
        Stage::Light,
        "light",
        "HORIZON_GPU_LIGHT",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Geodes,
        "geodes",
        "HORIZON_GPU_GEODES",
        Proof::For("26.4.1"),
    ),
    (
        Stage::Exposure,
        "exposure",
        "HORIZON_GPU_TNT",
        Proof::For("26.4.1"),
    ),
];

/// The mode a variable asks for: `1` (and `wait`, the density's) or `test`; anything else is off.
fn wanted(value: Option<&str>) -> StageMode {
    match value {
        Some("1" | "wait") => StageMode::On,
        Some("test") => StageMode::Test,
        _ => StageMode::Off,
    }
}

/// Whether a stage known by `proof` may run as `wanted` in a game of version `version`.
fn decide(version: &str, proof: Proof, wanted: StageMode) -> Result<StageMode, String> {
    match (wanted, proof) {
        (StageMode::Off, _) => Ok(StageMode::Off),
        (_, Proof::For(v)) if v == version => Ok(wanted),
        (_, Proof::Gone(v)) => Err(format!(
            "its kernels follow Minecraft {v}, whose stage no longer exists in {version}"
        )),
        (StageMode::Test, _) => Ok(StageMode::Test),
        (StageMode::On, Proof::For(v)) => Err(format!(
            "its kernels are proved for Minecraft {v}, not for {version}"
        )),
        (StageMode::On, Proof::Ported(v)) => Err(format!(
            "its kernels are ported to Minecraft {v} but not proved identical to the CPU yet"
        )),
    }
}

/// The table's line of a stage.
fn line(stage: Stage) -> &'static Kernels {
    &KERNELS[stage as usize]
}

/// Lets a stage run as `wanted`, or says why it stays on the CPU: once per stage in the log, each
/// time to the caller.
pub(crate) fn admit_as(stage: Stage, wanted: StageMode) -> Result<StageMode, String> {
    static SAID: AtomicU32 = AtomicU32::new(0);
    let &(_, name, variable, proof) = line(stage);
    decide(VERSION_ID, proof, wanted).map_err(|why| {
        let bit = 1u32 << stage as u32;
        if SAID.fetch_or(bit, Relaxed) & bit == 0 {
            let test = if matches!(proof, Proof::Gone(_)) {
                String::new()
            } else {
                format!(" ({variable}=test compares them with the CPU)")
            };
            log::warn!("GPU {name}: stays on the CPU: {why}{test}");
        }
        why
    })
}

/// [`admit_as`] with the mode the stage's own variable asks for. A constructor called without its
/// variable wants the stage on.
pub fn admit(stage: Stage) -> Result<StageMode, String> {
    let value = std::env::var(line(stage).2).ok();
    let mode = match wanted(value.as_deref()) {
        StageMode::Off => StageMode::On,
        mode => mode,
    };
    admit_as(stage, mode)
}

/// What a stage does in this process: what its variable asks for, or [`StageMode::Off`] when its
/// kernels are not proved for this version of the game (said once in the log). The stages'
/// constructors apply the same rule; a caller that asks first saves itself their refusal.
pub fn stage_mode(stage: Stage) -> StageMode {
    let value = std::env::var(line(stage).2).ok();
    admit_as(stage, wanted(value.as_deref())).unwrap_or(StageMode::Off)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_table_follows_the_stages() {
        for (i, line) in KERNELS.iter().enumerate() {
            assert_eq!(line.0 as usize, i, "{}", line.1);
        }
        assert_eq!(Stage::Exposure as usize + 1, KERNELS.len());
    }

    #[test]
    fn a_stage_runs_only_for_the_version_it_is_proved_for() {
        use StageMode::{Off, On, Test};
        let proved = Proof::For("26.4.1");
        assert_eq!(decide("26.4.1", proved, On), Ok(On));
        assert_eq!(decide("26.4.1", proved, Test), Ok(Test));
        assert!(decide("26.4.2", proved, On).is_err());
        assert_eq!(decide("26.4.2", proved, Test), Ok(Test));
        // Ported is not proved, even for its own version.
        let ported = Proof::Ported("26.4.1");
        assert!(decide("26.4.1", ported, On).is_err());
        assert_eq!(decide("26.4.1", ported, Test), Ok(Test));
        // A stage that no longer exists has nothing to compare.
        let gone = Proof::Gone("26.3");
        assert!(decide("26.4.1", gone, On).is_err());
        assert!(decide("26.4.1", gone, Test).is_err());
        for proof in [proved, ported, gone] {
            assert_eq!(decide("26.4.1", proof, Off), Ok(Off));
        }
    }

    #[test]
    fn the_variables_values() {
        assert_eq!(wanted(None), StageMode::Off);
        for off in ["", "0", "false", "on", "2"] {
            assert_eq!(wanted(Some(off)), StageMode::Off, "{off:?}");
        }
        assert_eq!(wanted(Some("1")), StageMode::On);
        assert_eq!(wanted(Some("wait")), StageMode::On);
        assert_eq!(wanted(Some("test")), StageMode::Test);
    }

    /// Every stage is proved for 26.4.1. A port to another version says here which are not yet.
    #[test]
    fn the_stages_proved_for_this_version_run() {
        for (_, name, _, proof) in &KERNELS {
            assert_eq!(
                decide("26.4.1", *proof, StageMode::On),
                Ok(StageMode::On),
                "{name}"
            );
        }
    }
}
