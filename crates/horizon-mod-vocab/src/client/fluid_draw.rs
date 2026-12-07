//! Still-fluid boxes and Mantle-style fluid cuboids drawn by block entity, mob and player submit
//! hooks ([`BlockEntityDrawContext::fluid_box`](crate::BlockEntityDrawContext::fluid_box),
//! [`BlockEntityDrawContext::fluid_cuboid`](crate::BlockEntityDrawContext::fluid_cuboid)).

/// How [`BlockEntityDrawContext::fluid_box`](crate::BlockEntityDrawContext::fluid_box) draws a
/// still fluid: a machine's tank, a basin's contents.
#[derive(Clone, Copy, Debug, PartialEq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct FluidBoxOptions {
    /// `0xAARRGGBB` drawn in place of the stack's own tint: plain water's `0xFF3F76E4`
    /// (never the biome's water colour), lava's white, a mod fluid's look's `tint`. `None` keeps
    /// the stack's. A stack with components is drawn only with one.
    pub argb: Option<u32>,
    /// Whether the box's bottom face is drawn; the other five always are.
    /// [`fluid_cuboid`](crate::BlockEntityDrawContext::fluid_cuboid) does not read it.
    pub render_bottom: bool,
    /// `TextureAtlasSprite.uvShrinkRatio`, `0.0..=1.0`: how far each face's UVs pull in towards
    /// the sprite's centre. A port passes its sprite's own, 4 over the largest dimension of the
    /// atlas it was stitched into; Horizon keeps block sprites in arrays, so it asks for it.
    pub uv_shrink_ratio: f32,
}

impl FluidBoxOptions {
    /// The stack's own tint, `render_bottom` and `uv_shrink_ratio`. The draw call checks the ratio.
    #[inline]
    pub fn new(render_bottom: bool, uv_shrink_ratio: f32) -> Self {
        Self {
            argb: None,
            render_bottom,
            uv_shrink_ratio,
        }
    }

    /// The same options drawn in `argb` (`0xAARRGGBB`) instead of the stack's tint.
    #[inline]
    pub fn with_argb(self, argb: u32) -> Self {
        Self {
            argb: Some(argb),
            ..self
        }
    }
}

/// One face of a [`fluid_cuboid`](crate::BlockEntityDrawContext::fluid_cuboid), as Mantle's
/// `FluidCuboid.FluidFace`: which of the fluid's sprites it tiles and how its texture is turned.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct FluidFace {
    /// The fluid's flowing sprite, half of it to a block (8 texels, Mantle's
    /// `size = flowing ? 8 : 16`), in place of its still sprite, whole to a block.
    pub flowing: bool,
    /// Degrees the texture is turned, as a block model face's `rotation`: 0, 90, 180 or 270.
    pub rotation: u16,
}

impl FluidFace {
    /// The still sprite, unturned: Mantle's `FluidFace.NORMAL`, every face of a cuboid that
    /// names none.
    pub const STILL: Self = Self {
        flowing: false,
        rotation: 0,
    };

    /// A face tiling the flowing sprite when `flowing`, else the still one, turned `rotation`
    /// degrees. The draw call checks the rotation.
    #[inline]
    pub fn new(flowing: bool, rotation: u16) -> Self {
        Self { flowing, rotation }
    }
}

/// The faces a [`fluid_cuboid`](crate::BlockEntityDrawContext::fluid_cuboid) draws, as a
/// Mantle `FluidCuboid`'s `faces`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct FluidFaces {
    /// By `Direction`: down, up, north, south, west, east. `None` leaves that face out.
    pub faces: [Option<FluidFace>; 6],
    /// Each face is drawn facing in as well as out, both ways culled from behind: a smeltery's
    /// fluid seen from inside (`TinkerRenderTypes.SMELTERY_FLUID`, `NO_CULL`).
    pub double_sided: bool,
}

impl FluidFaces {
    /// `faces` by `Direction` (down, up, north, south, west, east), each drawn facing out.
    #[inline]
    pub fn new(faces: [Option<FluidFace>; 6]) -> Self {
        Self {
            faces,
            double_sided: false,
        }
    }

    /// Every face as `face`: a Mantle cuboid that names no faces is `all(FluidFace::STILL)`.
    #[inline]
    pub fn all(face: FluidFace) -> Self {
        Self::new([Some(face); 6])
    }

    /// The same faces, each drawn facing in as well.
    #[inline]
    pub fn with_double_sided(self) -> Self {
        Self {
            double_sided: true,
            ..self
        }
    }
}

/// Why [`BlockEntityDrawContext::fluid_box`](crate::BlockEntityDrawContext::fluid_box) or
/// [`fluid_cuboid`](crate::BlockEntityDrawContext::fluid_cuboid) drew nothing. A refused box
/// appends no geometry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub enum FluidBoxError {
    /// The stack is neither `minecraft:water`, `minecraft:lava` nor a fluid a mod gives a look
    /// (`data/<id>/horizon/fluid/`): an unresolved fluid or one without a look. Or it has a
    /// component patch and the options give no `argb` to draw it in.
    UnsupportedFluid,
    /// The loaded resources have no layer for a sprite the box draws: the fluid's still sprite,
    /// or its flowing one under a flowing face.
    MissingSprite,
    /// A bound is not finite or beyond 1,048,576 blocks, a minimum exceeds its maximum, the
    /// box would tile into more than 65,536 quads, the shrink ratio is outside `0.0..=1.0`, or
    /// a face's rotation is not 0, 90, 180 or 270.
    InvalidBox,
}
