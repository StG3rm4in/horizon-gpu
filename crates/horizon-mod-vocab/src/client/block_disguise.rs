//! The area around the local player where disguised blocks (`block_render_disguise`) show
//! their real state: `ClientRenderClientHost::set_disguise_reveal`.

/// A reveal of disguised blocks around the local player, as Occultism's third eye reveals its
/// covered blocks: every block within `radius` blocks of the player's block on each axis (a
/// cube) meshes and crumbles as its real state. Make one with [`DisguiseReveal::new`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[non_exhaustive]
#[derive(horizon_mod_api_macros::Wire)]
pub struct DisguiseReveal {
    /// The cube's half side in blocks, `1..=16`; the host clamps a value outside it.
    pub radius: u8,
}

impl DisguiseReveal {
    /// `radius` in blocks, clamped to 1..=16.
    pub fn new(radius: u8) -> Self {
        Self {
            radius: radius.clamp(1, 16),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::DisguiseReveal;

    /// 0 becomes 1, 200 becomes 16, and every radius in between is kept.
    #[test]
    fn the_radius_is_clamped_to_one_through_sixteen() {
        assert_eq!(DisguiseReveal::new(0).radius, 1);
        assert_eq!(DisguiseReveal::new(200).radius, 16);
        assert_eq!(DisguiseReveal::new(u8::MAX).radius, 16);
        for radius in 1..=16 {
            assert_eq!(DisguiseReveal::new(radius).radius, radius);
        }
    }
}
