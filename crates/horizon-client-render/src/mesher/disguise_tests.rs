//! `Mesher::disguise_states` through the real mesher: a disguised block meshes as its shown
//! state, its neighbours cull against the shown model, a hidden state stays hidden, and the
//! lists of block entities and lights keep the real state; `Mesher::disguise_reveal` keeps the
//! real state within its radius, by world position. The meshing tests need prepared resources,
//! like the other mesher geometry tests.
use super::*;
use crate::{
    assets::{Assets, RenderAssets},
    biome::Biomes,
    blocks::BlockFacts,
    chunk::Chunk,
    graphics::LeafCullingMode,
    models,
};

struct Fixture {
    assets: Assets,
    biomes: Biomes,
    render: RenderAssets,
    visibility: horizon_world::block_render::FaceVisibility,
    tables: MeshTables,
}

fn fixture() -> Fixture {
    let root = std::env::var_os("HORIZON_MESH_TEST_RESOURCES")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(|| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("../../.local/horizon-client/26.3")
        });
    let source = horizon_assets::resource_source::ResourceRoot::directory(root.clone());
    let assets = Assets::load(&root).unwrap();
    let facts = BlockFacts::load(&root, assets.registry).unwrap();
    let biomes = Biomes::load(&source).unwrap();
    let render = assets.reload(&source).unwrap();
    let visibility = models::load_visibility(&root, assets.registry).unwrap();
    let tables = MeshTables::new(&assets, &render, &facts, visibility.clone(), None).unwrap();
    Fixture {
        assets,
        biomes,
        render,
        visibility,
        tables,
    }
}

/// The default state of `minecraft:{name}`.
fn state(f: &Fixture, name: &str) -> u32 {
    let name = format!("minecraft:{name}");
    f.assets.registry.default_state(&name).unwrap().0
}

/// The mesher, with smooth lighting, over these tables.
fn mesher<'a>(f: &'a Fixture, hidden: &'a [bool], disguise: &'a [u32]) -> Mesher<'a> {
    Mesher {
        nether_shading: false,
        shader_pack_lighting: false,
        separate_ao: false,
        shader_pack: false,
        looks: false,
        assets: &f.assets,
        render: &f.render,
        tables: &f.tables,
        biomes: &f.biomes,
        visibility: f.visibility.clone(),
        zoom: BiomeZoom::new(0),
        blend_radius: 0,
        smooth_lighting: true,
        cutout_leaves: true,
        opaque_ice: false,
        translucent_layers: &[],
        leaf_culling: LeafCullingMode::Off,
        hidden_states: hidden,
        disguise_states: disguise,
        disguise_reveal: None,
        part_tables: Default::default(),
    }
}

/// Section `sy` of `chunk`, which is also every neighbour.
fn mesh(f: &Fixture, chunk: &Chunk, sy: i32, hidden: &[bool], disguise: &[u32]) -> SectionMesh {
    let mut m = mesher(f, hidden, disguise);
    m.mesh(&[[Some(chunk); 3]; 3], sy)
}

/// The identity table with each `(from, to)` shown as `to`.
fn disguise(f: &Fixture, pairs: &[(u32, u32)]) -> Vec<u32> {
    let mut table: Vec<u32> = (0..f.assets.registry.len() as u32).collect();
    for &(from, to) in pairs {
        table[from as usize] = to;
    }
    table
}

fn bytes(vertices: &[TerrainVertex]) -> &[u8] {
    bytemuck::cast_slice(vertices)
}

fn assert_same(a: &SectionMesh, b: &SectionMesh) {
    assert_eq!(bytes(&a.solid), bytes(&b.solid));
    assert_eq!(bytes(&a.translucent), bytes(&b.translucent));
    assert_eq!(a.block_entities, b.block_entities);
    assert_eq!(a.lights, b.lights);
    assert_eq!(a.visibility, b.visibility);
    assert_eq!(a.sides, b.sides);
    assert_eq!(a.bounds, b.bounds);
}

const Y: i32 = MIN_Y + 8;

