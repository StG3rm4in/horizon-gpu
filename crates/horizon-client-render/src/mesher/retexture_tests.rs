//! Retextured block entities through the real mesher (`crate::retexture`): without swaps the mesh
//! is byte for byte the plain one; a swap redraws exactly the faces reached through its name, with
//! their own positions, UVs, light, ambient occlusion and colour; an unknown name, or swaps for a
//! block without a block entity, change nothing. Needs prepared resources, like the other mesher
//! geometry tests; skipped without them.
use super::mod_tint_tests::resources;
use super::*;
use crate::{
    chunk::block_entity::ModRevision,
    retexture::{Retextures, Swap},
    world::DirtySections,
};
use horizon_assets::resource_source::ResourceRoot;

struct Fixture {
    assets: Assets,
    biomes: Biomes,
    render: RenderAssets,
    visibility: FaceVisibility,
    tables: MeshTables,
}

fn fixture() -> Option<Fixture> {
    let root = resources()?;
    let assets = Assets::load(&root).unwrap();
    let facts = BlockFacts::load(&root, assets.registry).unwrap();
    let biomes = Biomes::load(&ResourceRoot::directory(root.clone())).unwrap();
    let render = assets
        .reload(&ResourceRoot::directory(root.clone()))
        .unwrap();
    let visibility = crate::models::load_visibility(&root, assets.registry).unwrap();
    let tables = MeshTables::new(&assets, &render, &facts, visibility.clone(), None).unwrap();
    Some(Fixture {
        assets,
        biomes,
        render,
        visibility,
        tables,
    })
}

impl Fixture {
    fn mesher(&self) -> Mesher<'_> {
        Mesher {
            nether_shading: false,
            shader_pack_lighting: false,
            separate_ao: false,
            shader_pack: false,
            looks: false,
            assets: &self.assets,
            render: &self.render,
            tables: &self.tables,
            biomes: &self.biomes,
            visibility: self.visibility.clone(),
            zoom: BiomeZoom::new(0),
            blend_radius: 0,
            smooth_lighting: true,
            cutout_leaves: true,
            opaque_ice: false,
            translucent_layers: &[],
            leaf_culling: LeafCullingMode::Off,
            hidden_states: &[],
            disguise_states: &[],
            disguise_reveal: None,
            part_tables: Default::default(),
        }
    }
    fn mesh(&self, chunk: &Chunk, retexture: Option<&SectionRetexture>) -> SectionMesh {
        self.mesher().mesh_retextured(
            &region(chunk),
            0,
            SectionMesh::default(),
            &mut MeshScratch::default(),
            retexture,
        )
    }
    fn state(&self, name: &str) -> u32 {
        self.assets.registry.default_state(name).unwrap().0
    }
    fn layer(&self, sprite: &str) -> u16 {
        self.render.sprite_layers[sprite] as u16
    }
}

const BASE: i32 = MIN_Y + 4;

/// Section 0's swaps: `swaps` for the block at `pos`.
fn section(pos: (i32, i32, i32), swaps: Vec<Swap>) -> Arc<SectionRetexture> {
    let mut retextures = Retextures::default();
    let revision = ModRevision {
        born: 1,
        changes: 0,
    };
    let mut dirty = DirtySections::default();
    retextures.set(pos, (0, 0, 0), revision, swaps, &mut dirty);
    retextures.section((0, 0, 0)).unwrap_or_default()
}

/// `chunk` alone, at the centre.
fn region(chunk: &Chunk) -> [[Option<&Chunk>; 3]; 3] {
    let mut region = [[None; 3]; 3];
    region[1][1] = Some(chunk);
    region
}

fn bytes(vertices: &[TerrainVertex]) -> &[u8] {
    bytemuck::cast_slice(vertices)
}

/// A furnace (a block entity) beside a stone block (none).
fn furnace(f: &Fixture) -> Chunk {
    let mut chunk = Chunk::empty(0, 0);
    chunk.set(8, BASE, 8, f.state("minecraft:furnace"));
    chunk.set(9, BASE, 8, f.state("minecraft:stone"));
    chunk
}

#[test]
fn without_swaps_the_mesh_is_byte_identical() {
    let Some(f) = fixture() else {
        return;
    };
    let chunk = furnace(&f);
    let plain = f.mesher().mesh_reusing(
        &region(&chunk),
        0,
        SectionMesh::default(),
        &mut MeshScratch::default(),
    );
    let top = f.render.model_catalog.texture_name("top").unwrap();
    let gold = f.layer("minecraft:block/gold_block");
    let unknown = Swap {
        name: u16::MAX,
        layer: gold,
    };
    let on_stone = Swap {
        name: top,
        layer: gold,
    };
    for retexture in [
        None,
        Some(Arc::default()),
        Some(section((8, BASE, 8), vec![unknown])),
        Some(section((9, BASE, 8), vec![on_stone])),
    ] {
        let mesh = f.mesh(&chunk, retexture.as_deref());
        assert_eq!(bytes(&mesh.solid), bytes(&plain.solid));
        assert_eq!(bytes(&mesh.translucent), bytes(&plain.translucent));
        assert_eq!(mesh.sprite_layers, plain.sprite_layers);
    }
}

#[test]
fn a_swap_redraws_exactly_the_faces_reached_through_its_name() {
    let Some(f) = fixture() else {
        return;
    };
    let chunk = furnace(&f);
    let top = f.render.model_catalog.texture_name("top").unwrap();
    let (furnace_top, gold) = (
        f.layer("minecraft:block/furnace_top"),
        f.layer("minecraft:block/gold_block"),
    );
    let plain = f.mesh(&chunk, None);
    let swap = Swap {
        name: top,
        layer: gold,
    };
    let swapped = f.mesh(&chunk, Some(&section((8, BASE, 8), vec![swap])));
    assert_eq!(swapped.solid.len(), plain.solid.len());
    assert_eq!(swapped.translucent.len(), plain.translucent.len());
    let mut changed = 0;
    for (before, after) in plain.solid.iter().zip(&swapped.solid) {
        let own = before.layer & !OPAQUE_LAYER;
        let expected = if own == furnace_top {
            changed += 1;
            gold
        } else {
            own
        };
        assert_eq!(after.layer & !OPAQUE_LAYER, expected);
        // Everything but the sprite stays: position, UV, light, and the colour that carries the
        // face's shade, ambient occlusion and tint.
        let (mut before, mut after) = (*before, *after);
        before.layer = 0;
        after.layer = 0;
        assert_eq!(bytemuck::bytes_of(&before), bytemuck::bytes_of(&after));
    }
    // The top, and the bottom through `orientable`'s `bottom: #top`: two quads, eight vertices.
    assert_eq!(changed, 8);
}
