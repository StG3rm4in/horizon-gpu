//! The `sky_environment` hook: declarations the mod API generator reads (see `hooks/mod.rs`).

pub trait Hooks {
    /// The time of day and the rain and thunder levels this client draws the world with, `partial`
    /// ticks past the last tick: `day_time` comes in as the level's (`Level.getDayTime`, or PvP &
    /// HUD's view time), `rain` and `thunder` as its levels in 0..=1 (`getRainLevel`,
    /// `getThunderLevel`). Set them to show another time or weather to this player only: noon
    /// while building, clear skies for a recording, night on a daytime server. Only the picture
    /// follows: the sun, moon and stars, the sky's and fog's colour, the sky's light, clouds and
    /// rain or snow. The level's clock, its weather, gameplay (crops, mobs, beds) and the server
    /// keep theirs, and nothing is sent. Rain and thunder count only where the dimension has
    /// weather; values that aren't finite keep the level's, others are clamped to 0..=1. Asked
    /// whenever the frame reads the sky, so it may be asked more than once a frame: answer the
    /// same each time. Client-side, only in a client of a world (single player's included).
    /// Beyond NeoForge: there is no counterpart (Java mods change `ClientLevel` with a mixin).
    ///
    /// `density` and `wind` shape the falling rain and snow, and come in as vanilla's: `density`
    /// 1.0 is vanilla's heaviest fall (times `rain`, as always), and up to 4.0 draws that many
    /// layers of streaks and flakes in every column, the last one as faint as the fraction (2.5:
    /// two whole layers and a half-faint third); less than 1 draws 1 (lower `rain` instead), more
    /// than 4 draws 4. `wind` ([0.0, 0.0]) is where the wind blows to, `[x, z]` (east and south),
    /// its length the strength from 0 (still air) to 1 (a gale): rain and snow lean into it,
    /// level with the camera's eyes and further from them the higher or lower they fall (at 1,
    /// rain 0.4 blocks sideways a block, snow 1.0), and fall faster (at 1, rain 1.5 times, snow
    /// 4 times). A longer wind is shortened to 1; a density or wind with a part that isn't finite
    /// keeps vanilla's; neither counts where the dimension has no weather. Rain splashes and the
    /// rain sound keep vanilla's.
    #[notes = r#"## A blizzard

A seasons mod shows a blizzard in winter: the server already sends the weather (rain and thunder
levels) and the mod's own payload says it is winter. Each client answers `sky_environment` from that
state, thickening and slanting the snow as the storm builds:

```rust,ignore
/// Set from the mod's own payload: whether it is winter here, and the wind's heading in radians.
struct Seasons { winter: AtomicBool, heading_bits: AtomicU32 }

fn sky_environment(&self, _host: &dyn ClientHost, event: &mut SkyEnvironmentEvent) {
    if !self.winter.load(Ordering::Relaxed) || event.thunder <= 0.0 {
        return;
    }
    // A winter thunderstorm is a blizzard: up to 3.5 times the snow, in a strong wind.
    let storm = event.thunder;
    event.density = 1.0 + 2.5 * storm;
    let heading = f32::from_bits(self.heading_bits.load(Ordering::Relaxed));
    let strength = 0.8 * storm;
    event.wind = [heading.cos() * strength, heading.sin() * strength];
}
```

Only this client's picture changes: the level's weather, snow layers, freezing and the server keep
theirs, and nothing is sent. Fog is the visibility: the denser fall does not shorten the view by itself.
Each layer is another quad in every weather column, so 4.0 draws four times vanilla's quads (at the
largest weather radius, 15, at most 3,844 quads, about 1.2 MB of vertices a frame) and four times its
blended overdraw; 1.0 and no wind draw vanilla's quads exactly. Shader packs get the same quads."#]
    #[hook(
        side = "client",
        contract = "listen",
        cancellable = false,
        neoforge = "none (client mods use a mixin on ClientLevel)"
    )]
    fn sky_environment();
}