/// `names` placed at `(x, Y, 8)` from x = 7, the rest air.
fn row(f: &Fixture, names: &[&str]) -> Chunk {
    let mut chunk = Chunk::empty(0, 0);
    for (x, name) in names.iter().enumerate() {
        chunk.set(7 + x as i32, Y, 8, state(f, name));
    }
    chunk
}

/// A table that disguises nothing meshes a mixed section exactly as no table: the mapping
/// alone changes no byte, block entity or light.
#[test]
#[ignore = "daily"]
fn an_identity_disguise_table_meshes_a_mixed_section_byte_identically() {
    let f = fixture();
    let names = [
        "stone",
        "glass",
        "grass_block",
        "oak_leaves",
        "water",
        "chest",
        "glowstone",
        "oak_stairs",
    ];
    let mut chunk = Chunk::empty(0, 0);
    for y in 0..3 {
        for z in 0..16 {
            for x in 0..16 {
                let name = names[((x + 2 * y + 3 * z) as usize) % names.len()];
                chunk.set(x, MIN_Y + 4 + y, z, state(&f, name));
            }
        }
    }
    let plain = mesh(&f, &chunk, 0, &[], &[]);
    assert!(!plain.solid.is_empty());
    assert!(!plain.translucent.is_empty());
    assert!(!plain.block_entities.is_empty());
    assert!(!plain.lights.is_empty());
    let identity = disguise(&f, &[]);
    assert_same(&plain, &mesh(&f, &chunk, 0, &[], &identity));
}

/// A uniform section takes the fast path (the padded section is never filled) without a table
/// and with one that shows its state and its neighbours' as themselves, meshing the same; a
/// table disguising its state, or a uniform neighbour's, sends it down the full path, where the
/// disguise applies.
#[test]
#[ignore = "daily"]
fn a_uniform_section_keeps_the_fast_path_unless_it_or_a_neighbour_is_disguised() {
    let f = fixture();
    let (stone, glass) = (state(&f, "stone"), state(&f, "glass"));
    let (dirt, andesite) = (state(&f, "dirt"), state(&f, "andesite"));
    let mut chunk = Chunk::empty(0, 0);
    for s in 3..=4 {
        chunk.replace_blocks(s, &[stone; 4096]);
    }
    chunk.replace_blocks(5, &[andesite; 4096]);
    let region = [[Some(&chunk); 3]; 3];
    // Whether section 4 took the fast path, and its mesh.
    let path = |table: &[u32]| {
        let mut scratch = MeshScratch::default();
        let mut m = mesher(&f, &[], table);
        let mesh = m.mesh_reusing(&region, 4, SectionMesh::default(), &mut scratch);
        (scratch.own.is_none(), mesh)
    };
    let (fast, plain) = path(&[]);
    assert!(fast, "no table");
    assert_eq!(plain.visibility, 0);
    let (fast, unrelated) = path(&disguise(&f, &[(dirt, glass)]));
    assert!(fast, "nothing around is disguised");
    assert_same(&unrelated, &plain);
    let (fast, glassy) = path(&disguise(&f, &[(stone, glass)]));
    assert!(!fast, "the section is disguised");
    assert_ne!(glassy.visibility, 0, "glass hides nothing");
    let (fast, under_glass) = path(&disguise(&f, &[(andesite, glass)]));
    assert!(!fast, "the section above is disguised");
    assert!(
        !under_glass.solid.is_empty(),
        "the top faces under the glass"
    );
}

/// A section holding a slab of `name` under a layer of dirt with holes, the rest air.
fn slab(f: &Fixture, name: &str) -> Chunk {
    let (block, dirt) = (state(f, name), state(f, "dirt"));
    let mut chunk = Chunk::empty(0, 0);
    for z in 0..16 {
        for x in 0..16 {
            for y in 2..6 {
                chunk.set(x, MIN_Y + y, z, block);
            }
            if (x + z) % 3 != 0 {
                chunk.set(x, MIN_Y + 6, z, dirt);
            }
        }
    }
    chunk
}

