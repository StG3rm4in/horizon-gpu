//! The reveal of disguised blocks around the local player (`set_disguise_reveal`): which
//! sections a move remeshes, how often the area moves, the crumbs, the level change, and a
//! client mod revealing the real blocks end to end.
use super::{
    Dim, Game,
    disguise_reveal::{MOVE_TICKS, RevealArea, reveal_sections, within},
};
use crate::game::native_entity_refs::tests::with_client_game;
use horizon_client::chunk::Chunk;
use horizon_client::mesher::{Mesher, TerrainVertex};
use horizon_client::motion::PlayerMotion;
use horizon_client::world::World;
use horizon_core::geometry::Vec3;
use horizon_world::registry::BlockStateId;
use mod_api::*;
use std::ops::RangeInclusive;
use std::sync::Arc;

/// The player's block before and after a one-block move east.
const OLD: [i32; 3] = [19, 67, 19];
const NEW: [i32; 3] = [20, 67, 19];

/// Every key `(chunk x, section index, chunk z)` in the ranges, sorted.
fn keys(
    xs: RangeInclusive<i32>,
    indexes: RangeInclusive<i32>,
    zs: RangeInclusive<i32>,
) -> Vec<(i32, i32, i32)> {
    let mut keys = Vec::new();
    for x in xs {
        for index in indexes.clone() {
            for z in zs.clone() {
                keys.push((x, index, z));
            }
        }
    }
    keys
}

/// Air columns x and z −2..=3 loaded in `world`.
fn load_columns(world: &mut World) {
    for x in -2..=3 {
        for z in -2..=3 {
            world.chunks.insert((x, z), Arc::new(Chunk::empty(x, z)));
        }
    }
}

/// The test world: air columns −2..=3 with `blocks` set.
fn test_world(blocks: &[([i32; 3], u32)]) -> World {
    let mut world = World::new(BlockStateId(0), 0);
    load_columns(&mut world);
    for &([x, y, z], state) in blocks {
        assert!(world.set_stored(x, y, z, BlockStateId(state)));
    }
    world
}

/// A one-block move with a radius of 10 reaches 12 sections, 8 of the old area's and a strip
/// of 4; with the palette filter only those next to a section holding a disguised state, and
/// none without one or with an empty table.
#[test]
fn a_one_block_move_marks_twelve_sections_and_the_filter_fewer() {
    let areas = [(OLD, 10), (NEW, 10)];
    let disguise: &[u32] = &[0, 2, 2];
    let world = test_world(&[]);
    let unfiltered = reveal_sections(&world, &areas, None);
    assert_eq!(unfiltered, keys(0..=2, 7..=8, 0..=1));
    let old_alone = reveal_sections(&world, &areas[..1], None);
    assert_eq!(old_alone, keys(0..=1, 7..=8, 0..=1));
    assert!(reveal_sections(&world, &areas, Some(disguise)).is_empty());
    // A disguised block in section (0, 7, 0): its neighbours only.
    let world = test_world(&[([5, 60, 5], 1)]);
    let marked = reveal_sections(&world, &areas, Some(disguise));
    assert_eq!(marked, keys(0..=1, 7..=8, 0..=1));
    // One in section (1, 8, 1), in the middle: all twelve.
    let world = test_world(&[([20, 67, 20], 1)]);
    let marked = reveal_sections(&world, &areas, Some(disguise));
    assert_eq!(marked, keys(0..=2, 7..=8, 0..=1));
    let empty: &[u32] = &[];
    assert!(reveal_sections(&world, &areas, Some(empty)).is_empty());
    // A state the table shows as itself is not disguised.
    let world = test_world(&[([20, 67, 20], 2)]);
    assert!(reveal_sections(&world, &areas, Some(disguise)).is_empty());
}

/// Areas at the top and bottom of the column, past it, at the ends of `i32` and next to
/// unloaded columns list only sections that exist, and never panic.
#[test]
fn the_worlds_ends_and_unloaded_columns_list_only_loaded_sections() {
    let world = test_world(&[]);
    let top = reveal_sections(&world, &[([19, 318, 19], 10)], None);
    assert_eq!(top, keys(0..=1, 23..=23, 0..=1));
    let bottom = reveal_sections(&world, &[([19, -64, 19], 10)], None);
    assert_eq!(bottom, keys(0..=1, 0..=0, 0..=1));
    let above = reveal_sections(&world, &[([19, 400, 19], 16)], None);
    assert!(above.is_empty());
    let edge = reveal_sections(&world, &[([60, 67, 60], 16)], None);
    assert_eq!(edge, keys(2..=3, 7..=9, 2..=3));
    for at in [i32::MAX, i32::MIN] {
        assert!(reveal_sections(&world, &[([at; 3], 16)], None).is_empty());
    }
    assert!(reveal_sections(&world, &[], None).is_empty());
}

