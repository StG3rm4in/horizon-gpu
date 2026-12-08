//! A mod's forced main arm for one player (`PlayerRef::set_main_arm_override`): the arm
//! `Player.getMainArm` answers in place of the one the client's information chose, for example
//! for a player who lost an arm. It travels as the usual `Avatar.DATA_PLAYER_MAIN_HAND` entity
//! data, to the player's own client and to everyone tracking them. A Horizon client is also told
//! on `horizon:main_arm` whether a force holds: its own player follows the force while one does,
//! and its option otherwise, so no echo of an option it has since changed can move its arm.

use super::Hub;
use crate::lan::guest::{ARM_UNSENT, Guest, humanoid_arm};

impl Hub {
    /// Forces the main arm (a `HumanoidArm` id, 1 RIGHT, any other LEFT) of the player `uuid`
    /// whose body is `entity`, or with `None` gives the decision back to their client's option.
    /// The force lives with the connection: kept through respawns, deaths and level changes,
    /// never saved, gone when they reconnect. False, changing nothing, when no player has that
    /// identity. The integrated server's own player is a guest like any other.
    pub fn set_main_arm_override(&mut self, uuid: u128, entity: u32, arm: Option<i32>) -> bool {
        let Some(i) = self.guests.identity_index(uuid, entity) else {
            return false;
        };
        let arm = arm.map(humanoid_arm);
        if self.guests[i].main_arm_override != arm {
            self.guests.update(i, |g| {
                g.main_arm_override = arm;
                // The next sync sends the arm in effect, even across a respawn in between.
                g.sent_main_hand = ARM_UNSENT;
                // A client before its Login hears of it after the Login (`place_new_player`).
                if g.placed || g.held {
                    send_main_arm_force(g);
                }
            });
        }
        true
    }

    /// The main arm in effect for the player `uuid` whose body is `entity`, as a `HumanoidArm` id:
    /// the forced one, else their client's option. None when no player has that identity.
    pub fn main_arm(&self, uuid: u128, entity: u32) -> Option<i32> {
        let i = self.guests.identity_index(uuid, entity)?;
        Some(self.guests[i].main_arm())
    }
}

/// Tells a Horizon client the arm a mod forces on its player, or that none does
/// (`horizon:main_arm`); other clients draw their own player with their option, as vanilla does.
pub(super) fn send_main_arm_force(g: &Guest) {
    if g.is_horizon() {
        let forced = g.main_arm_override.map(|arm| arm != 1);
        g.send(&horizon_protocol::main_arm::packet(forced));
    }
}
