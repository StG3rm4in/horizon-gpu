//! Runtime model-part trim requests share the atlas upload path with vanilla trim slots.
use super::{ResourceSource, TrimRegistry, TrimTexture};
use crate::{
    font::Patch,
    hud::{HudAtlas, MOD_TRIM_SLOTS, Rect},
};
use std::collections::HashSet;

const PENDING: usize = 64;
const MISSING: usize = 512;

struct Resident {
    name: String,
    rect: Rect,
    tint: u32,
    used: bool,
}

/// Runtime atlas allocation for mod draws. Slots are written only before geometry submission.
#[derive(Default)]
pub struct ModelPartTrims {
    revision: Option<u64>,
    pending: Vec<String>,
    missing: HashSet<String>,
    slots: Vec<Resident>,
}

impl ModelPartTrims {
    fn sync_atlas(&mut self, revision: u64) {
        if self.revision != Some(revision) {
            *self = Self {
                revision: Some(revision),
                ..Self::default()
            };
        }
    }

    /// Pins a resident sprite for this frame or requests it for the next preparation.
    pub fn lookup(&mut self, name: &str, revision: u64) -> Option<(Rect, u32)> {
        self.sync_atlas(revision);
        if let Some(sprite) = self.slots.iter_mut().find(|sprite| sprite.name == name) {
            sprite.used = true;
            return Some((sprite.rect, sprite.tint));
        }
        if name.len() <= 512
            && self.pending.len() < PENDING
            && !self.missing.contains(name)
            && !self.pending.iter().any(|entry| entry == name)
        {
            self.pending.push(name.into());
        }
        None
    }

    /// Prepares requests in submission order. A slot seen in the last frame
    /// or filled by this preparation is protected from eviction in this pass.
    pub fn prepare(
        &mut self,
        registry: &TrimRegistry,
        root: &ResourceSource,
        atlas: &HudAtlas,
        patches: &mut Vec<Patch>,
    ) {
        self.sync_atlas(atlas.revision);
        for name in self.pending.drain(..) {
            let index = if self.slots.len() < MOD_TRIM_SLOTS {
                self.slots.len()
            } else if let Some(index) = self.slots.iter().position(|slot| !slot.used) {
                index
            } else {
                break;
            };
            let Some(area) = atlas.sprites.get(&format!("horizon/mod_trim{index}")) else {
                break;
            };
            let Some((rect, tint, patch)) = prepare(&name, registry, root, atlas, area) else {
                if self.missing.len() < MISSING {
                    self.missing.insert(name);
                }
                continue;
            };
            let resident = Resident {
                name,
                rect,
                tint,
                used: true,
            };
            patches.push(patch);
            if index == self.slots.len() {
                self.slots.push(resident);
            } else {
                self.slots[index] = resident;
            }
        }
        for slot in &mut self.slots {
            slot.used = false;
        }
    }
}

fn prepare(
    name: &str,
    registry: &TrimRegistry,
    root: &ResourceSource,
    atlas: &HudAtlas,
    area: &Rect,
) -> Option<(Rect, u32, Patch)> {
    let (layer, ids) = name
        .strip_prefix(mod_api::ARMOR_TRIM_SPRITE_PREFIX)?
        .split_once('#')?;
    let (material, pattern) = ids.split_once('#')?;
    if !matches!(layer, "humanoid" | "humanoid_leggings") {
        return None;
    }
    mod_api::Identifier::parse_namespaced(material)?;
    mod_api::Identifier::parse_namespaced(pattern)?;
    let trim = TrimTexture::resolve(registry, &[], material, pattern, layer)?;
    let ((w, h, rgba), swapped) = trim.generate_with_palette(root)?;
    if w > area.w || h > area.h {
        return None;
    }
    let tint = if swapped {
        0xFF_FFFF
    } else {
        registry
            .material_colors
            .get(material)
            .copied()
            .unwrap_or(0xFF_FFFF)
    };
    let (aw, ah) = (atlas.width as f32, atlas.height as f32);
    let (x, y) = ((area.u0 * aw).round(), (area.v0 * ah).round());
    let rect = Rect {
        u0: area.u0,
        v0: area.v0,
        u1: (x + w as f32) / aw,
        v1: (y + h as f32) / ah,
        w,
        h,
    };
    let patch = Patch {
        x: x as u32,
        y: y as u32,
        width: w,
        height: h,
        rgba,
    };
    Some((rect, tint, patch))
}

