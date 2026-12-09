//! Geometry the frame builds on the CPU each time it draws: the breaking cracks (`cracks`), the sun,
//! moon and stars (`celestial_geometry`), the first-person hand and arm (`hand_geometry`,
//! `first_person_arm`) and the rain and snow around the camera (`weather_geometry`).
use super::*;
use horizon_client::breaking::CrackSprite;

impl Game<'_> {
    /// The cracks to draw and their stage sprites: our own mining and the other players'
    /// (`renderBlockDestroyAnimation`: within 32 blocks of the camera, the furthest progress on
    /// each block).
    pub(super) fn cracks(&self, camera: glam::DVec3) -> Vec<([i32; 3], CrackSprite)> {
        if self.mining.is_none() && self.destroying.is_empty() {
            return Vec::new();
        }
        // Only a renderer drawing the transparency path draws a translucent crack with its set.
        let transparent = self
            .renderer
            .as_ref()
            .is_some_and(|r| r.translucent_cracks_transparent());
        let mut stages: Vec<([i32; 3], u32)> = Vec::new();
        let mut add = |pos: [i32; 3], stage: u32| match stages.iter_mut().find(|c| c.0 == pos) {
            Some(c) => c.1 = c.1.max(stage),
            None => stages.push((pos, stage)),
        };
        if let Some(m) = &self.mining
            && let Some(stage) = m.stage()
        {
            add(m.pos, u32::from(stage));
        }
        let now = self.world.game_time;
        for (pos, stage, at) in self.destroying.values() {
            if now.saturating_sub(*at) <= 400 {
                add(*pos, u32::from(*stage));
            }
        }
        stages
            .into_iter()
            .filter(|(pos, _)| {
                let d = glam::DVec3::new(f64::from(pos[0]), f64::from(pos[1]), f64::from(pos[2]))
                    + 0.5
                    - camera;
                d.length_squared() <= 1024.0
            })
            .filter(|(pos, _)| {
                let state = self.world.block(pos[0], pos[1], pos[2]);
                self.res.facts().get(state).destroy_overlay
            })
            .filter_map(|(pos, stage)| {
                Some((
                    pos,
                    crack_sprite(&self.gui.atlas.sprites, stage, transparent)?,
                ))
            })
            .collect()
    }
    /// SkyRenderer.renderSunMoonAndStars: bodies on a frame rotated Y -90 then X by angle.
    /// Returns the sun and moon quads, and the stars' frame and brightness
    /// (the renderer keeps their geometry, built once). The bodies fade with
    /// the rain (`rainBrightness = 1 - rainLevel`, their colour's alpha). `moon` is a client
    /// mod's look for the moon (`moon_appearance`); `None`, always so without a listener, draws
    /// vanilla's.
    pub(super) fn celestial_geometry(
        &self,
        sky: &horizon_client::environment::Sky,
        rain: f32,
        moon: Option<&MoonLook>,
    ) -> (Vec<Vertex>, Option<(glam::Mat4, f32)>) {
        let sprites = &self.gui.atlas.sprites;
        if let Some(name) = moon.and_then(|look| look.sprite.as_deref())
            && !sprites.contains_key(name)
            && !UNKNOWN_MOON_SPRITE_LOGGED.swap(true, std::sync::atomic::Ordering::Relaxed)
        {
            log::warn!(
                "Horizon: moon_appearance: no sprite {name} in the GUI atlas, the phase's moon is \
                 drawn instead (logged once)"
            );
        }
        let out = celestial_bodies(sprites, sky, rain, moon);
        // SkyRenderer.renderStars: the static star buffer on the same frame.
        let stars = (sky.star_brightness > 0.0)
            .then(|| (celestial_frame(sky.star_angle), sky.star_brightness));
        (out, stars)
    }
    /// A client mod's moon and sky light for this frame (`moon_appearance`), asked only while a
    /// mod listens: `sky`'s light colour takes the mod's tint and the moon it asks for is
    /// returned. Without a listener nothing is asked, `sky` stays as it is to the bit and the
    /// moon is vanilla's (`None`).
    pub(super) fn ask_moon_look(
        &self,
        sky: &mut horizon_client::environment::Sky,
        partial: f32,
    ) -> Option<MoonLook> {
        if !mod_api::__private::listened(mod_api::HookId::MoonAppearance) {
            return None;
        }
        let mut phase = sky.moon_phase;
        let mut size = MOON_SIZE;
        let mut argb = u32::MAX;
        let mut sprite = None;
        let mut sky_light_argb = u32::MAX;
        self.native_moon_appearance(mod_api::__private::MoonAppearanceCall {
            partial,
            day_time: self.view_day_time(),
            phase: &mut phase,
            size: &mut size,
            argb: &mut argb,
            sprite: &mut sprite,
            sky_light_argb: &mut sky_light_argb,
        });
        sky.sky_light_color =
            horizon_client::environment::tint_sky_light(sky.sky_light_color, sky_light_argb);
        Some(MoonLook {
            phase,
            size,
            argb,
            sprite,
        })
    }
    /// The atlas entry and model width that the first-person arms use, including
    /// the fallback when the player's skin has not reached the atlas.
    fn first_person_arm_skin(&self) -> Option<(&str, &horizon_client::hud::Rect, bool)> {
        let model = self.player_model.as_ref();
        let slim = model.is_some_and(|m| m.slim);
        let sprites = &self.gui.atlas.sprites;
        let (sprite, rect) = model
            .and_then(|m| m.skin.as_deref())
            .and_then(|skin| sprites.get_key_value(skin))
            .or_else(|| sprites.get_key_value("entity/player/wide/steve"))?;
        Some((sprite.as_str(), rect, slim))
    }

    pub(in crate::game) fn local_player_arm_skin(&self) -> Option<(&str, bool)> {
        if !self.native_window() || self.player.is_none() {
            return None;
        }
        self.first_person_arm_skin()
            .map(|(sprite, _, slim)| (sprite, slim))
    }

    /// `renderPlayerHand` (`AvatarRenderer.renderHand`): the player's own
    /// `left` or right arm with its skin at pose `m`, in its rest pose
    /// turned 0.1 radians outwards. Mods are asked first (`RenderArmEvent`)
    /// and may draw at `m` or leave the arm out.
    pub(super) fn first_person_arm(
        &self,
        left: bool,
        m: glam::Mat4,
        light: u32,
        partial: f32,
        out: &mut Vec<Vertex>,
    ) {
        if mod_api::__private::listened(mod_api::HookId::RenderArm) {
            let eye = self.eye_position().unwrap_or_default();
            let mut draw = BlockEntityDraw::posed(
                partial,
                self.world.game_time,
                light,
                eye.map(|c| c.floor() as i32),
                m,
                horizon_client::block_entity_render::diffuse_lights(self.dim == Dim::Nether),
                std::mem::take(out),
            )
            .animated(self.animation_time());
            let mut canceled = false;
            self.native_render_arm(
                self.own_uuid(),
                self.own_entity_id(),
                left,
                &mut draw,
                &mut canceled,
            );
            *out = draw.into_vertices();
            if canceled {
                return;
            }
        }
        let Some((_, r, slim)) = self.first_person_arm_skin() else {
            return;
        };
        let Some(arm) = self.res.player_arm(slim, left).as_ref() else {
            return;
        };
        let z_rot = if left { -0.1 } else { 0.1 };
        let pose = |p: &horizon_client::mobs::Part| {
            let mut pose = p.pose;
            pose[3] = 0.0;
            pose[4] = 0.0;
            pose[5] = if p.name == arm.name { z_rot } else { 0.0 };
            pose
        };
        horizon_client::mobs::render_model(arm, m, &pose, [r.u0, r.v0, r.u1, r.v1], light, 0, out);
    }
    /// FirstPersonHandsAndItemsRenderer: the right arm or the held items of
    /// both hands in view space, converted to camera-relative world space,
    /// and where the arm and each item start, with the `currentRenderedItemId`
    /// a shader pack reads for them.
    pub(super) fn hand_geometry(&mut self, alpha: f64) -> (Vec<Vertex>, Vec<(u32, i32)>) {
        let mut out = Vec::new();
        let mut runs = Vec::new();
        // F1 hides both; a native HUD mode may keep the hands visible. The
        // replay player's hands remain visible in first person; freecam has
        // no player-view hand.
        if !fov::studio_draws_hand(
            self.studio.flying(),
            self.ui.hands_drawn(
                self.spectator(),
                self.sleeping.is_some(),
                self.camera_type.is_first_person(),
                self.player
                    .as_ref()
                    .is_some_and(|p| !p.health.dead_or_dying()),
                self.screen == Screen::Dead,
            ),
        ) {
            return (out, runs);
        }
        let a = alpha as f32;
        let interpolated_pitch = self.player_model.as_ref().map_or(self.pitch, |model| {
            model.previous_head_pitch + a * (self.pitch - model.previous_head_pitch)
        });
        // FirstPersonHandsAndItemsRenderer: the swing goes to the hand that
        // swings; each hand has its inverse arm height (the swap scale is 1
        // for every item but spears).
        let swing = self.swing.animation(a);
        let attacks = Hand::BOTH.map(|h| {
            if self.swing.attack_hand() == h {
                swing
            } else {
                0.0
            }
        });
        let heights = self.heights.interpolated(a);
        // The hand sway: both hands turn by a tenth of the bobs' lag.
        let to_world = self.sway.to_world(a, &self.view);
        let eye = self.eye_position().unwrap_or_default();
        let light = self.world.light(
            eye[0].floor() as i32,
            eye[1].floor() as i32,
            eye[2].floor() as i32,
        );
        let packed = (u32::from(light >> 4) * 16) | ((u32::from(light & 15) * 16) << 8);
        let shown = self.hands_shown();
        let main_arm_left = self.player_main_arm_left();
        let used_hand = self.used_hand();
        let spinning = self
            .player
            .as_ref()
            .is_some_and(|p| p.auto_spin_attack_ticks > 0);
        let items = self.visible_hand_items();
        let off_hand_empty = items[1].is_none();
        // Combat feel Legacy: a sword is held up while use is held, as 1.8.9's block looked.
        // Only the picture changes: the clicks and what they send stay 26.3's.
        let legacy_block = self.pvp_legacy_look()
            && self.right
            && self.screen == Screen::Playing
            && items[0]
                .as_ref()
                .is_some_and(|s| s.item.ends_with("_sword"))
            && match used_hand {
                None => true,
                Some(Hand::Off) => items[1]
                    .as_ref()
                    .is_some_and(|s| &*s.item == "minecraft:shield"),
                Some(Hand::Main) => false,
            };
        for (i, (hand, item)) in Hand::BOTH.into_iter().zip(items).enumerate() {
            if !shown[i] {
                continue;
            }
            let scale = item.as_ref().map_or(1.0, |stack| {
                self.pack
                    .item_renderer
                    .models
                    .swap_animation_scale(&horizon_client::item_render::stack_view(stack))
            });
            let attack = attacks[i];
            let inverse_height =
                horizon_client::first_person::equip_displacement(heights[i], scale);
            let snapshot = if mod_api::__private::listened(mod_api::HookId::RenderHand) {
                item.as_ref()
                    .filter(|stack| stack.count > 0)
                    .try_into_api()
                    .ok()
            } else {
                None
            };
            let mut render = mod_api::HandRender {
                player: self.own_uuid(),
                player_entity_id: self.own_entity_id(),
                hand,
                stack: snapshot.as_ref().and_then(Option::as_ref),
                partial: a,
                interpolated_pitch,
                swing: attack,
                equip: inverse_height,
                // LightCoordsUtil.pack(block, sky), as RenderHandEvent
                // gives it, not the vertex's encoding.
                packed_light: u32::from(light & 15) << 4 | u32::from(light >> 4) << 20,
                translation: [0.0; 3],
                rotation: [0.0; 3],
                scale: 1.0,
            };
            // RenderHandEvent: the mods pose the hand, draw in it or leave vanilla's out.
            if snapshot.is_some()
                && self.render_hand_cancelled(&mut render, to_world, packed, &mut out, &mut runs)
            {
                continue;
            }
            // No mod moved the hand (always so without one): no matrices to build.
            let [x, y, z] = render.translation;
            let [pitch, yaw, roll] = render.rotation;
            let pose = [x, y, z, pitch, yaw, roll, render.scale];
            let to_world = if pose == [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0] {
                to_world
            } else {
                to_world * native_hooks::hand_pose_matrix(pose)
            };
            // The main hand on its arm, the off hand on the other one.
            let left = main_arm_left != (hand == Hand::Off);
            // A Legacy sword held up hides the off hand's shield.
            if hand == Hand::Off && legacy_block {
                continue;
            }
            let Some(stack) = item else {
                // renderArmWithItem: only the main hand's empty arm shows,
                // on the main arm (the left one with the main hand set to
                // left), and not while the player is invisible.
                if hand == Hand::Off || self.own_invisible() {
                    continue;
                }
                // renderPlayerArm
                let m = to_world
                    * horizon_client::first_person::player_arm_pose(left, inverse_height, attack);
                runs.push((out.len() as u32, 0));
                self.first_person_arm(left, m, packed, a, &mut out);
                continue;
            };
            let item_id = self.rendered_item_id(&stack.item);
            if let Some(id) = maps::map_id(&stack) {
                use horizon_client::first_person::{MapHold, map_arm_poses, one_handed_map_pose};
                let hold = MapHold::of(hand, off_hand_empty);
                // renderOneHandedMap and renderTwoHandedMap: the arms under
                // the map, unless the player is invisible.
                if !self.own_invisible() {
                    runs.push((out.len() as u32, 0));
                    for (arm, pose) in map_arm_poses(hold, left, self.pitch, inverse_height, attack)
                    {
                        self.first_person_arm(arm, to_world * pose, packed, a, &mut out);
                    }
                }
                runs.push((out.len() as u32, item_id));
                match hold {
                    MapHold::TwoHanded => self.two_handed_map_geometry(
                        to_world,
                        attack,
                        inverse_height,
                        id,
                        packed,
                        &mut out,
                    ),
                    MapHold::OneHanded => self.held_map(
                        to_world * one_handed_map_pose(left, inverse_height, attack),
                        id,
                        packed,
                        &mut out,
                    ),
                }
                continue;
            }
            let mut owner = self.player_owner(Some(&stack));
            // The other hand may hold an equal stack: only the used
            // hand's item is in use, only the main hand's selected.
            owner.using_this_item &= used_hand == Some(hand);
            if hand == Hand::Off {
                owner.is_selected = false;
                owner.is_carried = false;
            }
            // The hand renderer's copy of the main hand stack.
            owner.fishing_cast_with_this_item =
                self.main_hand_rod() && self.cast_rod() == Some(&stack);
            let using = owner.using_this_item && owner.use_item_remaining_ticks > 0;
            let ticks_used =
                owner.use_duration as f32 - (owner.use_item_remaining_ticks as f32 - a + 1.0);
            use horizon_client::first_person::ItemPose;
            use item_use::ItemUseState;
            let state = using.then(|| self.item_use_state(&stack));
            use horizon_core::use_animation::UseAnimation;
            let pose = match state {
                Some(ItemUseState::Spear(timing)) => ItemPose::Spear {
                    timing,
                    time_held: ticks_used,
                    ticks_since_hit: self.kinetic_hit_ticks(a),
                },
                Some(ItemUseState::Other(UseAnimation::Bow)) => ItemPose::Bow { ticks_used },
                Some(ItemUseState::Other(UseAnimation::Crossbow)) | None
                    if &*stack.item == "minecraft:crossbow"
                        || state.map(ItemUseState::animation) == Some(UseAnimation::Crossbow) =>
                {
                    let charged = stack.data().is_some_and(|d| !d.charged.is_empty());
                    ItemPose::Crossbow {
                        ticks_used: (using && !charged).then_some(ticks_used),
                        charge_duration: owner.crossbow_charge_duration as f32,
                        // Only the main hand turns a charged crossbow aside.
                        charged: charged && hand == Hand::Main,
                    }
                }
                Some(ItemUseState::Other(UseAnimation::Trident)) => {
                    ItemPose::Trident { ticks_used }
                }
                // ItemUseAnimation.BRUSH: applyBrushTransform.
                Some(ItemUseState::Other(UseAnimation::Brush)) => ItemPose::Brush {
                    remaining: owner.use_item_remaining_ticks as f32,
                    partial: a,
                },
                Some(ItemUseState::Other(animation)) => item_use::held_use_pose(
                    animation,
                    &*stack.item == "minecraft:shield",
                    owner.use_item_remaining_ticks as f32,
                    owner.use_duration as f32,
                    a,
                ),
                _ if spinning => ItemPose::SpinAttack,
                // ItemInHandRenderer: a STAB swing of this hand jabs.
                _ if self
                    .swing
                    .current
                    .is_some_and(|c| c.hand == hand && c.animation.kind == 2) =>
                {
                    ItemPose::Stab
                }
                _ => ItemPose::Swing,
            };
            let mut m = to_world
                * horizon_client::first_person::item_pose(left, inverse_height, attack, pose);
            // PvP & HUD's shield size (100% is vanilla's), toward the hand holding it.
            let shield_size = self.pvp_shield_size();
            if shield_size != 100 && &*stack.item == "minecraft:shield" {
                m *= glam::Mat4::from_scale(glam::Vec3::splat(f32::from(shield_size) / 100.0));
            }
            // Seeded by the player id plus the context ordinal.
            let (context, seed) = if left {
                (
                    horizon_assets::item_model::DisplayContext::FirstPersonLeftHand,
                    3,
                )
            } else {
                (
                    horizon_assets::item_model::DisplayContext::FirstPersonRightHand,
                    4,
                )
            };
            let cit_hand = if hand == Hand::Off {
                horizon_client::cit::Hand::Off
            } else {
                horizon_client::cit::Hand::Main
            };
            let state = self.resolve_item_in_hand(&stack, context, Some(&owner), seed, cit_hand);
            // Combat feel Legacy: 1.8.9's pose for a flat item drawn with vanilla's display.
            if self.pvp_legacy_look()
                && !state.layers.is_empty()
                && state
                    .layers
                    .iter()
                    .all(|l| horizon_client::first_person::is_modern_flat_display(&l.matrix, left))
                && let Some(legacy) = horizon_client::first_person::legacy_item_pose(
                    left,
                    inverse_height,
                    attack,
                    pose,
                    hand == Hand::Main && legacy_block,
                )
            {
                m = to_world * legacy;
            }
            runs.push((out.len() as u32, item_id));
            let light = self.world.light(
                eye[0].floor() as i32,
                eye[1].floor() as i32,
                eye[2].floor() as i32,
            );
            self.submit_item_world(
                &state,
                m,
                block_entity_render::vertex_light(light),
                &mut out,
            );
        }
        // The hand has its own submit storage, which never uses improved
        // transparency (`LevelRenderer` alone calls `setUseImprovedTransparency`):
        // a held player head stays classic.
        for vertex in &mut out {
            vertex.layer &= !horizon_client::gfx::OIT_ENTITY;
        }
        (out, runs)
    }
    /// WeatherEffectRenderer: rain and snow columns within the weather radius, as many layers
    /// a column and as windswept as a client mod's storm asks (`sky_environment`'s `density` and
    /// `wind`; vanilla's one upright quad otherwise).
    pub(super) fn weather_geometry(
        &mut self,
        camera: glam::DVec3,
        alpha: f64,
    ) -> Vec<horizon_client::weather::Vertex> {
        use horizon_client::weather;
        let (intensity, storm) = self.view_precipitation(alpha as f32);
        if intensity <= 0.0 {
            return Vec::new();
        }
        let atlas = &self.gui.atlas;
        let (Some(rain_tex), Some(snow_tex)) = (
            atlas.sprites.get("environment/rain").copied(),
            atlas.sprites.get("environment/snow").copied(),
        ) else {
            return Vec::new();
        };
        let (cx, cy, cz) = (
            camera.x.floor() as i32,
            camera.y.floor() as i32,
            camera.z.floor() as i32,
        );
        // The 32x32 direction table supports at most a 15-block radius.
        let radius = self.settings.weather_radius.clamp(0, 15);
        let eye = camera.to_array();
        let view = self
            .view_frustum
            .as_ref()
            .filter(|_| self.pack_ids.is_none() && self.native_shaders.picked.is_empty());
        let mut rain = Vec::new();
        let mut snow_vertices = Vec::new();
        // Saturation keeps extreme camera coordinates from overflowing the loop.
        for z in cz.saturating_sub(radius)..=cz.saturating_add(radius) {
            for x in cx.saturating_sub(radius)..=cx.saturating_add(radius) {
                let top = self.rain_height(x, z);
                let y0 = cy.saturating_sub(radius).max(top);
                let y1 = cy.saturating_add(radius).max(top);
                if y1 == y0 {
                    continue;
                }
                if let Some(view) = view {
                    let (lo, hi) = storm.bounds(weather::column_bounds(x, y0, y1, z, eye));
                    if !view.intersects(glam::Vec3::from_array(lo), glam::Vec3::from_array(hi)) {
                        continue;
                    }
                }
                let Some(snow) = self.precipitation(x, cy, z) else {
                    continue;
                };
                let parameters = self.weather_parameters.get(x, z);
                let light = self.world.light(x, top.max(cy), z);
                let coords = i32::from(light & 15) << 4 | i32::from(light >> 4) << 20;
                // Only light brightening is needed here; UV phases stay zero.
                let lc = if snow {
                    let (block, sky) = (coords >> 4 & 15, coords >> 20 & 15);
                    ((block * 3 + 15) / 4) << 4 | ((sky * 3 + 15) / 4) << 20
                } else {
                    coords
                };
                let column = weather::Column {
                    x,
                    z,
                    bottom_y: y0,
                    top_y: y1,
                    u_offset: 0.0,
                    v_offset: 0.0,
                    light_coords: lc,
                };
                let r = if snow { snow_tex } else { rain_tex };
                let out = if snow { &mut snow_vertices } else { &mut rain };
                weather::storm_vertices(
                    &column,
                    parameters,
                    snow,
                    eye,
                    radius,
                    intensity,
                    [r.u0, r.v0, r.u1 - r.u0, r.v1 - r.v0],
                    storm,
                    |quad| out.extend(quad),
                );
            }
        }
        // Vanilla draws every rain column before the snow ones.
        rain.extend(snow_vertices);
        rain
    }
}

