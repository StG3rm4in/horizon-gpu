//! The moon a client mod asks for (`moon_appearance`): with no listener the sun and moon are
//! today's to the bit; a mod's look changes the moon alone, and each value that can't be drawn
//! falls back.
use super::*;
use horizon_client::environment::Sky;
use horizon_client::hud::Rect;

const BLOOD_MOON: &str = "magic:gui/blood_moon";

/// The sprite in column `i` of a row of sixteen.
fn rect(i: usize) -> Rect {
    let u0 = i as f32 / 16.0;
    Rect {
        u0,
        v0: 0.25,
        u1: u0 + 1.0 / 16.0,
        v1: 0.25 + 1.0 / 16.0,
        w: 16,
        h: 16,
    }
}

/// The sun, the eight phases and a mod's sprite, each in its own place.
fn test_sprites() -> Sprites {
    let mut sprites = Sprites::from([(SUN.to_owned(), rect(0)), (BLOOD_MOON.to_owned(), rect(9))]);
    for (i, phase) in MOON_PHASES.iter().enumerate() {
        sprites.insert((*phase).to_owned(), rect(i + 1));
    }
    sprites
}

/// A sky at moon `phase`, its bodies turned off the axes.
fn sky_at(phase: u32) -> Sky {
    Sky {
        sun_angle: 197.5,
        moon_angle: 17.5,
        moon_phase: phase,
        ..Sky::default()
    }
}

/// The look a listener that changes nothing leaves.
fn untouched(phase: u32) -> MoonLook {
    MoonLook {
        phase,
        size: MOON_SIZE,
        argb: u32::MAX,
        sprite: None,
    }
}

type Bits = ([u32; 3], [u32; 2], u32, u32, u32, [i8; 4], [u32; 2]);

/// Each vertex, to the bit.
fn bits(vertices: &[Vertex]) -> Vec<Bits> {
    vertices
        .iter()
        .map(|v| {
            (
                v.pos.map(f32::to_bits),
                v.uv.map(f32::to_bits),
                v.layer,
                v.color,
                v.light,
                v.normal,
                v.glint_uv.map(f32::to_bits),
            )
        })
        .collect()
}

/// The sun and moon `celestial_geometry` drew before `moon_appearance`, frozen.
fn frozen(sprites: &Sprites, sky: &Sky, rain: f32) -> Vec<Vertex> {
    const PHASES: [&str; 8] = [
        "environment/celestial/moon/full_moon",
        "environment/celestial/moon/waning_gibbous",
        "environment/celestial/moon/third_quarter",
        "environment/celestial/moon/waning_crescent",
        "environment/celestial/moon/new_moon",
        "environment/celestial/moon/waxing_crescent",
        "environment/celestial/moon/first_quarter",
        "environment/celestial/moon/waxing_gibbous",
    ];
    let body_color = 0x00FF_FFFF | (((1.0 - rain).clamp(0.0, 1.0) * 255.0).round() as u32) << 24;
    let mut out = Vec::with_capacity(8);
    let frame = |angle: f32| {
        glam::Mat4::from_rotation_y((-90.0f32).to_radians())
            * glam::Mat4::from_rotation_x(angle.to_radians())
    };
    let mut body = |name: &str, angle: f32, size: f32, moon: bool| {
        let Some(r) = sprites.get(name).copied() else {
            return;
        };
        let tier = if moon {
            horizon_client::mesher::LOW
        } else {
            horizon_client::mesher::VERY_BRIGHT
        };
        let m = frame(angle);
        let corners = [(-size, -size), (size, -size), (size, size), (-size, size)];
        let uv = if moon {
            [[r.u1, r.v1], [r.u0, r.v1], [r.u0, r.v0], [r.u1, r.v0]]
        } else {
            [[r.u0, r.v0], [r.u1, r.v0], [r.u1, r.v1], [r.u0, r.v1]]
        };
        for ((x, z), uv) in corners.iter().zip(uv) {
            let p = m.transform_point3(glam::Vec3::new(*x, 100.0, *z));
            out.push(Vertex {
                normal: [0; 4],
                pos: p.to_array(),
                uv,
                layer: 2 | u32::from(tier) << 16,
                color: body_color,
                light: 0,
                glint_uv: [0.0, 0.0],
            });
        }
    };
    body("environment/celestial/sun", sky.sun_angle, 30.0, false);
    body(PHASES[sky.moon_phase as usize], sky.moon_angle, 20.0, true);
    out
}