#[cfg(test)]
mod tests {
    use super::*;
    use horizon_assets::resource_source::Resource;
    use mod_api::{ArmorTrimLayer, armor_trim_sprite};
    use std::collections::BTreeMap;

    fn png(pixel: [u8; 4]) -> Resource {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, 1, 1);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder
            .write_header()
            .unwrap()
            .write_image_data(&pixel)
            .unwrap();
        Resource::bytes(bytes)
    }

    #[test]
    fn resolves_pixels_falls_back_and_protects_active_slots_until_reload() {
        let pattern = "assets/test/textures/trims/entity/humanoid/swirl.png";
        let base = [120, 120, 120, 255];
        let cobalt = [12, 72, 196, 255];
        let mut files = BTreeMap::from([
            (pattern.into(), png(base)),
            (
                format!("{pattern}.mcmeta"),
                Resource::bytes(br#"{"palette":{"base_palette":"test:base"}}"#.to_vec()),
            ),
            ("assets/test/textures/palettes/base.png".into(), png(base)),
            (
                "assets/test/textures/palettes/cobalt.png".into(),
                png(cobalt),
            ),
            (
                "data/test/trim_pattern/swirl.json".into(),
                Resource::bytes(br#"{"asset_id":"test:swirl"}"#.to_vec()),
            ),
        ]);
        for i in 0..=MOD_TRIM_SLOTS {
            let palette = if i == 0 {
                "test:cobalt"
            } else {
                "test:missing"
            };
            files.insert(
                format!("data/test/trim_material/m{i}.json"),
                Resource::bytes(
                    format!(
                        r##"{{"palette_id":"{palette}","description":{{"color":"#2376dd"}}}}"##
                    )
                    .into_bytes(),
                ),
            );
        }
        let root = ResourceSource::indexed(files);
        let registry = TrimRegistry::load(&root);
        let atlas = |revision| {
            let mut atlas = HudAtlas::fonts(&root).unwrap();
            atlas.revision = revision;
            atlas.width = MOD_TRIM_SLOTS as u32;
            atlas.height = 1;
            for i in 0..MOD_TRIM_SLOTS {
                atlas.sprites.insert(
                    format!("horizon/mod_trim{i}"),
                    Rect {
                        u0: i as f32 / atlas.width as f32,
                        v0: 0.0,
                        u1: (i + 1) as f32 / atlas.width as f32,
                        v1: 1.0,
                        w: 1,
                        h: 1,
                    },
                );
            }
            atlas
        };
        let request = |i| {
            armor_trim_sprite(
                &format!("test:m{i}"),
                "test:swirl",
                ArmorTrimLayer::Humanoid,
            )
        };
        let absent = armor_trim_sprite("test:m0", "test:swirl", ArmorTrimLayer::Leggings);
        let mut slots = ModelPartTrims::default();
        let mut patches = Vec::new();
        assert!(slots.lookup(&absent, 1).is_none());
        for i in 0..=MOD_TRIM_SLOTS {
            let sprite = request(i);
            assert!(slots.lookup(&sprite, 1).is_none());
            assert!(slots.lookup(&sprite, 1).is_none());
        }
        slots.prepare(&registry, &root, &atlas(1), &mut patches);
        assert_eq!(patches.len(), MOD_TRIM_SLOTS);
        assert_eq!(patches[0].rgba, cobalt);
        assert_eq!(patches[1].rgba, base);
        assert!(slots.lookup(&absent, 1).is_none());
        assert!(slots.missing.contains(&absent));
        for i in 0..MOD_TRIM_SLOTS {
            assert_eq!(
                slots.lookup(&request(i), 1).unwrap().1,
                if i == 0 { 0xFF_FFFF } else { 0x2376DD }
            );
        }
        assert!(slots.lookup(&request(MOD_TRIM_SLOTS), 1).is_none());
        patches.clear();
        slots.prepare(&registry, &root, &atlas(1), &mut patches);
        assert!(patches.is_empty());
        assert!(slots.lookup(&request(0), 2).is_none());
        assert!(slots.missing.is_empty());
        slots.prepare(&registry, &root, &atlas(2), &mut patches);
        assert_eq!(patches[0].rgba, cobalt);
    }
}