/// The moon's phase sprites, 0 full moon to 7 waxing gibbous (`buildMoonPhases`).
const MOON_PHASES: [&str; 8] = [
    "environment/celestial/moon/full_moon",
    "environment/celestial/moon/waning_gibbous",
    "environment/celestial/moon/third_quarter",
    "environment/celestial/moon/waning_crescent",
    "environment/celestial/moon/new_moon",
    "environment/celestial/moon/waxing_crescent",
    "environment/celestial/moon/first_quarter",
    "environment/celestial/moon/waxing_gibbous",
];
const SUN: &str = "environment/celestial/sun";
/// Half the sun's and the moon's quad side at distance 100.
const SUN_SIZE: f32 = 30.0;
const MOON_SIZE: f32 = 20.0;
/// The largest moon a mod's look draws: half a side of 200 at distance 100 already spans most
/// of the sky.
const MAX_MOON_SIZE: f32 = 200.0;

/// Whether a mod's moon sprite the atlas lacks was logged: once a run.
static UNKNOWN_MOON_SPRITE_LOGGED: std::sync::atomic::AtomicBool =
    std::sync::atomic::AtomicBool::new(false);

/// A client mod's moon for one frame (`moon_appearance`), as its listeners left it.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct MoonLook {
    /// 0 full moon to 7; a larger phase wraps.
    pub(super) phase: u32,
    /// Half the quad's side at distance 100; one that isn't finite and positive draws 20, and
    /// one over 200 draws 200.
    pub(super) size: f32,
    /// ARGB, times the white body colour; its alpha times the rain fade.
    pub(super) argb: u32,
    /// A GUI atlas sprite drawn instead of the phase's; one the atlas lacks draws the phase's.
    pub(super) sprite: Option<String>,
}