/// Asserts a quad's corners are at ±`size` on its body's frame, in the order it is built, at
/// height 100.
fn assert_corners(quad: &[Vertex], angle: f32, size: f32) {
    let to_frame = celestial_frame(angle).inverse();
    let expected = [(-size, -size), (size, -size), (size, size), (-size, size)];
    assert_eq!(quad.len(), 4);
    for (v, (x, z)) in quad.iter().zip(expected) {
        let p = to_frame.transform_point3(glam::Vec3::from_array(v.pos));
        assert!(
            (p.x - x).abs() < 1e-3 && (p.y - 100.0).abs() < 1e-3 && (p.z - z).abs() < 1e-3,
            "{p} for ({x}, 100, {z})"
        );
    }
}

/// The moon's UVs for sprite `r`: they run the other way round from the sun's.
fn moon_uv(r: &Rect) -> Vec<[f32; 2]> {
    vec![[r.u1, r.v1], [r.u0, r.v1], [r.u0, r.v0], [r.u1, r.v0]]
}

fn uvs(quad: &[Vertex]) -> Vec<[f32; 2]> {
    quad.iter().map(|v| v.uv).collect()
}

#[test]
fn without_a_listener_the_sun_and_moon_are_todays_to_the_bit() {
    let sprites = test_sprites();
    for phase in 0..8 {
        for rain in [0.0, 0.5] {
            let sky = sky_at(phase);
            let today = bits(&frozen(&sprites, &sky, rain));
            assert_eq!(today.len(), 8);
            assert_eq!(
                bits(&celestial_bodies(&sprites, &sky, rain, None)),
                today,
                "phase {phase}, rain {rain}"
            );
            // A listener that changes nothing draws the same.
            assert_eq!(
                bits(&celestial_bodies(
                    &sprites,
                    &sky,
                    rain,
                    Some(&untouched(phase))
                )),
                today,
                "phase {phase}, rain {rain}, untouched look"
            );
        }
    }
    // A body without its sprite is still left out.
    let mut moon_only = test_sprites();
    moon_only.remove(SUN);
    let sky = sky_at(4);
    let drawn = celestial_bodies(&moon_only, &sky, 0.0, None);
    assert_eq!(drawn.len(), 4);
    assert_eq!(bits(&drawn), bits(&frozen(&moon_only, &sky, 0.0)));
}

#[test]
fn a_look_sets_the_moons_size_and_leaves_the_sun() {
    let sprites = test_sprites();
    let sky = sky_at(0);
    let look = MoonLook {
        size: 40.0,
        ..untouched(0)
    };
    let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&look));
    assert_eq!(drawn.len(), 8);
    assert_corners(&drawn[4..], sky.moon_angle, 40.0);
    assert_corners(&drawn[..4], sky.sun_angle, 30.0);
    assert_eq!(bits(&drawn[..4]), bits(&frozen(&sprites, &sky, 0.0)[..4]));
}

#[test]
fn a_look_tints_the_moon_times_the_rain_fade_as_abgr() {
    let sprites = test_sprites();
    let sky = sky_at(0);
    for (rain, argb, abgr) in [
        (0.0, 0xFF99_0000, 0xFF00_0099),
        (0.5, 0xFF99_0000, 0x8000_0099),
        (1.0, 0xFF99_0000, 0x0000_0099),
        (0.5, 0x8000_00FF, 0x40FF_0000),
        (0.0, 0x8000_FF00, 0x8000_FF00),
    ] {
        let look = MoonLook {
            argb,
            ..untouched(0)
        };
        let drawn = celestial_bodies(&sprites, &sky, rain, Some(&look));
        assert!(
            drawn[4..].iter().all(|v| v.color == abgr),
            "{argb:08X} under rain {rain}: {:08X}",
            drawn[4].color
        );
        // The sun keeps the plain body colour.
        assert!(drawn[..4].iter().all(|v| v.color == body_color(rain)));
    }
}