/// A section of stone shown as andesite meshes exactly as a section of andesite, its dirt
/// neighbours included; a lone stone block beside dirt too.
#[test]
#[ignore = "daily"]
fn stone_disguised_as_andesite_meshes_exactly_as_andesite() {
    let f = fixture();
    let (stone, andesite) = (state(&f, "stone"), state(&f, "andesite"));
    let table = disguise(&f, &[(stone, andesite)]);
    let disguised = mesh(&f, &slab(&f, "stone"), 0, &[], &table);
    let real = mesh(&f, &slab(&f, "andesite"), 0, &[], &[]);
    assert!(!real.solid.is_empty());
    assert_same(&disguised, &real);
    let plain = mesh(&f, &slab(&f, "stone"), 0, &[], &[]);
    assert_ne!(bytes(&plain.solid), bytes(&real.solid), "other sprites");
    let stone_dirt = row(&f, &["stone", "dirt"]);
    let andesite_dirt = row(&f, &["andesite", "dirt"]);
    let disguised = mesh(&f, &stone_dirt, 0, &[], &table);
    assert_same(&disguised, &mesh(&f, &andesite_dirt, 0, &[], &[]));
}

/// A state both hidden and disguised draws nothing: hidden wins.
#[test]
#[ignore = "daily"]
fn a_hidden_state_stays_hidden_when_disguised() {
    let f = fixture();
    let (stone, andesite) = (state(&f, "stone"), state(&f, "andesite"));
    let mut hidden = vec![false; f.assets.registry.len()];
    hidden[stone as usize] = true;
    let table = disguise(&f, &[(stone, andesite)]);
    let both = mesh(&f, &row(&f, &["stone", "dirt"]), 0, &hidden, &table);
    let air = mesh(&f, &row(&f, &["air", "dirt"]), 0, &[], &[]);
    assert_same(&both, &air);
}

/// A block shown as a state a mod hides draws as air, as that state does, and still lists its
/// real light.
#[test]
#[ignore = "daily"]
fn a_block_shown_as_a_hidden_state_draws_as_air() {
    let f = fixture();
    let (glowstone, andesite) = (state(&f, "glowstone"), state(&f, "andesite"));
    let mut hidden = vec![false; f.assets.registry.len()];
    hidden[andesite as usize] = true;
    let table = disguise(&f, &[(glowstone, andesite)]);
    let shown = mesh(&f, &row(&f, &["glowstone", "dirt"]), 0, &hidden, &table);
    let air = mesh(&f, &row(&f, &["air", "dirt"]), 0, &[], &[]);
    assert!(!air.solid.is_empty());
    assert_eq!(bytes(&shown.solid), bytes(&air.solid));
    assert_eq!(bytes(&shown.translucent), bytes(&air.translucent));
    assert_eq!(shown.lights, [([7, Y, 8], glowstone)]);
}

/// A block disguised as air draws nothing but lists its real state: a glowstone keeps its light
/// and a chest its block entity.
#[test]
#[ignore = "daily"]
fn a_block_disguised_as_air_lists_its_real_light_and_block_entity() {
    let f = fixture();
    let (glowstone, chest) = (state(&f, "glowstone"), state(&f, "chest"));
    let table = disguise(&f, &[(glowstone, 0), (chest, 0)]);
    let real = row(&f, &["glowstone", "dirt", "chest"]);
    let disguised = mesh(&f, &real, 0, &[], &table);
    let air = mesh(&f, &row(&f, &["air", "dirt", "air"]), 0, &[], &[]);
    assert_eq!(bytes(&disguised.solid), bytes(&air.solid));
    assert_eq!(bytes(&disguised.translucent), bytes(&air.translucent));
    assert_eq!(disguised.lights, [([7, Y, 8], glowstone)]);
    assert_eq!(disguised.block_entities, [([9, Y, 8], chest)]);
}

/// Faces between a disguised block and a real one cull by the shown model: stone shown as
/// glass lets the real cobblestone's face toward it show and loses its own face toward the
/// cobblestone, exactly as real glass does.
#[test]
#[ignore = "daily"]
fn faces_between_a_disguised_and_a_real_block_cull_by_the_shown_model() {
    let f = fixture();
    let (stone, glass) = (state(&f, "stone"), state(&f, "glass"));
    let table = disguise(&f, &[(stone, glass)]);
    let stone_cobble = row(&f, &["stone", "cobblestone"]);
    let disguised = mesh(&f, &stone_cobble, 0, &[], &table);
    let real = mesh(&f, &row(&f, &["glass", "cobblestone"]), 0, &[], &[]);
    assert_same(&disguised, &real);
    let plain_quads = mesh(&f, &stone_cobble, 0, &[], &[]).solid.len() / 4;
    assert_eq!(plain_quads, 10, "two cubes, five faces each");
    let real_quads = (real.solid.len() + real.translucent.len()) / 4;
    assert_eq!(real_quads, 11, "five glass faces, six cobblestone ones");
}

