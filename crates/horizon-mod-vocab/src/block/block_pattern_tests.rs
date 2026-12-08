use super::*;
use crate::{BlockKey, BlockState, BlockStateRecord, StateConstraint};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

const AIR: BlockKey = BlockKey(0);
const STONE: BlockKey = BlockKey(1);
const FURNACE: BlockKey = BlockKey(2);
const CANDLE: BlockKey = BlockKey(3);
const GLYPH: BlockKey = BlockKey(4);
const BOWL: BlockKey = BlockKey(5);
const SKULL: BlockKey = BlockKey(6);
const FLOOR: BlockKey = BlockKey(7);

/// A 3×3 single layer, asymmetric so that each rotation is told apart: a lit furnace, air and a
/// candle along the north row, the bowl in the middle, a display-only floor in the south-west.
const SMALL: &str = r##"
{
  "type": "modonomicon:dense",
  "mapping": {
    "0": {"type": "modonomicon:block", "block": "test:bowl"},
    "A": {"type": "modonomicon:block", "block": "minecraft:furnace[lit=true]"},
    "B": {"type": "modonomicon:tag", "tag": "#minecraft:candles"},
    "*": {"type": "modonomicon:display", "display": "test:floor"}
  },
  "pattern": [
    [
      "A B",
      "_0_",
      "*__"
    ]
  ]
}
"##;
/// Where the tests build SMALL's centre.
const SMALL_AT: [i32; 3] = [10, 64, 20];

/// A 9×9 circle of glyphs, candles and skulls over a 9×9 display-only floor.
const LARGE: &str = r##"
{
  "type": "modonomicon:dense",
  "mapping": {
    "+": {"type": "modonomicon:display", "display": "test:floor"},
    "0": {"type": "modonomicon:tag", "display": "test:bowl", "tag": "#test:bowls"},
    "G": {"type": "modonomicon:tag", "display": "test:glyph", "tag": "#test:glyphs"},
    "S": {"type": "modonomicon:block", "block": "test:skull"},
    "c": {"type": "modonomicon:tag", "tag": "#minecraft:candles"}
  },
  "pattern": [
    [
      "_________",
      "___GGG___",
      "__G_S_G__",
      "_G_c_c_G_",
      "_GS_0_SG_",
      "_G_c_c_G_",
      "__G_S_G__",
      "___GGG___",
      "_________"
    ],
    [
      "+++++++++", "+++++++++", "+++++++++", "+++++++++", "+++++++++",
      "+++++++++", "+++++++++", "+++++++++", "+++++++++"
    ]
  ]
}
"##;
/// Where the tests build LARGE's centre.
const LARGE_AT: [i32; 3] = [100, 70, -50];

fn resolve(id: &str) -> Option<BlockKey> {
    Some(match id {
        "minecraft:air" => AIR,
        "minecraft:stone" => STONE,
        "minecraft:furnace" => FURNACE,
        "minecraft:candle" => CANDLE,
        "test:glyph" => GLYPH,
        "test:bowl" => BOWL,
        "test:skull" => SKULL,
        "test:floor" => FLOOR,
        _ => return None,
    })
}

fn parse(json: &str) -> Result<BlockPattern, BlockPatternError> {
    BlockPattern::parse_dense(json.as_bytes(), &resolve)
}

fn of(block: BlockKey, ordinal: u16) -> BlockState {
    BlockStateRecord::new(block, ordinal).into()
}

fn lit(value: &str) -> StateConstraint {
    StateConstraint::new("lit", value)
}

/// A world of stone, with the blocks a test sets and the cells it unloads.
#[derive(Default)]
struct World {
    blocks: BTreeMap<[i32; 3], BlockState>,
    unloaded: BTreeSet<[i32; 3]>,
    /// The tags `in_tag` was asked about, in order.
    tags: RefCell<Vec<String>>,
    /// How many times `matches` was asked.
    matched: Cell<u32>,
}

impl World {
    fn set(&mut self, pos: [i32; 3], state: BlockState) {
        self.blocks.insert(pos, state);
    }
}

