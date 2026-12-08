//! Multiblock patterns in Modonomicon's dense JSON form (`"type": "modonomicon:dense"`), the
//! files Occultism's pentacles and Theurgy's apparatus ship. A [`BlockPattern`] is read once,
//! then checked against the world in any of four horizontal rotations, each wrong cell named at
//! its world position, or listed cell by cell so that a mod can draw a ghost of the build or a
//! picture of it. The same pure code runs on a server and on a client, natively or in wasm: the
//! world is read through a [`PatternWorld`] the mod writes over its host.
//!
//! # The file
//!
//! ```json
//! {
//!   "type": "modonomicon:dense",
//!   "mapping": {
//!     "0": { "type": "modonomicon:tag", "tag": "#mymod:bowls", "display": "mymod:gold_bowl" },
//!     "C": { "type": "modonomicon:tag", "tag": "#minecraft:candles" },
//!     "F": { "type": "modonomicon:block", "block": "minecraft:furnace[lit=true]" },
//!     "+": { "type": "modonomicon:display", "display": "minecraft:stone" }
//!   },
//!   "pattern": [
//!     ["C_F", "_0_", "F C"],
//!     ["+++", "+++", "+++"]
//!   ]
//! }
//! ```
//!
//! - `pattern` is a list of layers, the **top layer first**. A layer is a list of rows, the
//!   **northernmost row first** (rows run north to south, along `z`). A row is a string whose
//!   characters are its cells, the **westernmost first** (columns run west to east, along `x`).
//!   These are Patchouli's conventions, which Modonomicon's format follows; this module makes them
//!   the engine's rule.
//! - Every row has the same length and every layer the same number of rows: at most 32 cells on
//!   a side, and at most 64 keys in `mapping`.
//! - `0` is the centre and stands exactly once: the pattern is placed by it. Without a mapping it
//!   accepts anything; with one, its cell is checked like any other.
//! - `_` accepts anything and a space requires air, unless `mapping` redefines them. Every other
//!   character must be a key of `mapping`, one character each.
//! - A `mapping` entry is one of:
//!   - `modonomicon:block` (or `modonomicon:blockstate`): `block` is a block id with optional
//!     properties, `minecraft:furnace[lit=true]`. The state found must be of that block and have
//!     every listed property; the others are free.
//!   - `modonomicon:tag`: `tag` is `#namespace:path`, with optional properties as for a block.
//!   - `modonomicon:display`: drawn in a preview, never checked. `display` is required.
//!   - `modonomicon:any`: accepts anything.
//!
//!   `display`, optional elsewhere, is the block a preview draws, with optional properties. A
//!   block entry without one draws its own block; a tag entry without one leaves the choice to
//!   the mod.
//! - An id without a namespace is `minecraft`'s. Other top-level keys, `symmetrical` among them,
//!   are ignored: [`BlockPattern::find_rotation`] always tries the four rotations.
//!
//! # Placing and turning
//!
//! `center` is where the `0` cell stands in the world; every other cell keeps its offset from it,
//! a layer below the centre's one block lower. A turned pattern turns about its centre as seen
//! from above, [`PatternRotation::Clockwise90`] taking the pattern's north to east, as vanilla's
//! `Rotation.CLOCKWISE_90` turns a `BlockPos`: a horizontal offset `(x, z)` becomes `(-z, x)`.
//!
//! Properties are compared as written in every rotation: a pattern that names a direction in a
//! property (`facing=east`) matches only when built in that orientation, where Patchouli turns the
//! state it finds back first.
//!
//! # Use
//!
//! ```rust,ignore
//! use mod_api::{BlockKey, BlockPattern, BlockState, LevelRef, PatternWorld, ServerHost};
//! use mod_api::StateConstraint;
//!
//! // Once, where the mod loads, on either side: the file ships inside the mod.
//! let foliot = BlockPattern::parse_dense(
//!     include_bytes!("../pentacles/summon_foliot.json"),
//!     &|id| host.block_key(id),
//! )?;
//!
//! // Server, when a ritual starts at the bowl: the level, read through the host.
//! struct Level<'a> {
//!     host: &'a dyn ServerHost,
//!     level: LevelRef,
//!     air: Vec<BlockKey>, // minecraft:air, cave_air and void_air
//! }
//! impl PatternWorld for Level<'_> {
//!     fn state(&mut self, pos: [i32; 3]) -> Option<BlockState> {
//!         self.host.level_block_state(self.level, pos)
//!     }
//!     fn is_air(&self, state: BlockState) -> bool {
//!         self.air.contains(&state.block())
//!     }
//!     fn matches(&self, state: BlockState, block: BlockKey, properties: &[StateConstraint])
//!         -> Option<bool> {
//!         self.host.block_states().matches(state, block, properties)?.ok()
//!     }
//!     fn in_tag(&self, state: BlockState, tag: &str) -> Option<bool> {
//!         self.host.block_in_tag(state.block(), tag)
//!     }
//! }
//! match foliot.find_rotation(bowl, &mut Level { host, level, air }) {
//!     Ok(rotation) => start_ritual(rotation),
//!     // Name the first few wrong cells to the player.
//!     Err((_, wrong)) => tell_player(&wrong[..wrong.len().min(3)]),
//! }
//!
//! // Client, while the grimoire previews the circle: one ghost per drawn cell.
//! for (pos, _key, block) in foliot.positions(anchor, rotation) {
//!     if let Some(block) = block {
//!         draw_ghost(pos, block);
//!     }
//! }
//! ```
use std::collections::BTreeMap;