#[test]
fn a_look_picks_the_phase_or_a_mod_sprite_with_reversed_uvs_at_the_low_tier() {
    let sprites = test_sprites();
    let sky = sky_at(0);
    // Phase 2 is the third quarter, 3 the waning crescent (vanilla's `MoonPhase` order).
    for (phase, name) in [
        (2, "environment/celestial/moon/third_quarter"),
        (3, "environment/celestial/moon/waning_crescent"),
    ] {
        let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&untouched(phase)));
        assert_eq!(uvs(&drawn[4..]), moon_uv(&sprites[name]), "phase {phase}");
    }
    let look = MoonLook {
        sprite: Some(BLOOD_MOON.to_owned()),
        ..untouched(4)
    };
    let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&look));
    assert_eq!(uvs(&drawn[4..]), moon_uv(&sprites[BLOOD_MOON]));
    assert_corners(&drawn[4..], sky.moon_angle, MOON_SIZE);
    let low = 2 | u32::from(horizon_client::mesher::LOW) << 16;
    let very_bright = 2 | u32::from(horizon_client::mesher::VERY_BRIGHT) << 16;
    assert!(drawn[4..].iter().all(|v| v.layer == low));
    assert!(drawn[..4].iter().all(|v| v.layer == very_bright));
}

#[test]
fn values_that_cannot_be_drawn_fall_back() {
    let sprites = test_sprites();
    let sky = sky_at(0);
    for size in [f32::NAN, 0.0, -0.0, -1.0, f32::INFINITY, f32::NEG_INFINITY] {
        let look = MoonLook {
            size,
            ..untouched(0)
        };
        let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&look));
        assert_corners(&drawn[4..], sky.moon_angle, MOON_SIZE);
    }
    // Phase 13 wraps to 5, the waxing crescent.
    let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&untouched(13)));
    assert_eq!(
        uvs(&drawn[4..]),
        moon_uv(&sprites["environment/celestial/moon/waxing_crescent"])
    );
    // A sprite the atlas lacks draws the phase's.
    let missing = MoonLook {
        sprite: Some("magic:gui/missing".to_owned()),
        ..untouched(6)
    };
    let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&missing));
    assert_eq!(uvs(&drawn[4..]), moon_uv(&sprites[MOON_PHASES[6]]));
    // Without the phase's either, no moon is drawn, as vanilla without its sprite.
    let mut bare = test_sprites();
    bare.remove(MOON_PHASES[6]);
    assert_eq!(celestial_bodies(&bare, &sky, 0.0, Some(&missing)).len(), 4);
}

/// A size past 200 draws the largest moon, 200; up to it the moon is drawn as asked.
#[test]
fn a_size_past_two_hundred_draws_two_hundred() {
    let sprites = test_sprites();
    let sky = sky_at(0);
    for (size, drawn_size) in [
        (150.0, 150.0),
        (200.0, 200.0),
        (200.5, MAX_MOON_SIZE),
        (f32::MAX, MAX_MOON_SIZE),
    ] {
        let look = MoonLook {
            size,
            ..untouched(0)
        };
        let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&look));
        assert_corners(&drawn[4..], sky.moon_angle, drawn_size);
    }
}