/// SkyRenderer's frame for a body or the stars at `angle`: Y -90 degrees, then X by `angle`.
fn celestial_frame(angle: f32) -> glam::Mat4 {
    glam::Mat4::from_rotation_y((-90.0f32).to_radians())
        * glam::Mat4::from_rotation_x(angle.to_radians())
}

/// The bodies' colour, ABGR: white, its alpha the rain fade (`rainBrightness = 1 - rainLevel`).
fn body_color(rain: f32) -> u32 {
    0x00FF_FFFF | (((1.0 - rain).clamp(0.0, 1.0) * 255.0).round() as u32) << 24
}

/// `x * y / 255` rounded to the nearest, for two 8-bit channels.
fn mul_255(x: u8, y: u8) -> u8 {
    ((u16::from(x) * u16::from(y) + 127) / 255) as u8
}

/// The ABGR body colour times a mod's `argb`, channel by channel: white takes the mod's colour,
/// and the rain fade's alpha is multiplied by the mod's alpha. A white opaque `argb` keeps it.
fn tint_abgr(abgr: u32, argb: u32) -> u32 {
    let [a, r, g, b] = argb.to_be_bytes();
    let [body_r, body_g, body_b, body_a] = abgr.to_le_bytes();
    u32::from_le_bytes([
        mul_255(body_r, r),
        mul_255(body_g, g),
        mul_255(body_b, b),
        mul_255(body_a, a),
    ])
}

