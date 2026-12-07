//! Still-fluid boxes and Mantle fluid cuboids under a block entity's pose
//! (`BlockEntityDrawContext::fluid_box`, `fluid_cuboid`), drawn with their own sorted
//! translucent material (`FLUID_OVERLAY`).
use super::{Game, native_block_entity_draw::BlockEntityDraw};
use glam::Vec3;
use horizon_client::{
    fluid_models::{BoxAppearance, box_appearance},
    fluid_render::{
        CuboidFace, CuboidFaces, FluidVertex, NativeFluidRenderOptions, fluid_box, fluid_cuboid,
        fluid_light,
    },
    gfx::FLUID_OVERLAY,
    mesher::Vertex,
};
use mod_api::{FluidBoxError, FluidBoxOptions, FluidFaces, FluidStack};

impl Game<'_> {
    /// Draws `stack` as a still fluid filling `bounds` under `draw`'s pose, sampling the fluid's
    /// still sprite from the block sprite arrays. See `BlockEntityDrawContext::fluid_box`.
    pub(super) fn native_draw_fluid_box(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &FluidStack,
        bounds: [f32; 6],
        options: FluidBoxOptions,
    ) -> Result<(), FluidBoxError> {
        self.native_draw_fluid(draw, stack, bounds, None, options)
    }

    /// Draws `faces` of `stack` filling `bounds` under `draw`'s pose, each from the fluid's still
    /// or flowing sprite. See `BlockEntityDrawContext::fluid_cuboid`.
    pub(super) fn native_draw_fluid_cuboid(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &FluidStack,
        bounds: [f32; 6],
        faces: FluidFaces,
        options: FluidBoxOptions,
    ) -> Result<(), FluidBoxError> {
        self.native_draw_fluid(draw, stack, bounds, Some(faces), options)
    }

    fn native_draw_fluid(
        &self,
        draw: &mut BlockEntityDraw,
        stack: &FluidStack,
        bounds: [f32; 6],
        faces: Option<FluidFaces>,
        options: FluidBoxOptions,
    ) -> Result<(), FluidBoxError> {
        let layers = &self.pack.render.sprite_layers;
        draw_fluid(
            draw,
            box_appearance,
            |sprite| {
                layers
                    .get(sprite)
                    .or_else(|| layers.get(sprite.strip_prefix("minecraft:")?))
                    .copied()
            },
            stack,
            bounds,
            faces,
            options,
        )
    }
}

/// The sprites, `0xAARRGGBB` tint and luminosity of a fluid the engine draws: water and lava
/// from vanilla's own table, else the look a mod gives the fluid. A stack with components is
/// drawn only in an explicit `argb`, as they may change its colour; other fluids are refused
/// rather than guessed.
fn fluid_visual(
    stack: &FluidStack,
    argb: Option<u32>,
    look: impl FnOnce(&str) -> Option<BoxAppearance>,
) -> Option<BoxAppearance> {
    if stack.has_components() && argb.is_none() {
        return None;
    }
    let vanilla = |still: &str, flowing: &str, argb, light| {
        Some(BoxAppearance {
            still: still.into(),
            flowing: flowing.into(),
            argb,
            light,
        })
    };
    match mod_api::__private::fluid_id(stack.key()?)? {
        "minecraft:water" => vanilla(
            "minecraft:block/water_still",
            "minecraft:block/water_flow",
            0xFF3F_76E4,
            0,
        ),
        "minecraft:lava" => vanilla(
            "minecraft:block/lava_still",
            "minecraft:block/lava_flow",
            0xFFFF_FFFF,
            15,
        ),
        id => look(id),
    }
}

fn cuboid_faces(faces: FluidFaces) -> CuboidFaces {
    CuboidFaces {
        faces: faces.faces.map(|face| {
            face.map(|face| CuboidFace {
                flowing: face.flowing,
                rotation: face.rotation,
            })
        }),
        double_sided: faces.double_sided,
    }
}

