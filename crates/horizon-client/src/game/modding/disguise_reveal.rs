//! The area around the local player where disguised blocks (`native_block_render_disguise`)
//! show their real state while a mod asks (`ClientHost::set_disguise_reveal`): Occultism's
//! third eye. The area follows the player's block, moving at most once every
//! [`MOVE_TICKS`] ticks, and each move remeshes only the loaded sections it changes. It belongs
//! to the player's level: it ends when the player is in another one between two ticks, and a
//! visit to another level in a tick (a command, a mod reading it) leaves it alone, as each
//! level's streaming keeps its own copy.

use super::{BlockStateId, Dim, Game};
use horizon_client::{chunk::Section, world::World};

/// The fewest ticks between two moves of the area (Occultism's third eye updates every 10).
pub(super) const MOVE_TICKS: u32 = 10;
/// The largest radius, in blocks: one section around the player.
const MAX_RADIUS: u8 = 16;
/// How far past its own 16 blocks a section's mesh reads its neighbours' cells (the mesher's
/// padded border): a section this close to the area remeshes too.
const MESH_BORDER: i32 = 2;

/// The reveal a mod asked for, where it is and when it last moved.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct RevealArea {
    /// The level it was set in.
    pub(super) level: Dim,
    /// The block the cube is centred on; `None` until the game has a local player.
    pub(super) centre: Option<[i32; 3]>,
    /// The cube's half side, `1..=MAX_RADIUS`.
    pub(super) radius: u8,
    /// Ticks since the centre last moved (or the area was set).
    pub(super) since_move: u32,
}
impl RevealArea {
    /// The centre and radius the mesher reads, once the area has a centre.
    pub(super) fn placed(&self) -> Option<([i32; 3], u8)> {
        Some((self.centre?, self.radius))
    }
    /// One client tick with the player on `block` (`None` without a local player): whether
    /// the centre moved. It moves at once when it has none, else when the player's block
    /// differs and at least [`MOVE_TICKS`] ticks passed since the last move.
    pub(super) fn tick(&mut self, block: Option<[i32; 3]>) -> bool {
        self.since_move = self.since_move.saturating_add(1);
        let Some(block) = block else {
            return false;
        };
        let due = match self.centre {
            None => true,
            Some(centre) => centre != block && self.since_move >= MOVE_TICKS,
        };
        if due {
            self.centre = Some(block);
            self.since_move = 0;
        }
        due
    }
}

impl Game<'_> {
    /// `ClientHost::set_disguise_reveal`: shows the real state of disguised blocks within
    /// `reveal.radius` (clamped to `1..=16`) of the local player, or everywhere disguised again
    /// with `None`. The same radius again changes nothing, so a mod may call it every tick
    /// while its effect lasts. The sections the old and new areas change remesh.
    pub(super) fn set_disguise_reveal(&mut self, reveal: Option<mod_api::DisguiseReveal>) {
        self.leave_disguise_reveal_level();
        let radius = reveal.map(|reveal| reveal.radius.clamp(1, MAX_RADIUS));
        if radius == self.disguise_reveal.as_ref().map(|area| area.radius) {
            return;
        }
        let old = self.disguise_reveal.take().and_then(|area| area.placed());
        let (level, centre) = (self.dim, self.local_block());
        self.disguise_reveal = radius.map(|radius| RevealArea {
            level,
            centre,
            radius,
            since_move: 0,
        });
        self.remesh_disguise_reveal(old);
    }

    /// Moves the area to the local player's block when [`RevealArea::tick`] says so, once per
    /// client tick, or ends it when the player is in another level.
    pub(super) fn tick_disguise_reveal(&mut self) {
        self.leave_disguise_reveal_level();
        if self.disguise_reveal.is_none() {
            return;
        }
        let block = self.local_block();
        let Some(area) = self.disguise_reveal.as_mut() else {
            return;
        };
        let old = area.placed();
        if area.tick(block) {
            self.remesh_disguise_reveal(old);
        }
    }

    /// Drops the area with the level in place (a respawn into a new client level, closing the
    /// world): its sections remesh disguised.
    pub(super) fn end_disguise_reveal(&mut self) {
        self.set_disguise_reveal(None);
        // A client level replaced before this (a respawn) brings a streaming of its own.
        self.streaming.disguise_reveal = None;
    }

    /// Drops an area set in a level other than the one in place (the player changed level
    /// since): that level, when parked, forgets it and remeshes its sections disguised.
    fn leave_disguise_reveal_level(&mut self) {
        let Some(area) = self.disguise_reveal else {
            return;
        };
        if area.level == self.dim {
            return;
        }
        self.disguise_reveal = None;
        let Some(parked) = self.levels.parked.get_mut(&area.level) else {
            return;
        };
        parked.streaming.disguise_reveal = None;
        let areas: Vec<([i32; 3], u8)> = area.placed().into_iter().collect();
        let disguise: &[u32] = &self.pack.context.disguise_states;
        for key in reveal_sections(&parked.world, &areas, Some(disguise)) {
            parked.world.dirty_sections.insert(key);
        }
    }

    /// Hands the area to the mesher and marks dirty the loaded sections whose mesh it changes
    /// since `old`: those reaching the old or the new area and next to a section of either
    /// that holds a disguised state.
    fn remesh_disguise_reveal(&mut self, old: Option<([i32; 3], u8)>) {
        let new = self.disguise_reveal.as_ref().and_then(RevealArea::placed);
        self.streaming.disguise_reveal = new;
        if old == new {
            return;
        }
        let areas: Vec<([i32; 3], u8)> = old.into_iter().chain(new).collect();
        let disguise: &[u32] = &self.pack.context.disguise_states;
        for key in reveal_sections(&self.world, &areas, Some(disguise)) {
            self.world.dirty_sections.insert(key);
        }
    }

    /// The local player's block.
    fn local_block(&self) -> Option<[i32; 3]> {
        let p = self.player.as_ref()?.position;
        Some([p.x.floor() as i32, p.y.floor() as i32, p.z.floor() as i32])
    }

    /// The state the terrain draws for `state` at `pos`: its real state within the reveal,
    /// else [`Game::shown_state`].
    pub(super) fn shown_state_at(&self, state: BlockStateId, pos: [i32; 3]) -> BlockStateId {
        match self.streaming.disguise_reveal {
            Some(area) if within(area, pos) => state,
            _ => self.shown_state(state),
        }
    }
}

