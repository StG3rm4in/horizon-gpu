//! Retextured block entities, as Mantle's `RetexturedModel` draws Tinkers' Construct's tables: a
//! mod names, for one block entity, the sprites that replace some of its block model's texture
//! names (`block_entity_retexture`), and the mesher draws the faces reached through those names
//! with them. Kept here: what the client last resolved for each block entity, and the swaps of
//! each section, which a mesh of the section reads. Empty, and never read by the mesher, while no
//! mod retextures anything.
use crate::{
    block_entities::Pos, chunk::block_entity::ModRevision, fast_hash::FxHashMap,
    world::DirtySections,
};
use std::sync::Arc;

/// A section: chunk x, section index in the column, chunk z (as [`DirtySections`] keys it).
pub type SectionKey = (i32, i32, i32);

/// One replaced texture name of a block: its faces whose texture passes through name `name`
/// ([`crate::models::catalog::StateModels::texture_name`]) draw sprite layer `layer` instead,
/// with their own UVs, light, ambient occlusion and tint.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Swap {
    pub name: u16,
    pub layer: u16,
}

/// The layer a face whose texture passes through the names `chain` (nearest first,
/// [`crate::models::catalog::StateModels::texture_chain`]) draws with among a block's `swaps`:
/// the nearest name's swap; `None` keeps the face's own sprite.
#[inline]
pub fn swapped_layer(chain: &[u16], swaps: &[Swap]) -> Option<u16> {
    chain.iter().find_map(|&name| {
        swaps
            .iter()
            .find(|swap| swap.name == name)
            .map(|swap| swap.layer)
    })
}

/// What a mesh of one section reads: the swaps of its retextured blocks.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SectionRetexture {
    /// By the block's index in the section (`y << 8 | z << 4 | x`), ascending; none empty.
    blocks: Vec<(u16, Box<[Swap]>)>,
}
impl SectionRetexture {
    /// The swaps of the block at `x`, `y`, `z` in the section (each 0 to 15).
    #[inline]
    pub fn block(&self, x: i32, y: i32, z: i32) -> Option<&[Swap]> {
        let at = local(x, y, z);
        let index = self.blocks.binary_search_by_key(&at, |(at, _)| *at).ok()?;
        Some(&self.blocks[index].1)
    }
}
/// A block's index in its section.
fn local(x: i32, y: i32, z: i32) -> u16 {
    (((y & 15) << 8) | ((z & 15) << 4) | (x & 15)) as u16
}

/// One block entity as last resolved: the revision it was asked at, its section and its swaps
/// (empty when it answered none, so it is not asked again until it changes).
struct Resolved {
    revision: ModRevision,
    section: SectionKey,
    swaps: Box<[Swap]>,
}

