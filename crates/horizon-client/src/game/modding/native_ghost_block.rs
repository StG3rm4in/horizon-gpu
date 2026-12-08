//! A block's model drawn see-through under a block entity's pose
//! (`BlockEntityDrawContext::ghost_block`), for a pentacle's or a multiblock's ghost: the baked
//! faces `native_draw_block` draws, in the fluids' sorted translucent material (`FLUID_OVERLAY`).
//!
//! The faces come from the state's baked models, which carry each quad's block sprite-array
//! layer (`BakedFace::layer`, the index `sprite_layers` gives a sprite) and its UVs within that
//! sprite: what the material reads, the layer in `glint_uv[0]`. `block_model_vertices` drops
//! both for the 2D atlas, so it is not used here.
use super::{Game, native_block_entity_draw::BlockEntityDraw};
use glam::Vec3;
use horizon_assets::model::Direction;
use horizon_client::{
    gfx::FLUID_OVERLAY, hud_layout::multiply, mesher::Vertex, models::catalog::BakedFace,
};

impl Game<'_> {
    /// Draws block `block`'s model in the state with `properties` under `draw`'s pose,
    /// see-through in `argb`. See `BlockEntityDrawContext::ghost_block`.
    pub(super) fn native_draw_ghost_block(
        &self,
        draw: &mut BlockEntityDraw,
        block: &str,
        properties: &[(&str, &str)],
        argb: u32,
    ) -> bool {
        let Some(state) = self.native_block_state_with(block, properties) else {
            return false;
        };
        if argb >> 24 == 0 {
            return true;
        }
        // The same model choice as `native_draw_block`; a state with no model draws nothing.
        let Ok(models) = self.pack.render.model_catalog.collect_seeded(state, 42) else {
            return true;
        };
        // BlockTintSource.color(state) with no level, as `block_model_vertices` tints.
        let grass = self.pack.item_renderer.grass_color(0.5, 1.0) as u32;
        let tables = &self.pack.context.tables;
        ghost_faces(
            draw,
            models.iter().flat_map(|(_, model)| &model.faces),
            |index| tables.default_tint(state, index, grass),
            argb,
        );
        true
    }
}

/// Terrain's directional shade of a face (`Level.getShade` in a lit dimension), as
/// `emit_model_faces` bakes it for an unlit block.
fn shade(facing: Direction) -> u32 {
    match facing {
        Direction::Up => 255,
        Direction::Down => 127,
        Direction::North | Direction::South => 204,
        Direction::West | Direction::East => 153,
    }
}