/// One body's quad (`buildCelestialQuad`, `buildMoonPhases`): sprite `r`, `size` half its side
/// at distance 100 on the frame turned by `angle`, colour `color` (ABGR). The moon shines at the
/// low HDR tier (`mesher::hdr_tier`), not the sun's, and its UVs run the other way round.
fn celestial_quad(
    r: &horizon_client::hud::Rect,
    angle: f32,
    size: f32,
    moon: bool,
    color: u32,
) -> [Vertex; 4] {
    let tier = if moon {
        horizon_client::mesher::LOW
    } else {
        horizon_client::mesher::VERY_BRIGHT
    };
    let m = celestial_frame(angle);
    let corners = [(-size, -size), (size, -size), (size, size), (-size, size)];
    let uv = if moon {
        [[r.u1, r.v1], [r.u0, r.v1], [r.u0, r.v0], [r.u1, r.v0]]
    } else {
        [[r.u0, r.v0], [r.u1, r.v0], [r.u1, r.v1], [r.u0, r.v1]]
    };
    std::array::from_fn(|i| {
        let (x, z) = corners[i];
        Vertex {
            normal: [0; 4],
            pos: m.transform_point3(glam::Vec3::new(x, 100.0, z)).to_array(),
            uv: uv[i],
            layer: 2 | u32::from(tier) << 16,
            color,
            light: 0,
            glint_uv: [0.0, 0.0],
        }
    })
}