impl PatternWorld for World {
    fn state(&mut self, pos: [i32; 3]) -> Option<BlockState> {
        if self.unloaded.contains(&pos) {
            return None;
        }
        Some(
            self.blocks
                .get(&pos)
                .copied()
                .unwrap_or_else(|| of(STONE, 0)),
        )
    }
    fn is_air(&self, state: BlockState) -> bool {
        state.block() == AIR
    }
    fn matches(
        &self,
        state: BlockState,
        block: BlockKey,
        properties: &[StateConstraint],
    ) -> Option<bool> {
        self.matched.set(self.matched.get() + 1);
        // The furnace is the only block with a property here: `lit`, false at ordinal 0, true at 1.
        let mut all = state.block() == block;
        for property in properties {
            let ordinal = match (block, property.name.as_str(), property.value.as_str()) {
                (FURNACE, "lit", "false") => 0,
                (FURNACE, "lit", "true") => 1,
                _ => return None,
            };
            all &= state.ordinal() == ordinal;
        }
        Some(all)
    }
    fn in_tag(&self, state: BlockState, tag: &str) -> Option<bool> {
        self.tags.borrow_mut().push(tag.to_owned());
        let members: &[BlockKey] = match tag {
            "minecraft:candles" => &[CANDLE],
            "test:glyphs" => &[GLYPH],
            "test:bowls" => &[BOWL],
            "test:furnaces" => &[FURNACE],
            _ => &[],
        };
        Some(members.contains(&state.block()))
    }
}

/// SMALL built around SMALL_AT as written.
fn small_built() -> World {
    let mut world = World::default();
    world.set([9, 64, 19], of(FURNACE, 1));
    world.set([10, 64, 19], of(AIR, 0));
    world.set([11, 64, 19], of(CANDLE, 0));
    world.set([10, 64, 20], of(BOWL, 0));
    world
}

/// SMALL built around SMALL_AT a quarter turn clockwise seen from above: its north row runs down
/// the east side, north to south.
fn small_built_clockwise() -> World {
    let mut world = World::default();
    world.set([11, 64, 19], of(FURNACE, 1));
    world.set([11, 64, 20], of(AIR, 0));
    world.set([11, 64, 21], of(CANDLE, 0));
    world.set([10, 64, 20], of(BOWL, 0));
    world
}

/// LARGE's top layer built around LARGE_AT as written, its centre four cells from its north-west
/// corner; the floor below is left stone.
fn large_built() -> World {
    let file: serde_json::Value = serde_json::from_str(LARGE).unwrap();
    let mut world = World::default();
    for (row, line) in file["pattern"][0].as_array().unwrap().iter().enumerate() {
        for (column, key) in line.as_str().unwrap().chars().enumerate() {
            let block = match key {
                'G' => GLYPH,
                'S' => SKULL,
                'c' => CANDLE,
                '0' => BOWL,
                _ => continue,
            };
            world.set([96 + column as i32, 70, -54 + row as i32], of(block, 0));
        }
    }
    world
}

#[test]
fn a_built_circle_passes_and_a_turned_one_is_found() {
    let small = parse(SMALL).unwrap();
    let mut world = small_built();
    assert_eq!(
        small.check(SMALL_AT, PatternRotation::None, &mut world),
        Vec::new()
    );
    assert_eq!(
        small.find_rotation(SMALL_AT, &mut world),
        Ok(PatternRotation::None)
    );
    assert_eq!(
        small.find_rotation(SMALL_AT, &mut small_built_clockwise()),
        Ok(PatternRotation::Clockwise90)
    );

    let large = parse(LARGE).unwrap();
    assert_eq!(
        large.check(LARGE_AT, PatternRotation::None, &mut large_built()),
        Vec::new()
    );
}

#[test]
fn the_closest_rotation_comes_back_with_its_mismatches() {
    let small = parse(SMALL).unwrap();
    // Turned clockwise, but the candle is missing: one wrong cell there, three in every other
    // rotation.
    let mut world = small_built_clockwise();
    world.set([11, 64, 21], of(STONE, 0));
    assert_eq!(
        small.find_rotation(SMALL_AT, &mut world),
        Err((
            PatternRotation::Clockwise90,
            vec![PatternMismatch {
                pos: [11, 64, 21],
                key: 'B',
                found: Some(of(STONE, 0)),
            }]
        ))
    );
}