/// A box when `faces` is `None`, else a cuboid of those faces.
fn draw_fluid(
    draw: &mut BlockEntityDraw,
    look: impl FnOnce(&str) -> Option<BoxAppearance>,
    sprite_layer: impl Fn(&str) -> Option<u32>,
    stack: &FluidStack,
    bounds: [f32; 6],
    faces: Option<FluidFaces>,
    options: FluidBoxOptions,
) -> Result<(), FluidBoxError> {
    let visual = fluid_visual(stack, options.argb, look).ok_or(FluidBoxError::UnsupportedFluid)?;
    if stack.amount == 0 {
        return Ok(());
    }
    let still = sprite_layer(&visual.still).ok_or(FluidBoxError::MissingSprite)?;
    let faces = faces.map(cuboid_faces);
    // The flowing sprite is looked up only for a face that draws it.
    let flowing = if faces.is_some_and(|faces| faces.faces.iter().flatten().any(|f| f.flowing)) {
        sprite_layer(&visual.flowing).ok_or(FluidBoxError::MissingSprite)?
    } else {
        still
    };
    let pose = draw.pose();
    let light = fluid_light(draw.light(), visual.light);
    let argb = options.argb.unwrap_or(visual.argb);
    // The vertex colour is ABGR.
    let color = (argb & 0xFF00_FF00) | ((argb >> 16) & 0xFF) | ((argb & 0xFF) << 16);
    let vertices = draw.vertices_mut();
    let emit = |v: FluidVertex| {
        let layer = if v.flowing { flowing } else { still };
        vertices.push(Vertex {
            pos: pose.transform_point3(Vec3::from_array(v.pos)).to_array(),
            uv: v.uv,
            layer: FLUID_OVERLAY,
            color,
            light,
            // The source TRANSLUCENT shader does not use normals for lighting.
            normal: [0; 4],
            glint_uv: [layer as f32, 0.0],
        });
    };
    let drawn = match faces {
        None => {
            let options = NativeFluidRenderOptions {
                argb: options.argb,
                render_bottom: options.render_bottom,
                uv_shrink_ratio: options.uv_shrink_ratio,
            };
            fluid_box(bounds, options, emit)
        }
        Some(faces) => fluid_cuboid(bounds, faces, options.uv_shrink_ratio, emit),
    };
    drawn.then_some(()).ok_or(FluidBoxError::InvalidBox)
}

#[cfg(test)]
mod tests {
    use super::*;
    use glam::Mat4;
    use horizon_client::block_entity_render::diffuse_lights;
    use mod_api::FluidFace;
    use std::cell::RefCell;

    fn stack(fluid: &str, amount: u32) -> FluidStack {
        mod_platform::__private::part_tests::game_thread();
        FluidStack::new(mod_api::__private::fluid_key(fluid).unwrap(), amount)
    }

    /// A frame a block east of the camera, lit by sky 12 and block 3.
    fn frame() -> BlockEntityDraw {
        BlockEntityDraw::posed(
            0.0,
            0,
            0x30C0,
            [0; 3],
            Mat4::from_translation(Vec3::X),
            diffuse_lights(false),
            Vec::new(),
        )
    }

    /// A molten metal's look, as Tinkers' fluids declare one, on the fixture's mod fluid.
    fn molten(fluid: &str) -> Option<BoxAppearance> {
        (fluid == "test:potion").then(|| BoxAppearance {
            still: "test:fluid/molten/still".into(),
            flowing: "test:fluid/molten/flowing".into(),
            argb: 0xFFAA_5500,
            light: 12,
        })
    }

    /// Still sprites on layer 7, flowing ones on layer 9.
    fn layer(sprite: &str) -> Option<u32> {
        match sprite {
            "minecraft:block/water_still"
            | "minecraft:block/lava_still"
            | "test:fluid/molten/still" => Some(7),
            "minecraft:block/water_flow"
            | "minecraft:block/lava_flow"
            | "test:fluid/molten/flowing" => Some(9),
            _ => None,
        }
    }

    fn drawn(
        stack: &FluidStack,
        bounds: [f32; 6],
        faces: Option<FluidFaces>,
        options: FluidBoxOptions,
    ) -> (Result<(), FluidBoxError>, Vec<Vertex>) {
        let mut draw = frame();
        let result = draw_fluid(&mut draw, molten, layer, stack, bounds, faces, options);
        (result, draw.into_vertices())
    }

    #[test]
    fn water_tiles_under_the_pose_in_its_own_material_with_the_stack_tint() {
        let (result, vertices) = drawn(
            &stack("minecraft:water", 1000),
            [0.0, 0.0, 0.0, 2.0, 1.0, 1.0],
            None,
            FluidBoxOptions::new(false, 0.0),
        );
        assert_eq!(result, Ok(()));
        // Two tiles on top, front, back; one on each end; the bottom left out.
        assert_eq!(vertices.len(), (2 + 2 + 2 + 1 + 1) * 4);
        assert!(vertices.iter().all(|v| v.layer == FLUID_OVERLAY
            && v.glint_uv == [7.0, 0.0]
            && v.color == 0xFFE4_763F
            && v.light == 0x30C0));
        // The pose moved the box a block east: x spans 1..=3.
        let xs = vertices.iter().map(|v| v.pos[0]);
        assert_eq!(xs.clone().fold(f32::MAX, f32::min), 1.0);
        assert_eq!(xs.fold(f32::MIN, f32::max), 3.0);
    }

