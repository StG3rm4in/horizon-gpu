use super::*;

impl Game<'_> {
    /// A server player's client asks to start sprinting and the server's player
    /// is not sprinting yet: heard before the server takes it. Set `cancel` to
    /// refuse it; the player stays not sprinting and their client is sent its
    /// flags and movement speed again. The player's state is swapped in. Once
    /// for each start, on a server.
    pub(in crate::game) fn native_player_sprint_start(
        &mut self,
        player: u128,
        name: &str,
        cancel: &mut bool,
    ) {
        self.fire_player_sprint_start(player, name, cancel);
    }
}