/// A disguised block lists its real state: a glowstone shown as stone still gives off its
/// light and a chest shown as stone keeps its block entity, while the geometry is stone's.
#[test]
#[ignore = "daily"]
fn a_disguised_block_lists_its_real_light_and_block_entity() {
    let f = fixture();
    let stone = state(&f, "stone");
    let glowstone = state(&f, "glowstone");
    let chest = state(&f, "chest");
    let table = disguise(&f, &[(glowstone, stone), (chest, stone)]);
    let real = row(&f, &["glowstone", "air", "chest"]);
    let disguised = mesh(&f, &real, 0, &[], &table);
    let stones = mesh(&f, &row(&f, &["stone", "air", "stone"]), 0, &[], &[]);
    assert_eq!(bytes(&disguised.solid), bytes(&stones.solid));
    assert_eq!(bytes(&disguised.translucent), bytes(&stones.translucent));
    assert_eq!(disguised.lights, [([7, Y, 8], glowstone)]);
    assert_eq!(disguised.block_entities, [([9, Y, 8], chest)]);
}

/// Every state id in a column, each shown as another, then with a table shorter than the
/// registry: meshing never panics.
#[test]
#[ignore = "daily"]
fn a_column_of_every_state_meshes_with_any_disguise_table() {
    let f = fixture();
    let len = f.assets.registry.len();
    let mut chunk = Chunk::empty(0, 0);
    let sections = chunk.layout().sections();
    assert!(len <= sections * 4096, "{len} states");
    for s in 0..sections {
        let values: [u32; 4096] = std::array::from_fn(|i| {
            let id = s * 4096 + i;
            if id < len { id as u32 } else { 0 }
        });
        chunk.replace_blocks(s, &values);
    }
    let reversed: Vec<u32> = (0..len as u32)
        .map(|s| if s == 0 { 0 } else { len as u32 - s })
        .collect();
    let short = &reversed[..len / 2];
    for table in [&reversed[..], short] {
        for sy in 0..sections as i32 {
            mesh(&f, &chunk, sy, &[], table);
        }
    }
}

/// The lowest block of section 1, where the reveal tests mesh.
const BASE: i32 = MIN_Y + 16;

/// Section `sy` of `region` with `disguise`, revealed as `Mesher::disguise_reveal` says.
fn mesh_revealed(
    f: &Fixture,
    region: &[[Option<&Chunk>; 3]; 3],
    sy: i32,
    disguise: &[u32],
    reveal: Option<([i32; 3], u8)>,
) -> SectionMesh {
    let mut m = mesher(f, &[], disguise);
    m.disguise_reveal = reveal;
    m.mesh(region, sy)
}