/// The area is a cube: Chebyshev distance up to the radius, without overflow at the ends.
#[test]
fn within_is_a_cube_around_the_centre() {
    let area = ([0, 64, 0], 10);
    assert!(within(area, [10, 54, -10]));
    assert!(!within(area, [11, 64, 0]));
    assert!(!within(area, [0, 75, 0]));
    assert!(!within(area, [0, 64, -11]));
    assert!(!within(([i32::MAX; 3], 16), [i32::MIN; 3]));
    assert!(within(([i32::MIN; 3], 16), [i32::MIN + 16; 3]));
}

/// Placed at once, then two moves within ten ticks move the area once, on the tenth tick, to
/// where the player is then; after standing still it follows on the next tick.
#[test]
fn the_area_moves_at_most_once_every_ten_ticks() {
    let mut area = RevealArea {
        level: Dim::Overworld,
        centre: None,
        radius: 10,
        since_move: 0,
    };
    assert!(!area.tick(None), "no player, no centre");
    assert!(area.tick(Some(OLD)), "placed at once");
    assert_eq!(area.placed(), Some((OLD, 10)));
    let further = [21, 67, 19];
    let mut moves = Vec::new();
    for tick in 1..=30 {
        let block = if tick < 5 { NEW } else { further };
        if area.tick(Some(block)) {
            moves.push(tick);
        }
    }
    assert_eq!(moves, [MOVE_TICKS]);
    assert_eq!(area.placed(), Some((further, 10)));
    assert!(area.tick(Some(OLD)), "a still area follows at once");
}

/// Stone draws as andesite.
struct AsAndesite;
#[mod_api::horizon_part]
impl BlockPart for AsAndesite {
    fn block_render_disguise(
        &self,
        host: &dyn ClientHost,
        event: &mut BlockRenderDisguiseEvent<'_>,
    ) {
        *event.shown = host.block_state_id("minecraft:andesite");
    }
}
/// Occultism's pattern: stone disguised, and the real blocks shown within 10 blocks of the
/// player while the effect lasts (here, on every client tick).
struct ThirdEye;
#[mod_api::__subscriptions]
impl Hooks for ThirdEye {
    fn register(&self, r: &mut dyn Registrar, _: &RegistrationContext) {
        let stone = r.block_key("minecraft:stone");
        r.block_part(stone, AsAndesite);
    }
    fn client_tick_pre(&self, host: &mut dyn ClientHost, _: &mut ClientTickPreEvent) {
        host.set_disguise_reveal(Some(DisguiseReveal::new(10)));
    }
}