#[test]
fn extreme_looks_and_rain_draw_without_a_panic() {
    let sprites = test_sprites();
    let sky = sky_at(7);
    for rain in [
        f32::NAN,
        f32::NEG_INFINITY,
        -1.0,
        0.0,
        0.5,
        2.0,
        f32::INFINITY,
    ] {
        let body_alpha = body_color(rain).to_le_bytes()[3];
        for a in 0..=u8::MAX {
            let look = MoonLook {
                argb: u32::from_be_bytes([a, 0x99, 0, 0]),
                ..untouched(u32::MAX)
            };
            let drawn = celestial_bodies(&sprites, &sky, rain, Some(&look));
            assert_eq!(drawn.len(), 8);
            let abgr = u32::from_le_bytes([0x99, 0, 0, mul_255(body_alpha, a)]);
            assert!(drawn[4..].iter().all(|v| v.color == abgr), "alpha {a}");
        }
    }
    for size in [f32::MAX, f32::MIN_POSITIVE, f32::INFINITY, f32::NAN] {
        for phase in [u32::MAX, 8, 13] {
            let look = MoonLook {
                size,
                ..untouched(phase)
            };
            assert_eq!(celestial_bodies(&sprites, &sky, 0.0, Some(&look)).len(), 8);
        }
    }
    // The largest phase wraps to 7.
    let drawn = celestial_bodies(&sprites, &sky, 0.0, Some(&untouched(u32::MAX)));
    assert_eq!(uvs(&drawn[4..]), moon_uv(&sprites[MOON_PHASES[7]]));
}

/// A super blood moon: twice the size it is asked with, red, a red sky light, and the phase
/// four days on.
struct SuperBloodMoon;
#[mod_api::__subscriptions]
impl mod_api::Hooks for SuperBloodMoon {
    fn moon_appearance(
        &self,
        _: &dyn mod_api::ClientHost,
        event: &mut mod_api::MoonAppearanceEvent<'_>,
    ) {
        event.phase = event.phase.wrapping_add(4);
        event.size *= 2.0;
        event.argb &= 0xFF99_0000;
        event.sky_light_argb &= 0xFF99_0000;
    }
}

/// A listening client mod's size, tint and sky light reach the frame's moon and sky, from the
/// hook's defaults; without a listener nothing is asked and the sky stays to the bit.
#[test]
#[ignore = "daily"]
fn a_client_mods_moon_and_sky_light_reach_the_frame() {
    use crate::game::native_entity_refs::tests::with_client_game;
    use mod_platform::testing::with_mods;
    let night = || Sky {
        sky_light_color: [0.5, 0.6, 0.7],
        ..sky_at(2)
    };
    let none: mod_api::Mods = Vec::<mod_api::ModEntry>::new().into();
    with_mods(none, || {
        with_client_game(|game| {
            let mut sky = night();
            assert_eq!(game.ask_moon_look(&mut sky, 0.5), None);
            assert_eq!(format!("{sky:?}"), format!("{:?}", night()));
        });
    });
    let mods: mod_api::Mods = vec![mod_api::ModEntry::new(
        "super-blood-moon",
        Box::new(SuperBloodMoon),
    )]
    .into();
    with_mods(mods, || {
        with_client_game(|game| {
            game.gui.atlas.sprites.extend(test_sprites());
            let mut sky = night();
            let look = game
                .ask_moon_look(&mut sky, 0.5)
                .expect("a listening mod is asked");
            assert_eq!(
                look,
                MoonLook {
                    phase: 6,
                    size: 40.0,
                    argb: 0xFF99_0000,
                    sprite: None,
                }
            );
            assert_eq!(
                sky.sky_light_color,
                horizon_client::environment::tint_sky_light([0.5, 0.6, 0.7], 0xFF99_0000)
            );
            assert_eq!(sky.sky_light_color[1], 0.0, "green goes out");
            let (bodies, _) = game.celestial_geometry(&sky, 0.0, Some(&look));
            assert_eq!(bodies.len(), 8);
            assert_corners(&bodies[4..], sky.moon_angle, 40.0);
            assert!(bodies[4..].iter().all(|v| v.color == 0xFF00_0099));
            assert_eq!(
                uvs(&bodies[4..]),
                moon_uv(&game.gui.atlas.sprites[MOON_PHASES[6]])
            );
        });
    });
}