    #[test]
    fn lava_raises_block_light_and_an_explicit_tint_replaces_the_stack_tint() {
        let (result, vertices) = drawn(
            &stack("minecraft:lava", 1),
            [0.0, 0.0, 0.0, 1.0, 1.0, 1.0],
            None,
            FluidBoxOptions::new(true, 0.0).with_argb(0x8011_2233),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        // Sky 12 kept, block light 3 raised to lava's 15.
        assert!(
            vertices
                .iter()
                .all(|v| v.light == 0xF0C0 && v.color == 0x8033_2211)
        );
    }

    /// The box `[0.25, 0.0, 0.5, 0.75, 0.5, 1.0]` with its bottom, a block east, as `fluid_box`
    /// drew it before mod fluids: down, up, north, south, west, east.
    const BOX: [([f32; 3], [f32; 2]); 24] = [
        ([1.25, 0.0, 1.0], [0.25, 0.0]),
        ([1.25, 0.0, 0.5], [0.25, 0.5]),
        ([1.75, 0.0, 0.5], [0.75, 0.5]),
        ([1.75, 0.0, 1.0], [0.75, 0.0]),
        ([1.25, 0.5, 0.5], [0.25, 0.5]),
        ([1.25, 0.5, 1.0], [0.25, 1.0]),
        ([1.75, 0.5, 1.0], [0.75, 1.0]),
        ([1.75, 0.5, 0.5], [0.75, 0.5]),
        ([1.75, 0.5, 0.5], [0.25, 0.5]),
        ([1.75, 0.0, 0.5], [0.25, 1.0]),
        ([1.25, 0.0, 0.5], [0.75, 1.0]),
        ([1.25, 0.5, 0.5], [0.75, 0.5]),
        ([1.25, 0.5, 1.0], [0.25, 0.5]),
        ([1.25, 0.0, 1.0], [0.25, 1.0]),
        ([1.75, 0.0, 1.0], [0.75, 1.0]),
        ([1.75, 0.5, 1.0], [0.75, 0.5]),
        ([1.25, 0.5, 0.5], [0.5, 0.5]),
        ([1.25, 0.0, 0.5], [0.5, 1.0]),
        ([1.25, 0.0, 1.0], [1.0, 1.0]),
        ([1.25, 0.5, 1.0], [1.0, 0.5]),
        ([1.75, 0.5, 1.0], [0.0, 0.5]),
        ([1.75, 0.0, 1.0], [0.0, 1.0]),
        ([1.75, 0.0, 0.5], [0.5, 1.0]),
        ([1.75, 0.5, 0.5], [0.5, 0.5]),
    ];

    #[test]
    fn water_and_lava_draw_as_before_from_their_own_table() {
        for (fluid, sprite, color, light) in [
            (
                "minecraft:water",
                "minecraft:block/water_still",
                0xFFE4_763F,
                0x30C0,
            ),
            (
                "minecraft:lava",
                "minecraft:block/lava_still",
                0xFFFF_FFFF,
                0xF0C0,
            ),
        ] {
            let requested = RefCell::new(Vec::new());
            let mut draw = frame();
            let result = draw_fluid(
                &mut draw,
                |_| panic!("vanilla fluids are drawn before any look"),
                |name: &str| {
                    requested.borrow_mut().push(name.to_owned());
                    layer(name)
                },
                &stack(fluid, 1000),
                [0.25, 0.0, 0.5, 0.75, 0.5, 1.0],
                None,
                FluidBoxOptions::new(true, 0.0),
            );
            assert_eq!(result, Ok(()));
            assert_eq!(requested.into_inner(), [sprite]);
            let vertices = draw.into_vertices();
            assert_eq!(
                vertices.iter().map(|v| (v.pos, v.uv)).collect::<Vec<_>>(),
                BOX
            );
            assert!(vertices.iter().all(|v| v.layer == FLUID_OVERLAY
                && v.glint_uv == [7.0, 0.0]
                && v.color == color
                && v.light == light
                && v.normal == [0; 4]));
        }
    }

    #[test]
    fn a_mod_fluid_draws_its_looks_sprites_tint_and_light() {
        let unit = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let options = FluidBoxOptions::new(true, 0.0);
        let (result, vertices) = drawn(&stack("test:potion", 1000), unit, None, options);
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        // Sky 12 kept, block light 3 raised to the look's 12; 0xFFAA5500 as ABGR.
        assert!(vertices.iter().all(|v| v.layer == FLUID_OVERLAY
            && v.glint_uv == [7.0, 0.0]
            && v.color == 0xFF00_55AA
            && v.light == 0xC0C0));
        // A flowing up face samples half of the flowing sprite's layer; the still north face
        // the still one.
        let faces = FluidFaces::new([
            None,
            Some(FluidFace::new(true, 0)),
            Some(FluidFace::STILL),
            None,
            None,
            None,
        ]);
        let (result, vertices) = drawn(&stack("test:potion", 1000), unit, Some(faces), options);
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 2 * 4);
        let (up, north) = vertices.split_at(4);
        assert!(
            up.iter()
                .all(|v| v.glint_uv == [9.0, 0.0] && v.uv.iter().all(|&c| c <= 0.5))
        );
        assert!(north.iter().all(|v| v.glint_uv == [7.0, 0.0]));
        assert!(
            vertices
                .iter()
                .all(|v| v.color == 0xFF00_55AA && v.light == 0xC0C0)
        );
    }

