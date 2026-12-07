//! The `block_entity_retexture` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The texture names of the block model of the mod block entity at `pos` that draw with other
    /// sprites (Mantle's `RetexturedModel`: a Tinkers' Construct table drawn with the planks it
    /// was made of): push a `TextureOverride` per name into `textures`. `state` is the block's
    /// state and `entity` the block entity's data, read only. Asked on the client's main thread
    /// when the block entity first loads and again whenever its data changes; an unchanged answer
    /// remeshes nothing, a changed one remeshes its section once. No answer draws the model as
    /// its packs have it.
    #[notes = r##"### Retextured block entities: tables made of any planks

`block_entity_retexture` is the block half of Mantle's `RetexturedModel`, which Tinkers' Construct draws its
crafting station, part builder and tables with: the block model names some of its textures (`leg`,
`legBottom`, `bricks`), and each block entity says which sprite those names draw, usually the particle sprite
of the block it was crafted from. Push a `TextureOverride` per name; `TextureOverride::block` takes that
block's particle sprite, `TextureOverride::sprite` a block atlas sprite.

A face whose texture is the name, directly or through other names of the model (`"bottom": "#leg"`), draws the
sprite with its own UVs, shade, ambient occlusion, light and tint, in the face's own pass with the alpha test.
The other faces, and the faces of blocks without a block entity, keep their sprites; a face swapped this way
takes no connected-texture or Fusion pick, which belongs to the sprite it replaces. A name no face of the model
reaches, a sprite the block atlas doesn't have and a block without a particle sprite change nothing; of two
overrides of one name, the first counts.

The hook is asked on the client's main thread, once a frame at most, for each mod block entity whose data
changed since it last answered (its first load included), in position order. The block's section is meshed again
only when the answer differs from the last one. The answer is kept until the block entity changes, is removed or
its chunk unloads, and asked again after resources reload. The block state alone changing (a table turned) does
not ask again. Items draw the same names with `SpecialModelPart::with_textures`."##]
    #[hook(
        side = "client",
        contract = "collect",
        out = "textures",
        scope = "block_entity",
        key = "block",
        neoforge = "none (Mantle's RetexturedModel reads the block entity's IRetexturedBlockEntity model data)"
    )]
    fn block_entity_retexture();
}
