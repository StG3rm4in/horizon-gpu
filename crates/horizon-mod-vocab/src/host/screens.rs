//! Host method declarations; access defaults and game forwarders are generated.
#![allow(unused_variables)]
use crate::*;
/// The client host's methods of the `screens` area, implemented by the game and reached through [`crate::ClientHost`].
#[horizon_mod_api_macros::host_area]
pub trait ScreensClientHost {
    /// The world-preset editor currently open over Create World, or none.
    #[access(ClientSetup)]
    fn preset_editor(&self) -> Option<PresetEditor>;
    /// A copy of the open preset editor's working dimension stems.
    #[access(ClientSetup)]
    fn preset_editor_dimensions(&self) -> Option<Compound>;
    /// Replace the open editor's working dimension stems. Requires an overworld,
    /// valid dimension ids and type/generator declarations. Returns false outside
    /// the editor or for malformed data; Done commits, Cancel discards the copy.
    /// Interior screen state permits use from the read-only screen input hooks.
    #[access(ClientSetup)]
    fn set_preset_editor_dimensions(&self, dimensions: Compound) -> bool;
    /// Side: client.
    /// The block of the mod screen that is open (`screen`), as the
    /// server named it when the block opened its menu type; None when no mod
    /// screen is open. 401.
    #[access(ClientSetup)]
    fn screen_pos(&self) -> Option<[i32; 3]>;
    /// Side: client.
    /// What the block's mod wrote for the mod screen that is open
    /// (`menu_extra_data` on the server), empty when it wrote nothing;
    /// None when no mod screen is open. The same for a menu `PlayerRef::open_mod_menu`
    /// opened with its `extra`. A copy, so native and wasm read it alike. @API:menu_extra_data@.
    #[access(ClientSetup)]
    fn screen_extra_data(&self) -> Option<Vec<u8>>;
    /// What started this level load, while `screen` is its selected registered
    /// transition screen. None outside the load or for a different screen.
    #[access(ClientSetup)]
    fn dimension_transition_cause(&self, screen: &str) -> Option<DimensionTransitionCause>;
    /// Side: client.
    /// Where the open screen draws outside its `rect`, and where mods draw
    /// over it: the recipe book's panel, the creative tab rows, the active
    /// effects beside the inventory, then the screen's extra areas
    /// (`screen_extra_areas`: the slots mods added to the survival inventory,
    /// then whatever `screen_exclusion_areas` adds). Each is
    /// `[x, y, width, height]` in GUI pixels; an empty or non-finite one is
    /// dropped. A mod that lays out its own panels (a recipe viewer) keeps
    /// them clear of these. Client-side; empty with no screen up.
    #[access(ClientSetup)]
    fn screen_exclusion(&self) -> Vec<[f32; 4]>;
    /// Side: client.
    /// Where mods draw beside or over the open screen's `rect`, without the
    /// game's own panels: its GUI extra areas (JEI's
    /// `IGuiContainerHandler.getGuiExtraAreas`). First the slots a mod added
    /// to the survival inventory, as the game shows them
    /// (`set_inventory_slot_layout`): each slot's 18 x 18 frame, then the
    /// mod's panel around it. Then whatever `screen_exclusion_areas` adds.
    /// Each is `[x, y, width, height]` in GUI pixels; an empty or non-finite
    /// one is dropped. It never lays the effects out, so a mod may read it in
    /// `screen_render_inventory_mob_effects`: a recipe viewer that moves the
    /// effects left of the window keeps them clear of a panel attached there.
    /// Client-side; empty with no screen up.
    #[access(ClientSetup)]
    fn screen_extra_areas(&self) -> Vec<[f32; 4]>;
    /// Side: client.
    /// The id of the item in the slot under the pointer on the open container screen
    /// (`AbstractContainerScreen.getHoveredSlot().getItem()`), None over no slot or an empty one.
    #[access(ClientSetup)]
    fn screen_hovered_item(&self) -> Option<ItemKey>;
    /// Side: client.
    /// Requests vanilla's menu background blur for this frame, with a per-frame guard
    /// so blur is applied at most once per frame. Returns true if blur was newly
    /// requested this frame, or false if it was already applied/requested this frame.
    /// API @API:screen_transparent_background@.
    #[access(ClientSetup)]
    fn apply_screen_blur(&self) -> bool;
    /// Side: client.
    /// The user's configured menu background blur radius (`menuBackgroundBlurriness` in options.txt,
    /// usually 0.0 to 10.0; default 5.0). 0.0 means blur is turned off. API @API:screen_transparent_background@.
    #[access(ClientSetup)]
    fn menu_blur_radius(&self) -> f32;
    /// Side: client.
    /// Opens a screen of mod `mod_id`'s own over the world: the screen hooks
    /// fire over it as over any other, so the mod draws it in
    /// `screen_render_post` and takes its clicks, scroll, keys and
    /// typing there; the mouse is freed, and Escape closes it. Every mod's own
    /// screen has the `ScreenView.id` `mod`, so a mod's screen hooks
    /// check `native_mod_screen()` is its own before drawing. It doesn't pause
    /// a single-player game (as the inventory doesn't). True when it is open:
    /// false while another screen is (or another mod's), over the title
    /// screen, a book, a sign editor, a dialog or a prompt, while the world
    /// loads, and anywhere but the window's own client (the server thread, a
    /// dedicated server). A gamepad can close it (B, Start) but not click on
    /// it: its clicks don't reach the mouse hooks. Opened in `client_tick_post` right after
    /// `close_screen` (a tab switch), it keeps the cursor where it is.
    #[access(WorldOnly)]
    fn mod_screen_open(&mut self, mod_id: &str) -> bool;
    /// Side: client.
    /// Closes mod `mod_id`'s own screen, if it is open.
    #[access(WorldOnly)]
    fn mod_screen_close(&mut self, mod_id: &str);
    /// Side: client.
    /// Closes the open screen as its Escape key does: a container screen
    /// closes as the player's container close (`ServerboundContainerClosePacket`
    /// with the menu's id, then the client menu closed), a pause menu closes
    /// to the game, and another screen runs its own close. The sign editor
    /// sends its sign update (`ServerboundSignUpdatePacket`), as Escape does.
    /// The screen hooks fire as for Escape. The death screen does not close
    /// this way. False when no screen is open (or, outside a world, when it
    /// cannot act). A switch made in `client_tick_post` (this close, then `open_inventory` or
    /// `mod_screen_open` in the same hook) keeps the cursor where it is: the pointer is not
    /// grabbed in between. With nothing opened after, the grab comes once the hooks are done.
    #[access(WorldOnly)]
    fn close_screen(&mut self) -> bool;
    /// Queues the primary window's normal Quit Game action after the current
    /// hook dispatch. The game follows its usual shutdown path, including
    /// saving and stopping an integrated server when one is open.
    /// Returns true when the request is queued. Returns false for a headless
    /// client, a splitscreen guest, a server, a load phase without client
    /// services, or a quit already queued or in progress.
    ///
    /// Not on wasm: process-wide quit is a native client action.
    #[access(ClientSetup)]
    #[default_on_unavailable]
    fn request_client_quit(&self) -> bool;
    /// Side: client.
    /// Opens the player's inventory as the inventory key does: locally, with
    /// no packet (the player menu is always open on the server). Riding a
    /// vehicle with its own inventory sends the open-inventory player command
    /// (`ServerboundPlayerCommandPacket`), as the key does. False with a
    /// screen already open, for a spectator, in a portal transition, or with
    /// no world.
    #[access(WorldOnly)]
    fn open_inventory(&mut self) -> bool;
    /// Side: client.
    /// Shows the survival inventory's slot `key` a mod added (`Registrar::inventory_slot`) with
    /// the top left of its 16 x 16 box at `at`, from the inventory panel's top left corner
    /// (`ScreenView::rect` of the inventory), or hides it (None): a hidden slot is neither drawn,
    /// hovered nor clicked. `panel`, `[x, y, width, height]` from the same corner, is the mod's own
    /// panel around its slots, which it draws itself: a click there is inside the window, so it
    /// never throws the stack carried. Kept until set again: set it each frame the panel is drawn
    /// (`screen_render_background`). False, and nothing kept, for a key no slot of this game has
    /// (a server whose slots are not the client's) or non-finite numbers. Interior screen state, so
    /// the shared host of the screen hooks may set it.
    #[access(ClientSetup)]
    fn set_inventory_slot_layout(
        &self,
        key: &str,
        at: Option<[f32; 2]>,
        panel: Option<[f32; 4]>,
    ) -> bool;
    /// Side: client.
    /// Whether the open screen's vanilla recipe book (the survival inventory's, a crafting
    /// table's, a furnace's) is open; None for a screen with none.
    #[access(ClientSetup)]
    fn recipe_book_open(&self) -> Option<bool>;
    /// Side: client.
    /// Opens or folds the open screen's vanilla recipe book as its button does: the menu moves
    /// beside it and the setting is sent to the server. False for a screen with none, or a book
    /// already so.
    #[access(WorldOnly)]
    fn set_recipe_book_open(&mut self, open: bool) -> bool;
    /// Side: client.
    /// The sign the sign editor is on, its block position and side; None when
    /// no sign editor is open or outside a world.
    #[access(ClientSetup)]
    fn sign_editor(&self) -> Option<SignEditView>;
    /// Side: client.
    /// The mod whose own screen is open, if one is (Escape, or another screen
    /// replacing it, closes it).
    #[access(ClientSetup)]
    fn mod_screen(&self) -> Option<&str>;
    /// Side: client.
    /// The open menu's title (the block's name, or the one it was given),
    /// as plain text.
    #[access(ClientSetup)]
    fn screen_title(&self) -> Option<String>;
    /// Side: client.
    /// The last window focus state reported by the window system.
    #[access(ClientSetup)]
    fn window_focused(&self) -> bool;
    /// Side: client.
    /// The same screen identifier provided to screen hooks.
    #[access(ClientSetup)]
    fn observed_screen_id(&self) -> Option<ScreenId>;
    /// Side: client.
    /// Whether a specific key is currently held down.
    /// `key` is the vanilla physical key name (`key.keyboard.left.shift`, for example).
    /// Unknown names are not down. Modifier combinations use `ClientHost::modifiers`.
    #[access(ClientSetup)]
    fn is_key_down(&self, key: &str) -> bool;
    /// Side: client.
    /// Takes a screenshot as the screenshot key (F2) does (`Screenshot.grab`): the
    /// next frame is read back at the size F2 saves (the game's resolution times the
    /// screenshot quality), the `screenshot` hook runs on it as for F2, so every mod's
    /// screenshot listener sees it, and it is written to the player's `screenshots`
    /// folder under vanilla's file name, with F2's chat line. `Ok` means queued: the
    /// files are written, or the hook cancels them, after the next frame. Unlike F2's,
    /// its files never replace one: each is written to a temporary file and published
    /// only under a name no file has (a name the hook picked that exists keeps the
    /// existing file and reports failure), a failed write leaves no partial file, and
    /// a name the hook picked may create at most one new folder (a deeper one reports
    /// failure). One screenshot runs at a time, and all mods together may write 4 GiB
    /// of screenshots per game session, each counted at its uncompressed size after the
    /// hook (4 bytes a pixel, 6 more for an HDR copy) and at least 1 MiB: about 500 at
    /// 1920 by 1080, and never more than 4096. A capture that would pass the budget is
    /// not written and reports failure. Refused with nothing
    /// queued, by name, as [`ScreenshotError`] lists: one still in progress, the
    /// session's budget used up, no screenshots folder, or no window here. Native and
    /// wasm alike.
    #[access(ClientSetup)]
    fn request_screenshot(&mut self) -> Result<(), ScreenshotError>;
}