/// The moon phase's sprite; a phase over 7 wraps.
fn moon_phase_sprite(sprites: &Sprites, phase: u32) -> Option<&horizon_client::hud::Rect> {
    sprites.get(MOON_PHASES[(phase % 8) as usize])
}

/// The sun's quad, then the moon's, from the GUI atlas' `sprites`; a body whose sprite is missing
/// is left out. Under `moon` `None` the moon is the sky's phase at size 20 in the body colour, as
/// vanilla draws it. A mod's look takes its phase (wrapped), its size (20 when not finite and
/// positive, at most 200), its colour times the body's, and its sprite (the phase's when the
/// atlas lacks it).
fn celestial_bodies(
    sprites: &Sprites,
    sky: &horizon_client::environment::Sky,
    rain: f32,
    moon: Option<&MoonLook>,
) -> Vec<Vertex> {
    let body = body_color(rain);
    let mut out = Vec::with_capacity(8);
    if let Some(r) = sprites.get(SUN) {
        out.extend(celestial_quad(r, sky.sun_angle, SUN_SIZE, false, body));
    }
    let (sprite, size, color) = match moon {
        None => (moon_phase_sprite(sprites, sky.moon_phase), MOON_SIZE, body),
        Some(look) => (
            look.sprite
                .as_deref()
                .and_then(|name| sprites.get(name))
                .or_else(|| moon_phase_sprite(sprites, look.phase)),
            if look.size.is_finite() && look.size > 0.0 {
                look.size.min(MAX_MOON_SIZE)
            } else {
                MOON_SIZE
            },
            tint_abgr(body, look.argb),
        ),
    };
    if let Some(r) = sprite {
        out.extend(celestial_quad(r, sky.moon_angle, size, true, color));
    }
    out
}