use serde_json::{Map, Value};

use crate::{BlockKey, BlockState, StateConstraint};

#[cfg(test)]
#[path = "block_pattern_tests.rs"]
mod tests;

/// The most cells on any side of a pattern.
const MAX_SIDE: usize = 32;
/// The most keys a pattern's `mapping` holds.
const MAX_KEYS: usize = 64;
/// The centre's character.
const CENTER: char = '0';

/// What the cells of one key require of the world.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: a pure helper's value, read from a data file on the side that uses it
pub enum PatternCheck {
    /// Anything, an unloaded chunk included: `_`, the centre without a mapping, and
    /// `modonomicon:any`. Never read.
    Any,
    /// Air (a space): [`PatternWorld::is_air`].
    Air,
    /// A state of `block` with every one of `properties` (`modonomicon:block`).
    Block {
        /// The block.
        block: BlockKey,
        /// The property values required, through [`PatternWorld::matches`]; the block's other
        /// properties are free.
        properties: Vec<StateConstraint>,
    },
    /// A state whose block is in `tag` ([`PatternWorld::in_tag`]), with every one of
    /// `properties` (`modonomicon:tag`).
    Tag {
        /// The block tag's id, without its `#`: `minecraft:candles`.
        tag: String,
        /// The property values required, as for [`PatternCheck::Block`].
        properties: Vec<StateConstraint>,
    },
    /// Nothing: drawn in a preview, never checked nor read (`modonomicon:display`).
    DisplayOnly,
}

/// One key of a pattern's `mapping`: what its cells require and what a preview draws there.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: a pure helper's value, read from a data file on the side that uses it
pub struct PatternEntry {
    /// What the world must hold at each of the key's cells.
    pub check: PatternCheck,
    /// The block drawn there: the entry's `display`, else a block entry's own block. None for a
    /// tag without `display` (draw one of the tag's blocks), and for `_`, a space and an unmapped
    /// centre.
    pub display: Option<BlockKey>,
    /// The drawn state's properties (`[facing=south]`); the block's defaults fill in the rest.
    pub display_properties: Vec<StateConstraint>,
}

impl PatternEntry {
    /// An entry with nothing to draw.
    fn plain(check: PatternCheck) -> Self {
        Self {
            check,
            display: None,
            display_properties: Vec::new(),
        }
    }
}

/// How a pattern is turned about its centre, seen from above (vanilla's `Rotation`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
// exhaustive: the four quarter turns about the vertical axis
// no wire: a pure helper's value, read from a data file on the side that uses it
pub enum PatternRotation {
    /// As written: rows run north to south, columns west to east.
    None,
    /// A quarter turn clockwise: the pattern's north faces east.
    Clockwise90,
    /// A half turn: the pattern's north faces south.
    Clockwise180,
    /// A quarter turn counterclockwise: the pattern's north faces west.
    CounterClockwise90,
}

impl PatternRotation {
    /// The order [`BlockPattern::find_rotation`] tries.
    const ALL: [Self; 4] = [
        Self::None,
        Self::Clockwise90,
        Self::Clockwise180,
        Self::CounterClockwise90,
    ];

