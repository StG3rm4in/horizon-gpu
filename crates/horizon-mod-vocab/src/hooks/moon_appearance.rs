//! The `moon_appearance` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The moon and the sky light this client is about to draw, asked once a frame right after the
    /// frame's sky is sampled, only while a mod listens: `phase` (0 full moon to 7), `size` (20.0,
    /// half the quad's side at distance 100), `argb` (0xFFFFFFFF; times the white body colour,
    /// alpha times the rain fade), `sprite` (None: the phase's `environment/celestial/moon/*`; a
    /// mod's `<ns>:gui/...` or `<ns>:entity/...` sprite) and `sky_light_argb` (0xFFFFFFFF;
    /// multiplies the sky light colour the lightmap uses, mixed by its alpha). Only the picture
    /// follows: the world's time, moon phase, light levels and spawns are untouched. An unknown
    /// sprite, a size that isn't finite and positive and a phase over 7 fall back (the phase
    /// wraps); a size over 200 draws 200. Shader packs that draw their own moon ignore it. A
    /// listener must not panic.
    ///
    /// `partial` is the frame's ticks past the last tick and `day_time` the time of day it draws
    /// (`sky_environment`'s, when a mod sets one); `phase` comes in as that day's. Each listener
    /// sees what the ones before it left. Client-side, in a world only (not behind the title
    /// screen); a listener that panics is not isolated. Beyond NeoForge: there is no counterpart
    /// (Enhanced Celestials patches the sky and lightmap renderers with mixins).
    #[notes = r#"## Moon looks and tinted sky light

A client mod draws special nights with `moon_appearance`: a blood moon, a super moon or a harvest
moon as Enhanced Celestials draws them. The mod's server decides when such a night starts and tells
its players with the mod's own payload; each client keeps that state and answers the hook from it
every frame, here blending in over the first minute of the night:

```rust,ignore
/// Set from the mod's own payload: the day time the blood moon started at, i64::MIN for none.
struct Celestials { blood_moon_from: AtomicI64 }

fn moon_appearance(&self, _host: &dyn ClientHost, event: &mut MoonAppearanceEvent<'_>) {
    let from = self.blood_moon_from.load(Ordering::Relaxed);
    if from == i64::MIN {
        return;
    }
    // 0 when the night starts, 1 a minute (1200 ticks) later.
    let t = ((event.day_time - from) as f32 / 1200.0).clamp(0.0, 1.0);
    let mix = |from: f32, to: f32| (from + (to - from) * t).round() as u32;
    // A super blood moon: twice the size, red (0x990000), and a red sky light mixed in by alpha.
    event.size = 20.0 + 20.0 * t;
    event.argb = 0xFF00_0000 | (mix(255.0, 153.0) << 16) | (mix(255.0, 0.0) << 8) | mix(255.0, 0.0);
    event.sky_light_argb = ((t * 255.0).round() as u32) << 24 | 0x0099_0000;
}
```

Only this client's picture changes: the level's time and moon phase, its light levels (and so
spawning and crops) and the server keep theirs, and nothing is sent. The sky light tint changes the
lightmap the world is lit with, so a red tint reddens what the sky lights and leaves torchlight as
it is. Vanilla's moon tinted needs no asset; a mod's own sprite must be in the GUI atlas (under the
mod's `textures/gui/` or `textures/entity/`), else the phase's moon is drawn and the name is logged
once."#]
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false,
        neoforge = "none (Enhanced Celestials patches LevelRenderer.renderSky and LightTexture)"
    )]
    fn moon_appearance(
        partial: f32,
        day_time: i64,
        phase: &mut u32,
        size: &mut f32,
        argb: &mut u32,
        sprite: &mut Option<String>,
        sky_light_argb: &mut u32,
    );
}