#[cfg(test)]
#[path = "tests/moon_appearance_tests.rs"]
mod moon_appearance_tests;

// `destroy_stage_0` .. `destroy_stage_9`: the sprite name by stage, so the
// lookup does not format a string per crack.
const DESTROY_STAGES: [&str; 10] = [
    "block/destroy_stage_0",
    "block/destroy_stage_1",
    "block/destroy_stage_2",
    "block/destroy_stage_3",
    "block/destroy_stage_4",
    "block/destroy_stage_5",
    "block/destroy_stage_6",
    "block/destroy_stage_7",
    "block/destroy_stage_8",
    "block/destroy_stage_9",
];
// `ModelBakery.DESTROY_STAGES_OIT`: with improved transparency a translucent block's crack is an
// ordinary translucent quad (`OIT_CRUMBLING`) and uses its own sprites.
const DESTROY_STAGES_OIT: [&str; 10] = [
    "block/destroy_oit_stage_0",
    "block/destroy_oit_stage_1",
    "block/destroy_oit_stage_2",
    "block/destroy_oit_stage_3",
    "block/destroy_oit_stage_4",
    "block/destroy_oit_stage_5",
    "block/destroy_oit_stage_6",
    "block/destroy_oit_stage_7",
    "block/destroy_oit_stage_8",
    "block/destroy_oit_stage_9",
];

