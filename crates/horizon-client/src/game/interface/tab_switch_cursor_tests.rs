//! A mod's tabs over the survival inventory switch screens in `client_tick_post`: the inventory
//! closes (`close_screen`), then the inventory or the mod's own screen opens (`open_inventory`,
//! `mod_screen_open`). The pointer is not grabbed between the two, so the cursor stays on the
//! tab the player clicked; closed for good, the screen grabs once the hooks are done, and a
//! close outside the hooks grabs at once, as vanilla's `Gui.setScreen(null)` does.
use crate::game::{Game, Screen};
use std::sync::Arc;

/// Where the player left the cursor over the inventory: on a mod's tab, off the centre.
const AT_TAB: (f32, f32) = (7.0, 5.0);

/// The survival inventory open over the world, the pointer free and the cursor on a tab.
fn inventory_open(game: &mut Game<'_>) {
    game.screen = Screen::Inventory;
    game.native_mod_screen = None;
    game.captured = false;
    game.cursor = AT_TAB;
}

#[test]
#[ignore = "daily"]
fn a_tab_switch_in_client_tick_post_keeps_the_cursor() {
    // Winit permits only one event loop per process, even after it is dropped.
    if crate::game::native_entity_refs::tests::run_fresh_cases(
        "game::tab_switch_cursor_tests::a_tab_switch_in_client_tick_post_keeps_the_cursor",
        "HORIZON_TAB_SWITCH_CURSOR_CHILD",
        &["window"],
    ) {
        return;
    }
    mod_platform::testing::with_mods(Vec::new().into(), || {
        crate::game::native_entity_refs::tests::with_client_game(|game| {
            let mut builder = winit::event_loop::EventLoop::builder();
            #[cfg(target_os = "linux")]
            {
                use winit::platform::x11::EventLoopBuilderExtX11;
                builder.with_x11().with_any_thread(true);
            }
            let event_loop = builder.build().unwrap();
            #[allow(deprecated)]
            let window = Arc::new(
                event_loop
                    .create_window(
                        winit::window::Window::default_attributes()
                            .with_visible(false)
                            .with_inner_size(winit::dpi::PhysicalSize::new(320, 240)),
                    )
                    .unwrap(),
            );
            // Offscreen, the grab stays inside the game (`internal_grab`): nobody's pointer
            // moves, and `captured` and `cursor` still follow every grab and release. A
            // renderer lets a mod's screen open (`mod_screen_open`).
            game.options.offscreen = true;
            game.window = Some(window.clone());
            game.renderer = Some(game.new_renderer(window).unwrap());
            game.title = None;
            game.focused = true;
            game.creative = false;
            game.player = Some(
                horizon_client::motion::PlayerMotion::new(
                    game.motion,
                    horizon_core::geometry::Vec3::ZERO,
                )
                .unwrap(),
            );

            // Outside the hooks, as vanilla: Escape grabs and the cursor goes to the centre.
            inventory_open(game);
            assert!(game.close_screen());
            assert_eq!(game.screen, Screen::Playing);
            assert!(game.captured, "a close outside the hooks grabs the pointer");
            assert_ne!(
                game.cursor, AT_TAB,
                "the grab puts the cursor in the middle"
            );

            // The inventory's own tab: closed, then opened again, in the hooks.
            inventory_open(game);
            game.defer_grabs();
            assert!(game.close_screen());
            assert!(!game.captured, "the close's grab waits for the hooks");
            assert!(game.open_inventory());
            game.land_deferred_grab();
            assert_eq!(game.screen, Screen::Inventory);
            assert!(
                !game.captured,
                "the inventory opened again leaves the pointer free"
            );
            assert_eq!(game.cursor, AT_TAB, "the cursor stays on the tab");

            // A mod's tab: the inventory closed, then the mod's own screen opened, in the hooks.
            inventory_open(game);
            game.defer_grabs();
            assert!(game.close_screen());
            assert!(game.mod_screen_open("tabs"));
            game.land_deferred_grab();
            assert_eq!(game.screen, Screen::Mod);
            assert!(!game.captured, "the mod's screen leaves the pointer free");
            assert_eq!(game.cursor, AT_TAB, "the cursor stays on the tab");

            // Closed in the hooks with nothing opened after: one grab, once the hooks are done.
            inventory_open(game);
            game.defer_grabs();
            assert!(game.close_screen());
            assert!(!game.captured, "nothing is grabbed while the hooks run");
            assert_eq!(game.cursor, AT_TAB);
            game.land_deferred_grab();
            assert_eq!(game.screen, Screen::Playing);
            assert!(game.captured, "the owed grab lands after the hooks");
            assert_ne!(
                game.cursor, AT_TAB,
                "and puts the cursor in the middle, as vanilla's"
            );
            assert!(!game.grab_owed, "nothing is left owed");
        });
    });
}