/// Every resolved block entity of a level, and the swaps of each section.
#[derive(Default)]
pub struct Retextures {
    blocks: FxHashMap<Pos, Resolved>,
    sections: FxHashMap<SectionKey, Arc<SectionRetexture>>,
}
impl Retextures {
    /// Whether nothing was resolved: the mesher reads no section's swaps.
    pub fn is_empty(&self) -> bool {
        self.blocks.is_empty()
    }
    /// How many block entities were resolved, swaps or none.
    pub fn len(&self) -> usize {
        self.blocks.len()
    }
    /// The revision of the block entity at `pos` its swaps were last resolved at.
    pub fn revision(&self, pos: Pos) -> Option<ModRevision> {
        self.blocks.get(&pos).map(|resolved| resolved.revision)
    }
    /// The positions resolved, in no order.
    pub fn positions(&self) -> impl Iterator<Item = Pos> + '_ {
        self.blocks.keys().copied()
    }
    /// The swaps of section `key`, for a mesh of it; `None` when none of its blocks has any.
    pub fn section(&self, key: SectionKey) -> Option<Arc<SectionRetexture>> {
        self.sections.get(&key).cloned()
    }
    /// Records the swaps the block entity at `pos`, in section `section`, answered at
    /// `revision`: for each name the first swap given. Marks the section dirty, and returns
    /// true, only when the block's swaps differ from those it had.
    pub fn set(
        &mut self,
        pos: Pos,
        section: SectionKey,
        revision: ModRevision,
        swaps: impl IntoIterator<Item = Swap>,
        dirty: &mut DirtySections,
    ) -> bool {
        let mut kept: Vec<Swap> = Vec::new();
        for swap in swaps {
            if !kept.iter().any(|k| k.name == swap.name) {
                kept.push(swap);
            }
        }
        kept.sort_unstable();
        let swaps: Box<[Swap]> = kept.into();
        let resolved = Resolved {
            revision,
            section,
            swaps: swaps.clone(),
        };
        let unchanged = match self.blocks.insert(pos, resolved) {
            Some(previous) if previous.section == section => previous.swaps == swaps,
            Some(previous) => {
                self.put(previous.section, pos, None, dirty);
                swaps.is_empty()
            }
            None => swaps.is_empty(),
        };
        if unchanged {
            return false;
        }
        self.put(section, pos, Some(swaps), dirty);
        true
    }
    /// Forgets the block entity at `pos` (gone, or its chunk unloaded). Marks its section dirty,
    /// and returns true, when it had swaps.
    pub fn remove(&mut self, pos: Pos, dirty: &mut DirtySections) -> bool {
        let Some(resolved) = self.blocks.remove(&pos) else {
            return false;
        };
        if resolved.swaps.is_empty() {
            return false;
        }
        self.put(resolved.section, pos, None, dirty);
        true
    }
    /// Forgets everything (the sprite layers and texture names changed with the resources); the
    /// resources' own reload remeshes every section.
    pub fn clear(&mut self) {
        self.blocks.clear();
        self.sections.clear();
    }
    /// Section `key` with `swaps` for the block at `pos` (`None` or empty: no swaps), marked dirty
    /// when that changes it.
    fn put(
        &mut self,
        key: SectionKey,
        pos: Pos,
        swaps: Option<Box<[Swap]>>,
        dirty: &mut DirtySections,
    ) {
        let at = local(pos.0, pos.1, pos.2);
        let mut blocks = self
            .sections
            .get(&key)
            .map_or_else(Vec::new, |section| section.blocks.clone());
        let swaps = swaps.filter(|swaps| !swaps.is_empty());
        match (blocks.binary_search_by_key(&at, |(at, _)| *at), swaps) {
            (Ok(index), Some(swaps)) => blocks[index].1 = swaps,
            (Ok(index), None) => {
                blocks.remove(index);
            }
            (Err(index), Some(swaps)) => blocks.insert(index, (at, swaps)),
            (Err(_), None) => return,
        }
        if blocks.is_empty() {
            self.sections.remove(&key);
        } else {
            self.sections
                .insert(key, Arc::new(SectionRetexture { blocks }));
        }
        dirty.insert(key);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn revision(changes: u64) -> ModRevision {
        ModRevision { born: 7, changes }
    }
    fn swap(name: u16, layer: u16) -> Swap {
        Swap { name, layer }
    }
    /// The sections `dirty` holds, sorted.
    fn marked(dirty: &DirtySections) -> Vec<SectionKey> {
        let mut out: Vec<SectionKey> = dirty
            .columns()
            .flat_map(|((x, z), mask)| {
                (0..crate::section_mask::SectionMask::CAPACITY)
                    .filter(move |&sy| mask.contains(sy))
                    .map(move |sy| (x, sy as i32, z))
            })
            .collect();
        out.sort_unstable();
        out
    }

    /// A face takes the swap of the nearest of its names that has one, and keeps its own sprite
    /// when none of them has.
    #[test]
    fn a_face_takes_the_swap_of_its_nearest_name() {
        let swaps = [swap(2, 40), swap(5, 50)];
        assert_eq!(swapped_layer(&[1, 2, 5], &swaps), Some(40));
        assert_eq!(swapped_layer(&[5, 2], &swaps), Some(50));
        assert_eq!(swapped_layer(&[1, 3], &swaps), None);
        assert_eq!(swapped_layer(&[], &swaps), None);
    }

    /// A change marks the block's own section, once; the same answer again marks none, and an
    /// update that only bumps the revision is recorded without a remesh.
    #[test]
    fn a_change_remeshes_one_section_and_the_same_answer_none() {
        let mut retextures = Retextures::default();
        let mut dirty = DirtySections::default();
        let pos = (33, 70, -2);
        let key = (2, 8, -1);
        assert!(retextures.set(pos, key, revision(0), [swap(3, 9)], &mut dirty));
        assert_eq!(marked(&dirty), [key]);
        let section = retextures.section(key).unwrap();
        assert_eq!(section.block(1, 6, 14), Some(&[swap(3, 9)][..]));
        assert_eq!(section.block(1, 6, 13), None);

        let mut dirty = DirtySections::default();
        assert!(!retextures.set(pos, key, revision(1), [swap(3, 9)], &mut dirty));
        assert!(dirty.is_empty());
        assert_eq!(retextures.revision(pos), Some(revision(1)));

        assert!(retextures.set(pos, key, revision(2), [swap(3, 10)], &mut dirty));
        assert_eq!(marked(&dirty), [key]);
        assert_eq!(
            retextures.section(key).unwrap().block(1, 6, 14),
            Some(&[swap(3, 10)][..])
        );
    }

    /// A block entity that answers nothing is remembered without a section or a remesh; one
    /// that stops answering takes its swaps away and remeshes its section.
    #[test]
    fn no_answer_marks_nothing_and_a_withdrawn_one_remeshes() {
        let mut retextures = Retextures::default();
        let mut dirty = DirtySections::default();
        let (pos, key) = ((0, 0, 0), (0, 4, 0));
        assert!(!retextures.set(pos, key, revision(0), [], &mut dirty));
        assert!(dirty.is_empty());
        assert!(retextures.section(key).is_none());
        assert_eq!(retextures.revision(pos), Some(revision(0)));

        assert!(retextures.set(pos, key, revision(1), [swap(1, 2)], &mut dirty));
        let mut dirty = DirtySections::default();
        assert!(retextures.set(pos, key, revision(2), [], &mut dirty));
        assert_eq!(marked(&dirty), [key]);
        assert!(retextures.section(key).is_none());
    }

    /// Swaps are kept sorted, the first given for a name winning; removing the block remeshes
    /// its section and leaves its neighbours' swaps.
    #[test]
    fn swaps_are_sorted_and_removal_keeps_the_neighbours() {
        let mut retextures = Retextures::default();
        let mut dirty = DirtySections::default();
        let key = (0, 0, 0);
        retextures.set(
            (1, 0, 0),
            key,
            revision(0),
            [swap(4, 1), swap(2, 3), swap(4, 9)],
            &mut dirty,
        );
        retextures.set((2, 0, 0), key, revision(0), [swap(1, 1)], &mut dirty);
        let section = retextures.section(key).unwrap();
        assert_eq!(section.block(1, 0, 0), Some(&[swap(2, 3), swap(4, 1)][..]));

        let mut dirty = DirtySections::default();
        assert!(retextures.remove((1, 0, 0), &mut dirty));
        assert_eq!(marked(&dirty), [key]);
        let section = retextures.section(key).unwrap();
        assert_eq!(section.block(1, 0, 0), None);
        assert_eq!(section.block(2, 0, 0), Some(&[swap(1, 1)][..]));
        assert!(!retextures.remove((1, 0, 0), &mut dirty));
    }
}