type Sprites = std::collections::HashMap<String, horizon_client::hud::Rect>;

/// A stage sprite as `[u0, v0, width, height]`: each crack carries its own size, as a resource
/// pack may replace one set and not the other (a 32x pack's `destroy_stage_*` beside vanilla's 16x
/// `destroy_oit_stage_*`, #11164).
fn stage_sprite(sprites: &Sprites, name: &str) -> Option<[f32; 4]> {
    let r = sprites.get(name)?;
    Some([r.u0, r.v0, r.u1 - r.u0, r.v1 - r.v0])
}

/// Stage `stage`'s sprites. A solid block's crack is always classic; a translucent block's takes
/// the transparency set only when the renderer draws it `transparent` (`OIT_CRUMBLING`), as the
/// classic multiply would darken that set's black lines and double its white ones.
fn crack_sprite(sprites: &Sprites, stage: u32, transparent: bool) -> Option<CrackSprite> {
    let solid = stage_sprite(sprites, DESTROY_STAGES.get(stage as usize)?)?;
    let translucent = DESTROY_STAGES_OIT
        .get(stage as usize)
        .filter(|_| transparent)
        .and_then(|name| stage_sprite(sprites, name));
    Some(CrackSprite {
        solid,
        translucent: translucent.unwrap_or(solid),
    })
}