#[test]
fn a_wrong_block_is_named_at_its_world_position() {
    let large = parse(LARGE).unwrap();
    let mut world = large_built();
    // Display-only and `_` cells are never read: what stands there, even nothing, is no mismatch.
    world.unloaded.insert([100, 69, -50]);
    world.unloaded.insert([96, 70, -54]);
    world.set([97, 69, -53], of(CANDLE, 0));
    assert_eq!(
        large.check(LARGE_AT, PatternRotation::None, &mut world),
        Vec::new()
    );
    // The westernmost glyph of the second row, one west and three north of the centre.
    world.set([99, 70, -53], of(STONE, 0));
    assert_eq!(
        large.check(LARGE_AT, PatternRotation::None, &mut world),
        vec![PatternMismatch {
            pos: [99, 70, -53],
            key: 'G',
            found: Some(of(STONE, 0)),
        }]
    );
}

#[test]
fn air_refuses_a_block_and_an_unread_cell_is_wrong() {
    let small = parse(SMALL).unwrap();
    let mut world = small_built();
    world.set([10, 64, 19], of(STONE, 0));
    world.unloaded.insert([11, 64, 19]);
    assert_eq!(
        small.check(SMALL_AT, PatternRotation::None, &mut world),
        vec![
            PatternMismatch {
                pos: [10, 64, 19],
                key: ' ',
                found: Some(of(STONE, 0)),
            },
            PatternMismatch {
                pos: [11, 64, 19],
                key: 'B',
                found: None,
            },
        ]
    );
}

#[test]
fn tags_go_through_in_tag_and_properties_through_matches() {
    let small = parse(SMALL).unwrap();
    assert_eq!(
        small.entry('A'),
        Some(&PatternEntry {
            check: PatternCheck::Block {
                block: FURNACE,
                properties: vec![lit("true")],
            },
            display: Some(FURNACE),
            display_properties: vec![lit("true")],
        })
    );
    let mut world = small_built();
    assert_eq!(
        small.check(SMALL_AT, PatternRotation::None, &mut world),
        Vec::new()
    );
    // The candle is asked by its tag, without `#`; only the furnace has properties to match.
    assert_eq!(world.tags.take(), vec!["minecraft:candles".to_owned()]);
    assert_eq!(world.matched.get(), 1);
    world.set([9, 64, 19], of(FURNACE, 0));
    assert_eq!(
        small.check(SMALL_AT, PatternRotation::None, &mut world),
        vec![PatternMismatch {
            pos: [9, 64, 19],
            key: 'A',
            found: Some(of(FURNACE, 0)),
        }]
    );
    assert_eq!(world.matched.get(), 2);

    // A tag with properties asks both.
    let lit_furnace = parse(
        r##"{"type": "modonomicon:dense",
            "mapping": {"0": {"type": "modonomicon:tag", "tag": "#test:furnaces[lit=true]"}},
            "pattern": [["0"]]}"##,
    )
    .unwrap();
    let mut world = World::default();
    world.set([0, 0, 0], of(FURNACE, 1));
    assert_eq!(
        lit_furnace.check([0, 0, 0], PatternRotation::None, &mut world),
        Vec::new()
    );
    world.set([0, 0, 0], of(FURNACE, 0));
    assert_eq!(
        lit_furnace
            .check([0, 0, 0], PatternRotation::None, &mut world)
            .len(),
        1
    );
    assert_eq!(world.tags.take(), vec!["test:furnaces".to_owned(); 2]);
    assert_eq!(world.matched.get(), 2);
}

#[test]
fn positions_list_the_drawn_cells_and_turn_with_the_pattern() {
    let small = parse(SMALL).unwrap();
    assert_eq!(small.size(), [3, 1, 3]);
    // The air cell and the blanks have nothing to draw; the candle's tag leaves it to the mod.
    assert_eq!(
        small
            .positions(SMALL_AT, PatternRotation::None)
            .collect::<Vec<_>>(),
        vec![
            ([9, 64, 19], 'A', Some(FURNACE)),
            ([11, 64, 19], 'B', None),
            ([10, 64, 20], '0', Some(BOWL)),
            ([9, 64, 21], '*', Some(FLOOR)),
        ]
    );
    assert_eq!(
        small
            .positions(SMALL_AT, PatternRotation::Clockwise90)
            .collect::<Vec<_>>(),
        vec![
            ([11, 64, 19], 'A', Some(FURNACE)),
            ([11, 64, 21], 'B', None),
            ([10, 64, 20], '0', Some(BOWL)),
            ([9, 64, 19], '*', Some(FLOOR)),
        ]
    );

    let large = parse(LARGE).unwrap();
    assert_eq!(large.size(), [9, 2, 9]);
    let cells: Vec<_> = large.positions(LARGE_AT, PatternRotation::None).collect();
    // 16 glyphs, 4 skulls, 4 candles and the bowl on top, 81 floor cells a block lower.
    assert_eq!(cells.len(), 106);
    let floor: Vec<_> = cells.iter().filter(|(pos, _, _)| pos[1] == 69).collect();
    assert_eq!(floor.len(), 81);
    assert!(
        floor
            .iter()
            .all(|(_, key, display)| *key == '+' && *display == Some(FLOOR))
    );
    assert_eq!(*floor[0], ([96, 69, -54], '+', Some(FLOOR)));
}

