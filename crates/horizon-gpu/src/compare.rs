//! `HORIZON_GPU_DENSITY=test`: each chunk's densities and aquifer codes next to the CPU's. The
//! chunk keeps the CPU's blocks, whatever is found here.
use horizon_core::density::{DensitySampler, SamplerContext};
use horizon_core::noise::DensityVolume;
use std::fmt::{Debug, Write as _};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering::Relaxed};

/// The chunks compared for one kind of value.
#[derive(Default)]
struct Tally {
    chunks: AtomicU64,
    /// Chunks with at least one cell that differs
    different: AtomicU64,
    /// Cells that differ, in all of them
    cells: AtomicU64,
    /// Chunks the GPU did not answer for
    missing: AtomicU64,
}

/// What a dimension's chunks are compared with, and what was found.
pub(crate) struct Comparison {
    cpu: Arc<dyn DensitySampler>,
    min_y: i32,
    densities: Tally,
    codes: Tally,
}

/// The cells where `same` fails: their number and the first one.
fn differences<T: Copy>(gpu: &[T], cpu: &[T], same: impl Fn(T, T) -> bool) -> Option<(u64, usize)> {
    let mut found = None;
    for (i, (&a, &b)) in gpu.iter().zip(cpu).enumerate() {
        if !same(a, b) {
            found = Some(found.map_or((1, i), |(n, first): (u64, usize)| (n + 1, first)));
        }
    }
    found
}

/// Two densities the terrain cannot tell apart: the same bits, or two NaN whatever their payload.
fn same_density(a: f32, b: f32) -> bool {
    a.to_bits() == b.to_bits() || (a.is_nan() && b.is_nan())
}

/// The block of cell `index` of a chunk, in `fill_noise` order: X, then Z, then Y.
fn block(chunk: [i32; 2], min_y: i32, height: usize, index: usize) -> [i32; 3] {
    let column = (index / height) as i32;
    [
        chunk[0] * 16 + (column >> 4),
        min_y + (index % height) as i32,
        chunk[1] * 16 + (column & 15),
    ]
}

impl Tally {
    /// Counts a compared chunk; the first ones that differ go to the log.
    fn note<T: Copy + Debug>(
        &self,
        what: &str,
        chunk: [i32; 2],
        min_y: i32,
        [gpu, cpu]: [&[T]; 2],
        same: impl Fn(T, T) -> bool,
    ) -> bool {
        const REPORTED: u64 = 10;
        self.chunks.fetch_add(1, Relaxed);
        let Some((cells, first)) = differences(gpu, cpu, same) else {
            return true;
        };
        self.cells.fetch_add(cells, Relaxed);
        if self.different.fetch_add(1, Relaxed) < REPORTED {
            let [x, y, z] = block(chunk, min_y, gpu.len() / 256, first);
            let message = format!(
                "{what}: chunk {} {}: {cells} cells differ, the first at {x} {y} {z}: GPU {:?}, CPU {:?}",
                chunk[0], chunk[1], gpu[first], cpu[first]
            );
            log::error!("{message}");
            eprintln!("{message}");
        }
        false
    }

    fn summary(&self, what: &str, out: &mut String) {
        let _ = write!(
            out,
            "{} chunks of {what} compared, {} differ ({} cells), {} without an answer from the GPU",
            self.chunks.load(Relaxed),
            self.different.load(Relaxed),
            self.cells.load(Relaxed),
            self.missing.load(Relaxed)
        );
    }
}

impl Comparison {
    pub(crate) fn new(cpu: Arc<dyn DensitySampler>, min_y: i32) -> Self {
        Self {
            cpu,
            min_y,
            densities: Tally::default(),
            codes: Tally::default(),
        }
    }

    /// Compares a chunk's densities, `gpu`, with the CPU's plain volume. (The terrain walk's own
    /// buffer is no reference: it may hold only a sign in the cells it finds uniform.)
    pub(crate) fn density(&self, name: &str, chunk: [i32; 2], gpu: Option<&[f32]>) -> bool {
        let Some(gpu) = gpu else {
            self.densities.missing.fetch_add(1, Relaxed);
            return false;
        };
        let mut cpu = vec![0.0f32; gpu.len()];
        let sampled = DensityVolume::new(
            [16, (gpu.len() / 256) as i32, 16],
            [chunk[0] * 16, self.min_y, chunk[1] * 16],
            [1; 3],
        )
        .map_err(|e| format!("{e:?}"))
        .and_then(|volume| {
            self.cpu
                .sample_volume(&mut SamplerContext::cached(), &mut cpu, volume)
                .map_err(|e| format!("{e:?}"))
        });
        if let Err(e) = sampled {
            log::error!("GPU final_density ({name}): the CPU's reference failed: {e}");
            self.densities.missing.fetch_add(1, Relaxed);
            return false;
        }
        self.densities.note(
            &format!("GPU final_density ({name}), test"),
            chunk,
            self.min_y,
            [gpu, &cpu[..]],
            same_density,
        )
    }

    /// Compares a chunk's block codes; `limits` are the Y above which there is only air, the GPU's
    /// and the CPU's.
    pub(crate) fn codes(
        &self,
        name: &str,
        chunk: [i32; 2],
        gpu: Option<(&[i8], i32)>,
        (cpu, air_above): (&[i8], Option<i32>),
    ) -> bool {
        let Some((gpu, limit)) = gpu else {
            self.codes.missing.fetch_add(1, Relaxed);
            return false;
        };
        let same = self.codes.note(
            &format!("GPU aquifers ({name}), test"),
            chunk,
            self.min_y,
            [gpu, cpu],
            |a, b| a == b,
        );
        if air_above.is_some_and(|y| y != limit) {
            log::error!(
                "GPU aquifers ({name}), test: chunk {} {}: air above {limit}, {air_above:?} on the CPU",
                chunk[0],
                chunk[1]
            );
            if same {
                self.codes.different.fetch_add(1, Relaxed);
            }
            return false;
        }
        same
    }

    pub(crate) fn summary(&self) -> String {
        let mut out = String::new();
        self.densities.summary("densities", &mut out);
        out.push_str("; ");
        self.codes.summary("aquifer codes", &mut out);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn differences_are_counted_from_the_first() {
        let same = |a: i8, b: i8| a == b;
        assert_eq!(differences(&[1, 2, 3], &[1, 2, 3], same), None);
        assert_eq!(
            differences(&[1, 2, 3, 4], &[1, 0, 3, 0], same),
            Some((2, 1))
        );
    }

    #[test]
    fn a_zero_keeps_its_sign_and_a_nan_has_no_payload() {
        assert!(same_density(1.5, 1.5));
        assert!(!same_density(0.0, -0.0));
        assert!(same_density(f32::NAN, f32::from_bits(0xffc0_0001)));
        assert!(!same_density(f32::NAN, 0.0));
    }

    /// The cell named in the log is the one the volume's own order gives.
    #[test]
    fn a_cell_is_named_in_the_volumes_order() {
        let volume = DensityVolume::new([16, 24, 16], [-32, -8, 48], [1; 3]).unwrap();
        for position in [[0, 0, 0], [0, 0, 1], [1, 0, 0], [15, 23, 2], [3, 7, 15]] {
            let index = volume.index(position).unwrap();
            let expected = [
                -32 + position[0] as i32,
                -8 + position[1] as i32,
                48 + position[2] as i32,
            ];
            assert_eq!(block([-2, 3], -8, 24, index), expected);
        }
    }
}