    #[test]
    fn refusals_and_empty_stacks_append_nothing() {
        let unit = [0.0, 0.0, 0.0, 1.0, 1.0, 1.0];
        let options = FluidBoxOptions::new(true, 0.0);
        let with_components = || {
            use horizon_core::nbt::{Compound, Tag};
            let mut components = Compound::new();
            components.insert(
                "minecraft:custom_data".into(),
                Tag::Compound(Compound::new()),
            );
            FluidStack {
                components: Some(Box::new(components.into())),
                ..stack("minecraft:water", 1000)
            }
        };
        let turned = |rotation| Some(FluidFaces::all(FluidFace::new(false, rotation)));
        let cases = [
            (
                with_components(),
                unit,
                None,
                options,
                Err(FluidBoxError::UnsupportedFluid),
            ),
            (
                stack("minecraft:water", 1000),
                [1.0, 0.0, 0.0, 0.0, 1.0, 1.0],
                None,
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                [0.0, 0.0, 0.0, f32::NAN, 1.0, 1.0],
                None,
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                [0.0, 0.0, 0.0, 1_000.0, 1_000.0, 1_000.0],
                None,
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                unit,
                None,
                FluidBoxOptions::new(true, 1.5),
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("minecraft:water", 1000),
                unit,
                turned(45),
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            (
                stack("test:potion", 1000),
                unit,
                turned(360),
                options,
                Err(FluidBoxError::InvalidBox),
            ),
            // An empty stack is drawn as nothing without its bounds being read.
            (
                stack("minecraft:water", 0),
                [f32::NAN; 6],
                None,
                options,
                Ok(()),
            ),
        ];
        for (stack, bounds, faces, options, expected) in cases {
            let (result, vertices) = drawn(&stack, bounds, faces, options);
            assert_eq!(result, expected, "{bounds:?} {faces:?} {options:?}");
            assert!(vertices.is_empty(), "{bounds:?} {faces:?} {options:?}");
        }
        let refused = |look: fn(&str) -> Option<BoxAppearance>,
                       sprite_layer: fn(&str) -> Option<u32>,
                       stack: FluidStack,
                       faces: Option<FluidFaces>| {
            let mut draw = frame();
            let result = draw_fluid(&mut draw, look, sprite_layer, &stack, unit, faces, options);
            assert!(draw.into_vertices().is_empty());
            result
        };
        // A mod fluid without a look.
        assert_eq!(
            refused(|_| None, layer, stack("test:potion", 1000), None),
            Err(FluidBoxError::UnsupportedFluid)
        );
        assert_eq!(
            refused(molten, |_| None, stack("minecraft:lava", 1000), None),
            Err(FluidBoxError::MissingSprite)
        );
        // Without a flowing sprite, only a flowing face is refused.
        let still_only: fn(&str) -> Option<u32> =
            |sprite| (sprite == "minecraft:block/water_still").then_some(7);
        let flowing = Some(FluidFaces::all(FluidFace::new(true, 0)));
        assert_eq!(
            refused(molten, still_only, stack("minecraft:water", 1000), flowing),
            Err(FluidBoxError::MissingSprite)
        );
        let mut draw = frame();
        let still = Some(FluidFaces::all(FluidFace::STILL));
        let water = stack("minecraft:water", 1000);
        let result = draw_fluid(&mut draw, molten, still_only, &water, unit, still, options);
        assert_eq!(result, Ok(()));
        assert_eq!(draw.into_vertices().len(), 6 * 4);
        // Components are drawn in an explicit colour, never in the stack's own.
        let (result, vertices) = drawn(
            &with_components(),
            unit,
            None,
            options.with_argb(0x8011_2233),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(vertices.len(), 6 * 4);
        assert!(vertices.iter().all(|v| v.color == 0x8033_2211));
    }
}