    /// `BlockPos.rotate`: a horizontal offset `(x, z)`, turned.
    fn turn(self, x: i32, z: i32) -> (i32, i32) {
        match self {
            Self::None => (x, z),
            Self::Clockwise90 => (-z, x),
            Self::Clockwise180 => (-x, -z),
            Self::CounterClockwise90 => (z, -x),
        }
    }
}

/// A cell the world does not fill as the pattern requires.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: a pure helper's value, read from a data file on the side that uses it
pub struct PatternMismatch {
    /// Where the cell stands in the world.
    pub pos: [i32; 3],
    /// The cell's character in the pattern.
    pub key: char,
    /// What stands there; None where the world could not say (a chunk that isn't loaded).
    pub found: Option<BlockState>,
}

/// Why [`BlockPattern::parse_dense`] refused a file.
#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
// no wire: a pure helper's value, read from a data file on the side that uses it
pub enum BlockPatternError {
    /// Not JSON, or a field missing or of the wrong JSON type; the text says which.
    Json(String),
    /// A `type`, of the file or of a mapping entry, this reader does not know.
    UnknownType(String),
    /// No cell is the centre `0`, an empty pattern included.
    NoCenter,
    /// More than one cell is the centre `0`.
    ManyCenters,
    /// A row whose length, or a layer whose number of rows, differs from the first one's.
    Ragged {
        /// The layer, 0 for the top one.
        layer: usize,
        /// The first row of that layer that is too long, too short, missing or extra.
        row: usize,
    },
    /// A cell's character that is not a key of the mapping.
    UnknownKey(char),
    /// A block id the resolver does not know.
    UnknownBlock(String),
    /// A block or tag that is not `namespace:path` with an optional `[name=value,...]`.
    BadState(String),
    /// More than 32 cells on a side, or more than 64 keys in the mapping.
    TooLarge,
}

impl std::fmt::Display for BlockPatternError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Json(message) => write!(f, "not a dense pattern: {message}"),
            Self::UnknownType(kind) => write!(f, "unknown type {kind}"),
            Self::NoCenter => f.write_str("no centre cell '0'"),
            Self::ManyCenters => f.write_str("more than one centre cell '0'"),
            Self::Ragged { layer, row } => {
                write!(f, "layer {layer}, row {row} differs in size from the first")
            }
            Self::UnknownKey(key) => write!(f, "{key:?} is not a key of the mapping"),
            Self::UnknownBlock(id) => write!(f, "unknown block {id}"),
            Self::BadState(text) => write!(f, "{text:?} is not an id with [name=value,...]"),
            Self::TooLarge => write!(
                f,
                "more than {MAX_SIDE} cells on a side or {MAX_KEYS} keys in the mapping"
            ),
        }
    }
}

impl std::error::Error for BlockPatternError {}

/// What [`BlockPattern::check`] reads of the world. A mod implements it over its host: on a
/// server with `level_block_state`, [`BlockStates::matches`](crate::BlockStates::matches) and
/// `block_in_tag`; on a client with the client's reads of the same.
pub trait PatternWorld {
    /// The state at `pos`. None where the world can't say (a chunk that isn't loaded, a `y`
    /// outside the world), which is a mismatch.
    fn state(&mut self, pos: [i32; 3]) -> Option<BlockState>;
    /// Whether `state` is air (`BlockState.isAir`: air, cave air and void air).
    fn is_air(&self, state: BlockState) -> bool;
    /// Whether `state`, a state of `block`, has every one of `properties`, never empty. None (an
    /// unknown property or value) is a mismatch.
    fn matches(
        &self,
        state: BlockState,
        block: BlockKey,
        properties: &[StateConstraint],
    ) -> Option<bool>;
    /// Whether `state`'s block is in the block tag `tag` (`minecraft:candles`, without `#`).
    /// None is a mismatch.
    fn in_tag(&self, state: BlockState, tag: &str) -> Option<bool>;
}

impl PatternCheck {
    /// Whether `state` passes, asking `world` what the check needs.
    fn accepts(&self, state: BlockState, world: &dyn PatternWorld) -> bool {
        let has = |block: BlockKey, properties: &[StateConstraint]| {
            properties.is_empty() || world.matches(state, block, properties) == Some(true)
        };
        match self {
            Self::Any | Self::DisplayOnly => true,
            Self::Air => world.is_air(state),
            Self::Block { block, properties } => state.block() == *block && has(*block, properties),
            Self::Tag { tag, properties } => {
                world.in_tag(state, tag) == Some(true) && has(state.block(), properties)
            }
        }
    }
}