/// `centre` in the middle of a region, `east` east of it and `air` all around.
fn with_east<'a>(
    centre: &'a Chunk,
    east: &'a Chunk,
    air: &'a Chunk,
) -> [[Option<&'a Chunk>; 3]; 3] {
    [
        [Some(air); 3],
        [Some(air), Some(centre), Some(east)],
        [Some(air); 3],
    ]
}

/// The revealed padded cells are those within the radius of the centre by world position,
/// clipped to the padded section, from any distance and without overflow.
#[test]
fn revealed_cells_clip_the_radius_to_the_padded_section() {
    let origin = [0, 0, 0];
    let all = Some(([-B; 3], [15 + B; 3]));
    assert_eq!(revealed_cells([8, 8, 8], 10, origin), all);
    let west = revealed_cells([-6, 8, 8], 10, origin);
    assert_eq!(west, Some(([-2, -2, -2], [4, 17, 17])));
    let edge = revealed_cells([-12, 8, 8], 10, origin);
    assert_eq!(edge, Some(([-2, -2, -2], [-2, 17, 17])));
    assert_eq!(revealed_cells([-13, 8, 8], 10, origin), None);
    let above = revealed_cells([8, 100, 15], 1, [0, 96, 16]);
    assert_eq!(above, Some(([7, 3, -2], [9, 5, 0])));
    for centre in [[i32::MIN; 3], [i32::MAX; 3], [0; 3]] {
        for origin in [[i32::MIN; 3], [i32::MAX - 15; 3], [0; 3]] {
            revealed_cells(centre, u8::MAX, origin);
        }
    }
    assert_eq!(revealed_cells([i32::MIN; 3], u8::MAX, [i32::MIN; 3]), all);
    assert_eq!(revealed_cells([i32::MAX; 3], u8::MAX, [i32::MIN; 3]), None);
}

/// Every padded cell takes its disguise but the revealed ones, found by `pi`'s coordinates;
/// an id past the table keeps its own.
#[test]
fn disguise_padded_keeps_the_revealed_cells_real() {
    let table: [u32; 3] = [0, 2, 2];
    let mut blocks: Vec<u32> = vec![1; P * P * P];
    blocks[pi(17, 17, 17)] = 7;
    disguise_padded(&mut blocks, &table, None);
    assert!(blocks.iter().all(|&id| id == 2 || id == 7));
    assert_eq!(blocks[pi(17, 17, 17)], 7);
    let mut blocks: Vec<u32> = vec![1; P * P * P];
    disguise_padded(&mut blocks, &table, Some(([-2, 3, 5], [1, 3, 6])));
    let mut real = Vec::new();
    for y in -B..16 + B {
        for z in -B..16 + B {
            for x in -B..16 + B {
                if blocks[pi(x, y, z)] == 1 {
                    real.push([x, y, z]);
                }
            }
        }
    }
    let expected: Vec<[i32; 3]> = (5..=6)
        .flat_map(|z| (-2..=1).map(move |x| [x, 3, z]))
        .collect();
    assert_eq!(real, expected);
}

/// Without a disguise table a reveal changes nothing: a mixed section meshes byte for byte as
/// without one, and so it does with a table that disguises nothing.
#[test]
#[ignore = "daily"]
fn a_reveal_without_a_disguise_changes_no_byte() {
    let f = fixture();
    let chunk = row(&f, &["stone", "glass", "chest", "glowstone", "water"]);
    let region = [[Some(&chunk); 3]; 3];
    let plain = mesh(&f, &chunk, 0, &[], &[]);
    let reveal = Some(([8, Y, 8], 10));
    assert_same(&plain, &mesh_revealed(&f, &region, 0, &[], reveal));
    let identity = disguise(&f, &[]);
    assert_same(&plain, &mesh_revealed(&f, &region, 0, &identity, reveal));
}

/// On each axis, with the reveal's centre in another section: the stone 10 blocks from it keeps
/// its real look and the one 11 blocks away shows as andesite, exactly as if it were andesite.
#[test]
#[ignore = "daily"]
fn a_cell_ten_blocks_away_is_real_and_eleven_away_disguised_on_every_axis() {
    let f = fixture();
    let (stone, andesite) = (state(&f, "stone"), state(&f, "andesite"));
    let table = disguise(&f, &[(stone, andesite)]);
    let place = |cells: &[([i32; 3], u32)]| {
        let mut chunk = Chunk::empty(0, 0);
        for &([x, y, z], id) in cells {
            chunk.set(x, BASE + y, z, id);
        }
        chunk
    };
    for axis in 0..3 {
        // Cells of section 1: the centre 6 blocks before it, the stones at 4 and 5.
        let at = |offset: i32| {
            let mut cell = [8, 8, 8];
            cell[axis] = offset;
            cell
        };
        let both = place(&[(at(4), stone), (at(5), stone)]);
        let expected = place(&[(at(4), stone), (at(5), andesite)]);
        let [x, y, z] = at(-6);
        let reveal = Some(([x, BASE + y, z], 10));
        let revealed = mesh_revealed(&f, &[[Some(&both); 3]; 3], 1, &table, reveal);
        let real = mesh(&f, &expected, 1, &[], &[]);
        assert!(!real.solid.is_empty());
        assert_same(&revealed, &real);
        let disguised = mesh(&f, &both, 1, &[], &table);
        assert_ne!(bytes(&disguised.solid), bytes(&real.solid), "axis {axis}");
    }
}

/// A padded cell across a section border is revealed by its own world position: a cobblestone
/// beside a glass block disguised as stone shows its face toward the glass when the glass is
/// within the radius, and culls it when the glass is one block further, east and above alike.
#[test]
#[ignore = "daily"]
fn a_padded_cell_across_a_section_border_follows_its_world_position() {
    let f = fixture();
    let (glass, stone, cobble) = (
        state(&f, "glass"),
        state(&f, "stone"),
        state(&f, "cobblestone"),
    );
    let table = disguise(&f, &[(glass, stone)]);
    // East: the cobblestone at x = 15, the glass at world x = 16 in the next chunk.
    let air = Chunk::empty(0, 0);
    let mut centre = Chunk::empty(0, 0);
    centre.set(15, BASE + 8, 8, cobble);
    let east_with = |id: u32| {
        let mut east = Chunk::empty(1, 0);
        east.set(0, BASE + 8, 8, id);
        east
    };
    let (east_glass, east_stone) = (east_with(glass), east_with(stone));
    let region = with_east(&centre, &east_glass, &air);
    let near = mesh_revealed(&f, &region, 1, &table, Some(([26, BASE + 8, 8], 10)));
    let far = mesh_revealed(&f, &region, 1, &table, Some(([27, BASE + 8, 8], 10)));
    assert_same(&near, &mesh_revealed(&f, &region, 1, &[], None));
    let stone_region = with_east(&centre, &east_stone, &air);
    assert_same(&far, &mesh_revealed(&f, &stone_region, 1, &[], None));
    assert_ne!(
        near.solid.len(),
        far.solid.len(),
        "the face toward the glass"
    );
    // Above: the cobblestone at the top of section 1, the glass at the bottom of section 2.
    let column_with = |id: u32| {
        let mut column = Chunk::empty(0, 0);
        column.set(8, BASE + 15, 8, cobble);
        column.set(8, BASE + 16, 8, id);
        column
    };
    let (glass_column, stone_column) = (column_with(glass), column_with(stone));
    let above = |distance: i32| Some(([8, BASE + 16 + distance, 8], 10));
    let near = mesh_revealed(&f, &[[Some(&glass_column); 3]; 3], 1, &table, above(10));
    let far = mesh_revealed(&f, &[[Some(&glass_column); 3]; 3], 1, &table, above(11));
    assert_same(&near, &mesh(&f, &glass_column, 1, &[], &[]));
    assert_same(&far, &mesh(&f, &stone_column, 1, &[], &[]));
    assert_ne!(
        near.solid.len(),
        far.solid.len(),
        "the face toward the glass"
    );
}

/// A reveal at the world's bottom and top, past them, or beside missing chunks meshes without a
/// panic.
#[test]
#[ignore = "daily"]
fn a_reveal_at_the_world_edges_meshes() {
    let f = fixture();
    let (stone, andesite) = (state(&f, "stone"), state(&f, "andesite"));
    let table = disguise(&f, &[(stone, andesite)]);
    let mut chunk = Chunk::empty(0, 0);
    let sections = chunk.layout().sections() as i32;
    let top = MIN_Y + sections * 16 - 1;
    for x in 0..16 {
        chunk.set(x, MIN_Y, 8, stone);
        chunk.set(x, top, 8, stone);
    }
    let lonely = [
        [None, None, None],
        [None, Some(&chunk), None],
        [None, None, None],
    ];
    let full = [[Some(&chunk); 3]; 3];
    let centres = [
        [8, MIN_Y, 8],
        [8, top, 8],
        [8, MIN_Y - 5, 8],
        [8, top + 5, 8],
        [-20, MIN_Y, 8],
        [i32::MAX; 3],
    ];
    for centre in centres {
        for sy in [0, sections - 1] {
            mesh_revealed(&f, &lonely, sy, &table, Some((centre, 16)));
            mesh_revealed(&f, &full, sy, &table, Some((centre, 16)));
        }
    }
}
