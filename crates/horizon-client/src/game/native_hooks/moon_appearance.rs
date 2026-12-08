use super::*;

impl Game<'_> {
    /// The moon and the sky light this client is about to draw, `partial` ticks past the last
    /// tick at the frame's `day_time`: a client mod may change the moon's `phase`, `size`, `argb`
    /// tint and `sprite`, and tint the sky light colour with `sky_light_argb`. Asked once a frame
    /// in a world, only while a mod listens (`Game::ask_moon_look`); only the picture follows.
    pub(in crate::game) fn native_moon_appearance(
        &self,
        call: mod_api::__private::MoonAppearanceCall<'_>,
    ) {
        self.fire_moon_appearance(call);
    }
}