/// Appends `faces` under `draw`'s pose in `FLUID_OVERLAY`: each with its sprite layer in
/// `glint_uv[0]` and its UVs within the sprite, `argb` times its tint (`tint` of its tint index,
/// RGB) and its shade as an ABGR colour, `draw`'s light with block light raised to its
/// emission, and no normal (the translucent shader lights nothing by normals). Nothing for an
/// alpha of 0.
fn ghost_faces<'f>(
    draw: &mut BlockEntityDraw,
    faces: impl IntoIterator<Item = &'f BakedFace>,
    tint: impl Fn(i32) -> Option<u32>,
    argb: u32,
) {
    if argb >> 24 == 0 {
        return;
    }
    let pose = draw.pose();
    let light = draw.light();
    let vertices = draw.vertices_mut();
    for face in faces {
        let quad = &face.quad;
        let mut color = argb;
        if let Some(rgb) = tint(quad.tint_index) {
            color = multiply(color, 0xFF00_0000 | (rgb & 0xFF_FFFF));
        }
        if quad.shade {
            let facing = quad.shade_direction_override.unwrap_or(quad.facing);
            color = multiply(color, 0xFF00_0000 | (shade(facing) * 0x01_0101));
        }
        // The vertex colour is ABGR.
        let color = (color & 0xFF00_FF00) | ((color >> 16) & 0xFF) | ((color & 0xFF) << 16);
        let emission = u32::from(quad.light_emission) * 16;
        let light = (light & 0xFF) | (((light >> 8) & 0xFF).max(emission) << 8);
        for (position, uv) in quad.positions.iter().zip(quad.uv) {
            vertices.push(Vertex {
                pos: pose
                    .transform_point3(Vec3::from_array(*position))
                    .to_array(),
                uv,
                layer: FLUID_OVERLAY,
                color,
                light,
                normal: [0; 4],
                glint_uv: [face.layer as f32, 0.0],
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use horizon_assets::{bake::bake_flat_face, model::Material};
    use horizon_client::block_entity_render::diffuse_lights;

    /// A frame under `pose`, lit by sky 12 and block 3.
    fn frame(pose: Mat4) -> BlockEntityDraw {
        BlockEntityDraw::posed(
            0.0,
            0,
            0x30C0,
            [0; 3],
            pose,
            diffuse_lights(false),
            Vec::new(),
        )
    }

    /// A full cube face toward `direction` of a sprite on layer 7, tinted when `tint_index` >= 0.
    fn face(direction: Direction, tint_index: i32) -> BakedFace {
        let quad = bake_flat_face(
            [0.0; 3],
            [16.0; 3],
            [0.0, 0.0, 16.0, 16.0],
            direction,
            Material {
                sprite: "test:block/stone".into(),
                force_translucent: false,
            },
            tint_index,
        )
        .unwrap();
        BakedFace::new(quad, 7, true, false, None)
    }

    /// Stone's model as `cube_all` bakes it: six untinted full faces, down to east.
    fn stone() -> Vec<BakedFace> {
        Direction::ALL.map(|direction| face(direction, -1)).into()
    }

    /// Tint index 0 halves red; no other index is tinted.
    fn tint(index: i32) -> Option<u32> {
        (index == 0).then_some(0x7F_FFFF)
    }

    fn drawn(faces: &[BakedFace], argb: u32, pose: Mat4) -> Vec<Vertex> {
        let mut draw = frame(pose);
        ghost_faces(&mut draw, faces, tint, argb);
        draw.into_vertices()
    }

    #[test]
    fn stone_draws_six_see_through_quads_in_the_fluid_material() {
        let faces = stone();
        let vertices = drawn(&faces, 0x80FF_FFFF, Mat4::IDENTITY);
        assert_eq!(vertices.len(), 6 * 4);
        for v in &vertices {
            assert_eq!(v.layer, FLUID_OVERLAY);
            assert_eq!(v.glint_uv, [7.0, 0.0], "the sprite's layer");
            assert_eq!(v.light, 0x30C0, "the frame's light");
            assert_eq!(v.normal, [0; 4]);
        }
        // Alpha 0x80 on every face, shaded down, up, north, south, west, east.
        let colors: Vec<u32> = vertices.iter().step_by(4).map(|v| v.color).collect();
        let shades: [u32; 6] = [0x7F, 0xFF, 0xCC, 0xCC, 0x99, 0x99];
        let expected = shades.map(|s| 0x8000_0000 | (s * 0x01_0101));
        assert_eq!(colors, expected);
        // Positions and UVs within the sprite are the baked ones.
        for (quad, face) in vertices.chunks(4).zip(&faces) {
            let positions: Vec<[f32; 3]> = quad.iter().map(|v| v.pos).collect();
            let uvs: Vec<[f32; 2]> = quad.iter().map(|v| v.uv).collect();
            assert_eq!(positions, face.quad.positions);
            assert_eq!(uvs, face.quad.uv);
        }
    }

    #[test]
    fn the_colour_is_abgr_times_the_tint_and_the_light_rises_to_the_emission() {
        let mut glowing = face(Direction::Up, -1);
        glowing.quad.light_emission = 12;
        let faces = [face(Direction::Up, 0), glowing];
        let vertices = drawn(&faces, 0xC0FF_8040, Mat4::IDENTITY);
        assert_eq!(vertices.len(), 2 * 4);
        let (tinted, plain) = vertices.split_at(4);
        for v in tinted {
            // 0xC0FF8040 with its red halved, as ABGR.
            assert_eq!(v.color, 0xC040_807F);
            assert_eq!(v.light, 0x30C0);
        }
        for v in plain {
            // Untinted; block light 3 raised to 12, sky light 12 kept.
            assert_eq!(v.color, 0xC040_80FF);
            assert_eq!(v.light, 0xC0C0);
        }
    }

    #[test]
    fn an_unshaded_face_keeps_its_colour() {
        let mut flat = face(Direction::Down, -1);
        flat.quad.shade = false;
        let vertices = drawn(&[flat], 0x80FF_FFFF, Mat4::IDENTITY);
        assert_eq!(vertices.len(), 4);
        assert!(vertices.iter().all(|v| v.color == 0x80FF_FFFF));
    }

    #[test]
    fn the_pose_moves_every_vertex() {
        let faces = stone();
        let here = drawn(&faces, 0x80FF_FFFF, Mat4::IDENTITY);
        let east = drawn(&faces, 0x80FF_FFFF, Mat4::from_translation(Vec3::X));
        assert_eq!(here.len(), east.len());
        for (still, moved) in here.iter().zip(&east) {
            let expected = [still.pos[0] + 1.0, still.pos[1], still.pos[2]];
            assert_eq!(moved.pos, expected, "a block east");
        }
    }

    #[test]
    fn an_alpha_of_zero_draws_nothing() {
        assert!(drawn(&stone(), 0x00FF_FFFF, Mat4::IDENTITY).is_empty());
    }

    /// Vanilla stone's ghost: its six faces on its block sprite's layer, see-through, only the
    /// top unshaded.
    #[test]
    #[ignore = "daily"]
    fn stone_s_ghost_draws_its_own_sprite_layer() {
        // Block models belong to the client resource graph; server packs have none.
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let mut draw = frame(Mat4::IDENTITY);
            assert!(game.native_draw_ghost_block(&mut draw, "minecraft:stone", &[], 0x80FF_FFFF));
            let vertices = draw.into_vertices();
            assert_eq!(vertices.len(), 6 * 4);
            // Sprite names may carry the namespace or not, as in the LOD mesher's lookup.
            let layers = &game.pack.render.sprite_layers;
            let stone = *layers
                .get("block/stone")
                .or_else(|| layers.get("minecraft:block/stone"))
                .expect("vanilla stone has a block sprite layer");
            for v in &vertices {
                assert_eq!(v.layer, FLUID_OVERLAY);
                assert_eq!(v.glint_uv, [stone as f32, 0.0], "stone's sprite layer");
                assert_eq!(v.color >> 24, 0x80);
                assert_eq!(v.light, 0x30C0);
            }
            let top = vertices.iter().filter(|v| v.color == 0x80FF_FFFF).count();
            assert_eq!(top, 4, "only the top is unshaded");
        });
    }

    /// An unknown block, an unknown property or a value it does not take draws nothing and is
    /// false, whatever the alpha; an alpha of 0 on a known state is true and draws nothing.
    #[test]
    #[ignore = "daily"]
    fn unknown_blocks_and_properties_draw_no_ghost() {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let mut draw = frame(Mat4::IDENTITY);
            let none: &[(&str, &str)] = &[];
            let axis_x: &[(&str, &str)] = &[("axis", "x")];
            let axis_w: &[(&str, &str)] = &[("axis", "w")];
            for (block, properties, argb) in [
                ("test:no_such_block", none, 0x80FF_FFFF),
                ("test:no_such_block", none, 0),
                ("minecraft:stone", axis_x, 0x80FF_FFFF),
                ("minecraft:oak_log", axis_w, 0x80FF_FFFF),
            ] {
                let ok = game.native_draw_ghost_block(&mut draw, block, properties, argb);
                assert!(!ok, "{block} {properties:?}");
            }
            assert!(game.native_draw_ghost_block(&mut draw, "minecraft:oak_log", axis_x, 0));
            assert!(draw.into_vertices().is_empty());
        });
    }
}
