//! What a landing or a jump sees of the moving body (`living_fall`, `living_jump`).

/// One attribute value of the moving body, modifiers included.
#[derive(Clone, Debug, PartialEq, horizon_mod_api_macros::Wire)]
// exhaustive: the game builds it with a literal; mods read it and build it in tests
pub struct LivingMotionAttribute {
    /// The attribute's id (`minecraft:gravity`, `mymod:bounce`).
    pub id: String,
    /// Its value as the body's attribute store computes it.
    pub value: f64,
}

/// The moving body as `living_fall` and `living_jump` see it, read in the tick's own motion
/// when the hook fires: for a landing before the landing's own velocity writes (collision
/// restitution, `Block.updateEntityAfterFallOn`), for a jump after the jump wrote its velocity.
/// Call-scoped: it is a copy, and writing to it changes nothing.
#[derive(Clone, Debug, Default, PartialEq, horizon_mod_api_macros::Wire)]
// exhaustive: the game builds it with a literal; mods read it and build it in tests
pub struct LivingMotionState {
    /// `getDeltaMovement`. On the server's copy of a client-moved player (`client_moved`) it is
    /// the copy's own, not the movement the client made.
    pub velocity: [f64; 3],
    /// `onGround`, as the body's last move left it.
    pub on_ground: bool,
    /// `verticalCollision`: the last move was stopped vertically, up or down.
    pub vertical_collision: bool,
    /// `verticalCollisionBelow`: the last move was stopped going down.
    pub vertical_collision_below: bool,
    /// `isSuppressingBounce`: a crouching player (the sneaking its client reported, on a
    /// client-moved copy); never a mob.
    pub suppressing_bounce: bool,
    /// `fallDistance` when the hook fires (before a landing resets it).
    pub fall_distance: f64,
    /// `minecraft:gravity`'s value.
    pub gravity: f64,
    /// `minecraft:step_height`'s value.
    pub step_height: f64,
    /// The body is the server's copy of a player its own client moves (vanilla's
    /// `ServerPlayer` in `handleMovePlayer`): a velocity answer applies at once and reaches
    /// the client as a motion packet.
    pub client_moved: bool,
    /// The values of the body's attributes: a player's attribute instances, modded ones
    /// included; a mob's movement attributes (gravity, step height, safe fall distance, fall
    /// damage multiplier, jump strength, movement speed).
    pub attributes: Vec<LivingMotionAttribute>,
}

impl LivingMotionState {
    /// The value of attribute `id` (`minecraft:gravity`, `mymod:bounce`) on the moving body;
    /// None for an attribute the body does not have.
    pub fn attribute_value(&self, id: &str) -> Option<f64> {
        self.attributes
            .iter()
            .find(|attribute| attribute.id == id)
            .map(|attribute| attribute.value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attribute_value_reads_the_listed_values_only() {
        let state = LivingMotionState {
            attributes: vec![
                LivingMotionAttribute {
                    id: "minecraft:gravity".into(),
                    value: 0.08,
                },
                LivingMotionAttribute {
                    id: "tconstruct:generic.bouncy".into(),
                    value: 1.0,
                },
            ],
            ..LivingMotionState::default()
        };
        assert_eq!(state.attribute_value("minecraft:gravity"), Some(0.08));
        assert_eq!(
            state.attribute_value("tconstruct:generic.bouncy"),
            Some(1.0)
        );
        assert_eq!(state.attribute_value("minecraft:step_height"), None);
    }
}
