use super::*;

/// The hook points. Each does nothing in Horizon.
impl Game<'_> {
    /// Once a client tick, after the window's tick ran (`ClientTickEvent.Post`).
    pub(in crate::game) fn native_client_tick_post(&mut self) {
        // A grab asked for while the hooks run waits for them (`defer_grabs`): a mod switching
        // screens here (its own tabs over the inventory: `close_screen`, then `open_inventory`
        // or `mod_screen_open`) keeps the cursor where the player left it.
        self.defer_grabs();
        self.fire_client_tick_post();
        self.land_deferred_grab();
    }
}