/// A dense multiblock pattern, read by [`BlockPattern::parse_dense`].
#[derive(Clone, Debug, PartialEq, Eq)]
// exhaustive: its fields are private; only `BlockPattern::parse_dense` builds one
// no wire: a pure helper's value, read from a data file on the side that uses it
pub struct BlockPattern {
    /// Every cell's character: layers top first, then rows north first, then columns west first.
    cells: Vec<char>,
    /// Columns (x), layers (y) and rows (z), each at least 1.
    size: [usize; 3],
    /// The centre cell's column, layer and row.
    center: [usize; 3],
    /// Each key's entry, `_`, the space and `0` included.
    entries: BTreeMap<char, PatternEntry>,
}

impl BlockPattern {
    /// Read a `modonomicon:dense` file. `block` resolves a block id, always written with its
    /// namespace (`minecraft:stone`), to its key: `block_key` on either side's host. Each
    /// refusal is named; nothing in the file can make this panic.
    pub fn parse_dense(
        json: &[u8],
        block: &dyn Fn(&str) -> Option<BlockKey>,
    ) -> Result<Self, BlockPatternError> {
        let root: Value = serde_json::from_slice(json)
            .map_err(|error| BlockPatternError::Json(error.to_string()))?;
        let root = root
            .as_object()
            .ok_or_else(|| shape("the file is not a JSON object"))?;
        let kind = text(root, "type")?;
        if kind != "modonomicon:dense" {
            return Err(BlockPatternError::UnknownType(kind.to_owned()));
        }
        let entries = parse_mapping(root.get("mapping"), block)?;
        let (cells, size) = parse_layers(root.get("pattern"))?;
        let mut center = None;
        for (index, &key) in cells.iter().enumerate() {
            if !entries.contains_key(&key) {
                return Err(BlockPatternError::UnknownKey(key));
            }
            if key == CENTER && center.replace(index).is_some() {
                return Err(BlockPatternError::ManyCenters);
            }
        }
        let index = center.ok_or(BlockPatternError::NoCenter)?;
        // A centre was found, so the pattern has a cell and no side is 0.
        let [width, _, depth] = size;
        Ok(Self {
            center: [
                index % width,
                index / (width * depth),
                index / width % depth,
            ],
            cells,
            size,
            entries,
        })
    }

    /// The pattern's size in cells: `[x, y, z]`, columns, layers and rows.
    pub fn size(&self) -> [u32; 3] {
        self.size.map(|side| side as u32)
    }

    /// The entry of `key`: a mapped key, or `_`, the space and `0` with their defaults. None for a
    /// character the pattern does not know.
    pub fn entry(&self, key: char) -> Option<&PatternEntry> {
        self.entries.get(&key)
    }

    /// Every cell the world does not fill as required with the centre at `center`, turned by
    /// `rotation`, in the pattern's order (top layer first, then rows north first, then columns
    /// west first, before turning). Empty when the build is complete. `_` and display-only cells
    /// are never read; a cell the world cannot read is a mismatch with `found: None`.
    pub fn check(
        &self,
        center: [i32; 3],
        rotation: PatternRotation,
        world: &mut dyn PatternWorld,
    ) -> Vec<PatternMismatch> {
        let mut mismatches = Vec::new();
        for (index, &key) in self.cells.iter().enumerate() {
            let Some(entry) = self.entries.get(&key) else {
                continue;
            };
            if matches!(entry.check, PatternCheck::Any | PatternCheck::DisplayOnly) {
                continue;
            }
            let pos = self.place(index, center, rotation);
            let found = world.state(pos);
            if !found.is_some_and(|state| entry.check.accepts(state, &*world)) {
                mismatches.push(PatternMismatch { pos, key, found });
            }
        }
        mismatches
    }

    /// The rotation in which the build around `center` is complete: [`PatternRotation::None`],
    /// then `Clockwise90`, `Clockwise180` and `CounterClockwise90` are tried in that order, the
    /// first without a mismatch returned. Else the rotation with the fewest mismatches (the
    /// first of them on a tie), with those mismatches.
    pub fn find_rotation(
        &self,
        center: [i32; 3],
        world: &mut dyn PatternWorld,
    ) -> Result<PatternRotation, (PatternRotation, Vec<PatternMismatch>)> {
        let mut closest: Option<(PatternRotation, Vec<PatternMismatch>)> = None;
        for rotation in PatternRotation::ALL {
            let mismatches = self.check(center, rotation, world);
            if mismatches.is_empty() {
                return Ok(rotation);
            }
            if closest
                .as_ref()
                .is_none_or(|(_, fewest)| mismatches.len() < fewest.len())
            {
                closest = Some((rotation, mismatches));
            }
        }
        Err(closest.unwrap_or((PatternRotation::None, Vec::new())))
    }