/// Whether `pos` lies in the cube of half side `radius` around `centre`.
pub(super) fn within((centre, radius): ([i32; 3], u8), pos: [i32; 3]) -> bool {
    pos.iter()
        .zip(centre)
        .all(|(&at, centre)| at.abs_diff(centre) <= u32::from(radius))
}

/// The loaded sections, as dirty-section keys `(chunk x, section index, chunk z)`, sorted and
/// without repeats, whose mesh can change when `areas` (centre and radius) are revealed or
/// hidden again: those whose padded cells reach an area. With a disguise table, only those
/// next to (or being) a section that reaches an area with its own blocks and whose palette
/// holds a state the table disguises; an empty table marks nothing.
pub(super) fn reveal_sections(
    world: &World,
    areas: &[([i32; 3], u8)],
    disguise: Option<&[u32]>,
) -> Vec<(i32, i32, i32)> {
    let mut holders = Vec::new();
    if let Some(disguise) = disguise {
        for &(centre, radius) in areas {
            each_section(world, centre, i32::from(radius), |key, section| {
                if holds_disguise(section, disguise) {
                    holders.push(key);
                }
            });
        }
    }
    let mut marked = Vec::new();
    for &(centre, radius) in areas {
        each_section(world, centre, i32::from(radius) + MESH_BORDER, |key, _| {
            if disguise.is_none() || holders.iter().any(|&holder| next_to(key, holder)) {
                marked.push(key);
            }
        });
    }
    marked.sort_unstable();
    marked.dedup();
    marked
}

/// Calls `f` with every loaded section holding a block within `reach` of `centre` on each
/// axis, and its key.
fn each_section(
    world: &World,
    centre: [i32; 3],
    reach: i32,
    mut f: impl FnMut((i32, i32, i32), &Section),
) {
    let [x, y, z] = centre;
    let span = |at: i32| (at.saturating_sub(reach) >> 4)..=(at.saturating_add(reach) >> 4);
    for chunk_x in span(x) {
        for chunk_z in span(z) {
            let Some(chunk) = world.chunks.get(&(chunk_x, chunk_z)) else {
                continue;
            };
            let bottom = chunk.min_y() >> 4;
            for section_y in span(y) {
                let index = section_y - bottom;
                let section = usize::try_from(index)
                    .ok()
                    .and_then(|index| chunk.sections.get(index));
                if let Some(section) = section {
                    f((chunk_x, index, chunk_z), section);
                }
            }
        }
    }
}

/// Whether the section's palette lists a state `disguise` draws as another (a palette entry
/// no block uses any more still counts).
fn holds_disguise(section: &Section, disguise: &[u32]) -> bool {
    let disguised = |id: u32| disguise.get(id as usize).is_some_and(|&shown| shown != id);
    match section.blocks.palette() {
        Some(_) => section.blocks.maybe_has(disguised),
        None => section.blocks.has(disguised),
    }
}

/// Whether two section keys are the same or touch, edges and corners included.
fn next_to(a: (i32, i32, i32), b: (i32, i32, i32)) -> bool {
    a.0.abs_diff(b.0) <= 1 && a.1.abs_diff(b.1) <= 1 && a.2.abs_diff(b.2) <= 1
}