/// Stage 0's classic sprite, for a shader pack's cracks (`project_cracks`), which are all classic.
pub(super) fn crumbling_sprite(sprites: &Sprites) -> [f32; 4] {
    stage_sprite(sprites, DESTROY_STAGES[0]).unwrap_or([0.0; 4])
}

#[cfg(test)]
mod crack_sprite_tests {
    use super::*;

    #[test]
    fn only_a_translucent_crack_drawn_transparent_takes_the_transparency_set() {
        let rect = |u0: f32, size: f32| horizon_client::hud::Rect {
            u0,
            v0: 0.0,
            u1: u0 + size,
            v1: size,
            w: 16,
            h: 16,
        };
        // A pack's 32x destroy stages beside vanilla's 16x transparency stages, in a 1024-wide atlas.
        let mut sprites = Sprites::from([
            ("block/destroy_stage_3".to_owned(), rect(0.0, 32.0 / 1024.0)),
            (
                "block/destroy_oit_stage_3".to_owned(),
                rect(0.5, 16.0 / 1024.0),
            ),
        ]);
        let classic = [0.0, 0.0, 32.0 / 1024.0, 32.0 / 1024.0];
        let transparency = [0.5, 0.0, 16.0 / 1024.0, 16.0 / 1024.0];
        assert_eq!(
            crack_sprite(&sprites, 3, true),
            Some(CrackSprite {
                solid: classic,
                translucent: transparency
            })
        );
        assert_eq!(
            crack_sprite(&sprites, 3, false),
            Some(CrackSprite {
                solid: classic,
                translucent: classic
            })
        );
        // Without a transparency sprite the crack still draws, classic.
        let classic_only = Sprites::from([sprites.remove_entry("block/destroy_stage_3").unwrap()]);
        assert_eq!(
            crack_sprite(&classic_only, 3, true),
            Some(CrackSprite {
                solid: classic,
                translucent: classic
            })
        );
    }

    #[test]
    fn weather_column_bounds_strictly_enclose_column_quad() {
        let camera = [0.0, 70.0, 0.0];
        let (lo, hi) = horizon_client::weather::column_bounds(5, 60, 80, -10, camera);
        assert_eq!(lo, [4.5, -10.0, -10.5]);
        assert_eq!(hi, [6.5, 10.0, -8.5]);
    }
}
