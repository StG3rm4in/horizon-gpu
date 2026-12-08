//! `player_sprint_start` and `PlayerRef::stop_sprinting`: the game's half of a sprint a server mod
//! refuses or ends. The hub holds a start for the ruling; a stop clears the server's sprint.
use super::{Game, native_server::PlayerRead};
use mod_api::PlayerRef;

impl Game<'_> {
    /// The hub holds guest `conn`'s START_SPRINTING: the mods hear `player_sprint_start` with the
    /// guest's state swapped in and nothing of the hub borrowed, then the hub takes the start or
    /// refuses it. A start taken is heard by `player_sprint` as before. A start whose guest has
    /// gone is dropped.
    pub(in crate::game) fn lan_sprint_start(&mut self, conn: u32) {
        let Some((uuid, name)) = self
            .lan
            .as_ref()
            .and_then(|host| host.hub.guest(conn))
            .map(|g| (g.uuid, g.name.clone()))
        else {
            return;
        };
        let mut cancel = false;
        self.as_guest(conn, |game| {
            game.native_player_sprint_start(uuid, &name, &mut cancel);
        });
        let taken = self
            .lan
            .as_mut()
            .is_some_and(|host| host.hub.resolve_sprint_start(conn, !cancel));
        if taken {
            self.as_guest(conn, |game| game.native_player_sprint(uuid, &name, true));
        }
    }

    /// `ServerPlayer.setSprinting(false)` for a mod: the server's sprint flag cleared, the speed
    /// modifier removed, and both sent to the player and the players who see them with the next
    /// sync; the exhaustion and the sprint-attack knockback read the cleared flag. A guest outside
    /// its turn is stopped on its record. The player in place (a hook's own player, the
    /// single-player owner) is stopped on its body as a hit's knockback stops it, and a guest's
    /// record with it; their client is sent its flags even if it never heard the start. False on
    /// a client, for a stale or offline player, or one not sprinting.
    pub(super) fn player_stop_sprinting(&mut self, player: PlayerRef) -> bool {
        if !self.is_logical_server() {
            return false;
        }
        let conn = match self.player_handle_read(player) {
            None => return false,
            Some(PlayerRead::Guest(g)) => Some(g.conn),
            Some(PlayerRead::Acting { .. }) => None,
        };
        if let Some(conn) = conn {
            return self
                .lan
                .as_mut()
                .is_some_and(|host| host.hub.stop_sprinting(conn));
        }
        let Some(body) = self.player.as_mut().filter(|body| body.sprinting) else {
            return false;
        };
        let _ = body.set_sprinting(false);
        if let (Some(conn), Some(host)) = (self.lan_acting, self.lan.as_mut()) {
            host.hub.stop_acting_sprint(conn);
        }
        true
    }
}