    /// The cells a preview draws, with the centre at `center` and turned by `rotation`: each
    /// cell's world position, character and drawn block ([`PatternEntry::display`]), in the order
    /// of [`check`](Self::check). A cell is listed when it is checked against a block or a tag,
    /// is display-only, or has a `display`: `_`, spaces and an unmapped centre are not.
    pub fn positions(
        &self,
        center: [i32; 3],
        rotation: PatternRotation,
    ) -> impl Iterator<Item = ([i32; 3], char, Option<BlockKey>)> + '_ {
        self.cells
            .iter()
            .enumerate()
            .filter_map(move |(index, &key)| {
                let entry = self.entries.get(&key)?;
                let drawn = entry.display.is_some()
                    || matches!(
                        entry.check,
                        PatternCheck::Block { .. }
                            | PatternCheck::Tag { .. }
                            | PatternCheck::DisplayOnly
                    );
                drawn.then(|| (self.place(index, center, rotation), key, entry.display))
            })
    }

    /// Where cell `index` stands with the centre at `center`, turned by `rotation`.
    fn place(&self, index: usize, center: [i32; 3], rotation: PatternRotation) -> [i32; 3] {
        let [width, _, depth] = self.size;
        let column = index % width;
        let layer = index / (width * depth);
        let row = index / width % depth;
        // Each side is at most 32 cells, so every offset fits.
        let offset = |from: usize, to: usize| to as i32 - from as i32;
        let (x, z) = rotation.turn(offset(self.center[0], column), offset(self.center[2], row));
        // Layer 0 is the top one: a higher layer index stands lower.
        let y = offset(layer, self.center[1]);
        [
            center[0].wrapping_add(x),
            center[1].wrapping_add(y),
            center[2].wrapping_add(z),
        ]
    }
}

/// A refusal for a field of the wrong shape.
fn shape(message: impl Into<String>) -> BlockPatternError {
    BlockPatternError::Json(message.into())
}

/// The string field `field` of `object`.
fn text<'a>(object: &'a Map<String, Value>, field: &str) -> Result<&'a str, BlockPatternError> {
    object
        .get(field)
        .and_then(Value::as_str)
        .ok_or_else(|| shape(format!("{field}: missing or not a string")))
}

/// The entries of `mapping`, with the defaults of `_`, the space and `0` for those it leaves out.
fn parse_mapping(
    mapping: Option<&Value>,
    block: &dyn Fn(&str) -> Option<BlockKey>,
) -> Result<BTreeMap<char, PatternEntry>, BlockPatternError> {
    let empty = Map::new();
    let mapping = match mapping {
        None => &empty,
        Some(Value::Object(mapping)) => mapping,
        Some(_) => return Err(shape("mapping: not an object")),
    };
    if mapping.len() > MAX_KEYS {
        return Err(BlockPatternError::TooLarge);
    }
    let mut entries = BTreeMap::new();
    for (name, value) in mapping {
        let mut chars = name.chars();
        let (Some(key), None) = (chars.next(), chars.next()) else {
            return Err(shape(format!("mapping: key {name:?} is not one character")));
        };
        entries.insert(key, parse_entry(value, block)?);
    }
    for (key, check) in [
        ('_', PatternCheck::Any),
        (' ', PatternCheck::Air),
        (CENTER, PatternCheck::Any),
    ] {
        entries
            .entry(key)
            .or_insert_with(|| PatternEntry::plain(check));
    }
    Ok(entries)
}