/// A client game with `ThirdEye` loaded and its disguise table resolved.
fn with_third_eye(test: impl FnOnce(&mut Game<'_>)) {
    let mods: Mods = vec![ModEntry::new("third_eye", Box::new(ThirdEye))].into();
    mod_platform::testing::with_mods(mods.clone(), || {
        mod_platform::__private::part_tests::install_parts_fixture(&mods).unwrap();
        with_client_game(|game| {
            game.refresh_render_visibility();
            test(game);
        });
    });
}

/// The player standing at `at`.
fn stand(game: &mut Game<'_>, [x, y, z]: [f64; 3]) {
    let motion = PlayerMotion::new(game.motion, Vec3::new(x, y, z)).unwrap();
    game.player = Some(motion);
}

/// The game's world as the test world (air columns −2..=3) with stone at `stones`, nothing
/// dirty, and the player at `OLD`.
fn place(game: &mut Game<'_>, stones: &[[i32; 3]]) {
    let stone = game.pack.assets.registry.default_state("minecraft:stone");
    let stone = stone.unwrap();
    load_columns(&mut game.world);
    for &[x, y, z] in stones {
        assert!(game.world.set_stored(x, y, z, stone));
    }
    stand(game, [19.5, 67.0, 19.5]);
    game.world.dirty_sections.clear();
}

/// The dirty sections, sorted.
fn dirty(game: &Game<'_>) -> Vec<(i32, i32, i32)> {
    let mut keys: Vec<_> = game
        .world
        .dirty_sections
        .columns()
        .flat_map(|((x, z), mask)| mask.iter().map(move |index| (x, index as i32, z)))
        .collect();
    keys.sort_unstable();
    keys
}

/// The solid vertices of section `key` as the game's workers mesh it with `disguise` and
/// `reveal`.
fn mesh(
    game: &Game<'_>,
    (x, index, z): (i32, i32, i32),
    disguise: &[u32],
    reveal: Option<([i32; 3], u8)>,
) -> Vec<u8> {
    let context = game.worker_context();
    let chunk = |dx: usize, dz: usize| {
        let key = (x + dx as i32 - 1, z + dz as i32 - 1);
        game.world.chunks.get(&key).map(|c| &**c)
    };
    let region: [[Option<&Chunk>; 3]; 3] =
        std::array::from_fn(|dz| std::array::from_fn(|dx| chunk(dx, dz)));
    let s = &game.streaming;
    let mut mesher = Mesher {
        nether_shading: false,
        shader_pack_lighting: false,
        separate_ao: false,
        shader_pack: false,
        looks: s.looks,
        assets: &context.assets,
        render: &context.render,
        tables: &context.tables,
        biomes: &context.biomes,
        visibility: context.tables.visibility.clone(),
        zoom: s.biome_zoom,
        blend_radius: s.biome_blend,
        smooth_lighting: s.smooth_lighting,
        cutout_leaves: s.cutout_leaves,
        opaque_ice: false,
        translucent_layers: &[],
        leaf_culling: s.leaf_culling,
        hidden_states: &context.hidden_states,
        disguise_states: disguise,
        disguise_reveal: reveal,
        part_tables: &context.part_tables,
    };
    let mesh = mesher.mesh(&region, index);
    bytemuck::cast_slice::<TerrainVertex, u8>(&mesh.solid).to_vec()
}

/// With nothing disguised a reveal marks no section, and the mesh is the same byte for byte.
#[test]
#[ignore = "daily"]
fn without_a_disguise_a_reveal_marks_nothing_and_meshes_the_same() {
    with_client_game(|game| {
        place(game, &[[19, 66, 19]]);
        let table = game.pack.context.disguise_states.clone();
        assert!(table.is_empty());
        let before = mesh(game, (1, 8, 1), &table, None);
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        assert!(game.world.dirty_sections.is_empty());
        let reveal = game.streaming.disguise_reveal;
        assert_eq!(reveal, Some((OLD, 10)));
        assert_eq!(mesh(game, (1, 8, 1), &table, reveal), before);
    });
}

/// With a disguised stone under the player: setting the reveal marks the sections around the
/// new area, the same radius again marks nothing, two moves within ten ticks mark once (the
/// old and the new area), and `None` marks the old area.
#[test]
#[ignore = "daily"]
fn a_reveal_marks_only_the_sections_it_changes() {
    with_third_eye(|game| {
        place(game, &[[19, 66, 19]]);
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        assert_eq!(dirty(game), keys(0..=1, 7..=8, 0..=1));
        game.world.dirty_sections.clear();
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        assert!(game.world.dirty_sections.is_empty(), "the same radius");
        let mut marked = Vec::new();
        for tick in 1..=20 {
            if tick == 1 {
                stand(game, [20.5, 67.0, 19.5]);
            } else if tick == 5 {
                stand(game, [21.5, 67.0, 19.5]);
            }
            game.tick_disguise_reveal();
            if !game.world.dirty_sections.is_empty() {
                marked.push((tick, dirty(game)));
                game.world.dirty_sections.clear();
            }
        }
        assert_eq!(marked, [(10, keys(0..=2, 7..=8, 0..=1))]);
        let further = Some(([21, 67, 19], 10));
        assert_eq!(game.streaming.disguise_reveal, further);
        game.set_disguise_reveal(None);
        assert_eq!(dirty(game), keys(0..=2, 7..=8, 0..=1));
        assert_eq!(game.streaming.disguise_reveal, None);
        assert!(game.disguise_reveal.is_none());
    });
}

/// The sprite of a stone particle at `at` as the game shows it.
fn stone_sprite(game: &Game<'_>, at: [i32; 3]) -> Option<String> {
    let stone = game.pack.assets.registry.default_state("minecraft:stone");
    game.particle_sprite(stone?, at).map(|(sprite, _)| sprite)
}

/// A disguised block's particles are the real block's inside the area and the disguise's
/// outside, and follow the area when it moves.
#[test]
#[ignore = "daily"]
fn the_crumbs_follow_the_reveal() {
    with_third_eye(|game| {
        place(game, &[]);
        let registry = game.pack.assets.registry;
        let stone = registry.default_state("minecraft:stone").unwrap();
        let andesite = registry.default_state("minecraft:andesite").unwrap();
        let (inside, edge, behind) = ([29, 67, 19], [30, 67, 19], [9, 67, 19]);
        let real = Game::block_particle_sprite(&game.pack, stone);
        let shown = Game::block_particle_sprite(&game.pack, andesite);
        assert!(real.is_some());
        assert_ne!(real, shown);
        assert_eq!(stone_sprite(game, inside), shown, "no reveal yet");
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        assert_eq!(stone_sprite(game, inside), real);
        assert_eq!(stone_sprite(game, edge), shown);
        stand(game, [20.5, 67.0, 19.5]);
        for _ in 0..MOVE_TICKS {
            game.tick_disguise_reveal();
        }
        assert_eq!(stone_sprite(game, edge), real);
        assert_eq!(game.shown_state_at(stone, edge), stone);
        assert_eq!(game.shown_state_at(stone, behind), andesite);
    });
}

/// The area ends when the player is in another level at a tick, a new one can be set there,
/// and a new client level (a respawn) clears it.
#[test]
#[ignore = "daily"]
fn the_reveal_ends_when_the_player_changes_level() {
    with_third_eye(|game| {
        place(game, &[[19, 66, 19]]);
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        assert!(game.disguise_reveal.is_some());
        game.dim = if game.dim == Dim::Nether {
            Dim::Overworld
        } else {
            Dim::Nether
        };
        game.tick_disguise_reveal();
        assert!(game.disguise_reveal.is_none(), "left with its level");
        game.set_disguise_reveal(Some(DisguiseReveal::new(10)));
        let level = game.disguise_reveal.map(|area| area.level);
        assert_eq!(level, Some(game.dim));
        game.reset_client_world(0);
        assert!(game.disguise_reveal.is_none());
        assert_eq!(game.streaming.disguise_reveal, None);
    });
}

/// End to end: a client mod asks for a radius of 10 on its client tick, and the section under
/// the player meshes as the real blocks while one 33 blocks away stays disguised. A radius past
/// 16 or under 1 set through the public field is clamped by the game.
#[test]
#[ignore = "daily"]
fn a_client_mod_reveals_the_real_blocks_around_the_player() {
    with_third_eye(|game| {
        place(game, &[[19, 66, 19], [52, 66, 52]]);
        let table = game.pack.context.disguise_states.clone();
        assert!(!table.is_empty());
        {
            use mod_api::__private::{ModPhase, PhaseOwner};
            let _phase = PhaseOwner::scope(ModPhase::World);
            game.native_client_tick_pre();
        }
        let reveal = game.streaming.disguise_reveal;
        assert_eq!(reveal, Some((OLD, 10)));
        let (near, far) = ((1, 8, 1), (3, 8, 3));
        let near_mesh = mesh(game, near, &table, reveal);
        let real = mesh(game, near, &[], None);
        assert_eq!(near_mesh, real, "real near the player");
        assert_ne!(near_mesh, mesh(game, near, &table, None));
        let far_mesh = mesh(game, far, &table, reveal);
        let disguised = mesh(game, far, &table, None);
        assert_eq!(far_mesh, disguised, "disguised away from it");
        assert_ne!(far_mesh, mesh(game, far, &[], None));
        let mut wide = DisguiseReveal::new(10);
        wide.radius = 200;
        game.set_disguise_reveal(Some(wide));
        assert_eq!(game.streaming.disguise_reveal, Some((OLD, 16)));
        wide.radius = 0;
        game.set_disguise_reveal(Some(wide));
        assert_eq!(game.streaming.disguise_reveal, Some((OLD, 1)));
    });
}