#[test]
fn each_broken_file_names_its_error() {
    use BlockPatternError as E;
    fn dense(mapping: &str, pattern: &str) -> Result<BlockPattern, BlockPatternError> {
        parse(&format!(
            r#"{{"type": "modonomicon:dense", "mapping": {{{mapping}}}, "pattern": {pattern}}}"#
        ))
    }
    let block = |id: &str| format!(r#""A": {{"type": "modonomicon:block", "block": "{id}"}}"#);

    assert_eq!(dense("", r#"[["___"]]"#), Err(E::NoCenter));
    assert_eq!(dense("", "[]"), Err(E::NoCenter));
    assert_eq!(dense("", r#"[["0_0"]]"#), Err(E::ManyCenters));
    assert_eq!(
        dense("", r#"[["_0_", "__"]]"#),
        Err(E::Ragged { layer: 0, row: 1 })
    );
    assert_eq!(
        dense("", r#"[["_0_", "___"], ["___"]]"#),
        Err(E::Ragged { layer: 1, row: 1 })
    );
    assert_eq!(dense("", r#"[["_0X"]]"#), Err(E::UnknownKey('X')));
    assert_eq!(
        dense(&block("test:nothing"), r#"[["0A"]]"#),
        Err(E::UnknownBlock("test:nothing".to_owned()))
    );
    assert_eq!(
        dense(&block("minecraft:furnace[lit]"), r#"[["0A"]]"#),
        Err(E::BadState("minecraft:furnace[lit]".to_owned()))
    );
    assert_eq!(
        dense(r#""A": {"type": "modonomicon:predicate"}"#, r#"[["0A"]]"#),
        Err(E::UnknownType("modonomicon:predicate".to_owned()))
    );
    assert_eq!(
        parse(r#"{"type": "modonomicon:sparse", "pattern": [["0"]]}"#),
        Err(E::UnknownType("modonomicon:sparse".to_owned()))
    );
    assert!(matches!(
        parse(r#"{"type": "modonomicon:dense", "pattern": [["0"]"#),
        Err(E::Json(_))
    ));

    // 32 on a side is the most: one more column, row or layer is too large.
    assert!(dense("", &format!(r#"[["0{}"]]"#, "_".repeat(31))).is_ok());
    assert_eq!(
        dense("", &format!(r#"[["0{}"]]"#, "_".repeat(32))),
        Err(E::TooLarge)
    );
    assert_eq!(
        dense("", &format!(r#"[["0"{}]]"#, r#", "_""#.repeat(32))),
        Err(E::TooLarge)
    );
    assert_eq!(
        dense("", &format!(r#"[["0"]{}]"#, r#", ["_"]"#.repeat(32))),
        Err(E::TooLarge)
    );
    let keys: Vec<String> = (0..65)
        .map(|i| {
            let key = char::from_u32(0x100 + i).unwrap();
            format!(r#""{key}": {{"type": "modonomicon:display", "display": "test:floor"}}"#)
        })
        .collect();
    assert_eq!(dense(&keys.join(", "), r#"[["0"]]"#), Err(E::TooLarge));
}

#[test]
fn every_truncated_file_is_refused_without_panicking() {
    for fixture in [SMALL, LARGE] {
        let bytes = fixture.trim().as_bytes();
        assert!(BlockPattern::parse_dense(bytes, &resolve).is_ok());
        for end in 0..bytes.len() {
            assert!(
                BlockPattern::parse_dense(&bytes[..end], &resolve).is_err(),
                "a file cut after {end} bytes"
            );
        }
    }
}