/// One `mapping` entry.
fn parse_entry(
    value: &Value,
    block: &dyn Fn(&str) -> Option<BlockKey>,
) -> Result<PatternEntry, BlockPatternError> {
    let entry = value
        .as_object()
        .ok_or_else(|| shape("mapping: an entry is not an object"))?;
    let check = match text(entry, "type")? {
        "modonomicon:block" | "modonomicon:blockstate" => {
            let (key, properties) = block_state(text(entry, "block")?, block)?;
            PatternCheck::Block {
                block: key,
                properties,
            }
        }
        "modonomicon:tag" => {
            let written = text(entry, "tag")?;
            let (tag, properties) = parse_state(written.strip_prefix('#').unwrap_or(written))
                .ok_or_else(|| BlockPatternError::BadState(written.to_owned()))?;
            PatternCheck::Tag { tag, properties }
        }
        "modonomicon:display" => PatternCheck::DisplayOnly,
        "modonomicon:any" => PatternCheck::Any,
        other => return Err(BlockPatternError::UnknownType(other.to_owned())),
    };
    let (display, display_properties) = match (entry.get("display"), &check) {
        (Some(Value::String(state)), _) => {
            let (key, properties) = block_state(state, block)?;
            (Some(key), properties)
        }
        (Some(_), _) => return Err(shape("display: not a string")),
        (
            None,
            PatternCheck::Block {
                block: key,
                properties,
            },
        ) => (Some(*key), properties.clone()),
        (None, PatternCheck::DisplayOnly) => return Err(shape("display: missing")),
        (None, _) => (None, Vec::new()),
    };
    Ok(PatternEntry {
        check,
        display,
        display_properties,
    })
}

/// A block id with optional properties, resolved.
fn block_state(
    text: &str,
    block: &dyn Fn(&str) -> Option<BlockKey>,
) -> Result<(BlockKey, Vec<StateConstraint>), BlockPatternError> {
    let (id, properties) =
        parse_state(text).ok_or_else(|| BlockPatternError::BadState(text.to_owned()))?;
    match block(&id) {
        Some(key) => Ok((key, properties)),
        None => Err(BlockPatternError::UnknownBlock(id)),
    }
}

/// `namespace:path[name=value,...]`: the id, `minecraft`'s when written without a namespace, and
/// the properties in written order. None for anything else, a property named twice included.
fn parse_state(text: &str) -> Option<(String, Vec<StateConstraint>)> {
    let (id, properties) = match text.split_once('[') {
        None => (text, ""),
        Some((id, rest)) => (id, rest.strip_suffix(']')?),
    };
    let id = crate::Identifier::parse(id)
        .ok()
        .filter(|id| !id.path().is_empty())?;
    let plain = |word: &str| {
        !word.is_empty() && word.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
    };
    let mut constraints: Vec<StateConstraint> = Vec::new();
    if !properties.is_empty() {
        for pair in properties.split(',') {
            let (name, value) = pair.split_once('=')?;
            let (name, value) = (name.trim(), value.trim());
            if !plain(name) || !plain(value) || constraints.iter().any(|c| c.name == name) {
                return None;
            }
            constraints.push(StateConstraint::new(name, value));
        }
    }
    Some((id.to_string(), constraints))
}

/// The layers of `pattern`: every cell's character, top layer first, and the size in columns,
/// layers and rows.
fn parse_layers(pattern: Option<&Value>) -> Result<(Vec<char>, [usize; 3]), BlockPatternError> {
    let layers = pattern
        .and_then(Value::as_array)
        .ok_or_else(|| shape("pattern: missing or not an array"))?;
    if layers.len() > MAX_SIDE {
        return Err(BlockPatternError::TooLarge);
    }
    let mut cells = Vec::new();
    let (mut width, mut depth) = (None, None);
    for (layer, rows) in layers.iter().enumerate() {
        let rows = rows
            .as_array()
            .ok_or_else(|| shape(format!("pattern[{layer}]: not an array")))?;
        if rows.len() > MAX_SIDE {
            return Err(BlockPatternError::TooLarge);
        }
        let expected = *depth.get_or_insert(rows.len());
        if rows.len() != expected {
            return Err(BlockPatternError::Ragged {
                layer,
                row: rows.len().min(expected),
            });
        }
        for (row, line) in rows.iter().enumerate() {
            let line = line
                .as_str()
                .ok_or_else(|| shape(format!("pattern[{layer}][{row}]: not a string")))?;
            let length = line.chars().count();
            if length > MAX_SIDE {
                return Err(BlockPatternError::TooLarge);
            }
            if length != *width.get_or_insert(length) {
                return Err(BlockPatternError::Ragged { layer, row });
            }
            cells.extend(line.chars());
        }
    }
    Ok((
        cells,
        [width.unwrap_or(0), layers.len(), depth.unwrap_or(0)],
    ))
}
