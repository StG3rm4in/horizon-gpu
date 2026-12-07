# Retextured block entities

A block can draw some of its model's textures with the sprite of another block, chosen per block
entity: Tinkers' Construct's crafting station and tables have the legs of the planks they were made
of. This is the Horizon route for Mantle's `RetexturedModel`. The model stays a plain block model
of the packs, meshed with the terrain; the block entity only says which sprites some of its texture
names draw.

## Name the textures in the model

Give each retextured texture a name of its own in the model's `textures`, with the sprite drawn when
nothing replaces it:

```json
{"parent": "minecraft:block/block",
 "textures": {"leg": "minecraft:block/oak_planks", "top": "example:block/table_top",
              "particle": "#leg"},
 "elements": [ ... "down": {"texture": "#leg"} ... "up": {"texture": "#top"} ... ]}
```

A face draws a name's sprite whether its texture is the name or reaches it through other names
(`"bottom": "#leg"` and a face on `#bottom`), as Mantle resolves them.

## Answer from the block entity

The block entity's Part answers `block_entity_retexture` with a `TextureOverride` per name:

```rust,ignore
impl mod_api::BlockEntityPart for Table {
    fn block_entity_retexture(
        &self,
        _: &dyn mod_api::ClientHost,
        event: &mut mod_api::BlockEntityRetextureEvent<'_>,
    ) {
        if let Some(mod_api::Tag::String(block)) = event.entity.nbt.get(&"texture".into()) {
            event.textures.push(mod_api::TextureOverride::block("leg", block.to_string()));
        }
    }
}
```

`TextureOverride::block` draws the particle sprite of the block's default state, as Mantle's
`ModelHelper.getParticleTexture` does; `TextureOverride::sprite` names a block atlas sprite
(`minecraft:block/stone`) directly.

## How it is drawn

- A face reached through a replaced name draws the new sprite with its own UVs, shade, ambient
  occlusion, light and tint, in its own pass with the alpha test. The model's other faces keep their
  sprites, and a block without a block entity is never retextured.
- A replaced face takes no connected-texture or Fusion pick: those belong to the sprite it replaces.
- A name no face of the block's models reaches, a sprite the block atlas doesn't have and a block
  without a particle sprite change nothing; of two overrides of one name, the first counts.
- No answer, or no mod with the hook, draws the model exactly as the packs have it.

## When it is asked

The hook runs on the client's main thread, once a frame at most, for each mod block entity whose
data changed since it last answered, its first load included, in position order. Only a changed
answer meshes the block's section again, once. The answer is kept until the block entity changes, is
removed or its chunk unloads, and every block entity is asked again after a resource reload. The block
state changing alone (a table turned) doesn't ask again.

## Items

An item drawn by a special model renderer replaces the same names on its parts with
`SpecialModelPart::with_textures`, under the same rules (see
[Drawing an item with a special model renderer](special-item-renderers.md)): a table item shows the
planks its stack names.
