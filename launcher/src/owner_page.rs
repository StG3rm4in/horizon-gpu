//! The sign-in gate in the window: the screen that asks a player who can't play yet to sign in.
//! This launcher plays Noelcraft with an Ely.by account, so the gate is Ely.by's: its form opens
//! on it, where the player clicked. A Microsoft account that owns Minecraft: Java Edition stays a
//! second way in (`horizon_launcher::account::launch`), its sign-in running on the gate too, code
//! and all, when this build has a Microsoft client ID.
use super::*;

/// What decides whether the gate covers the window ([`Launcher::asking_owner`]).
#[derive(Clone, Copy, Default)]
struct Gate {
    /// The developer's offline mode: nothing is asked.
    offline: bool,
    /// Play was refused (a Horizon instance without an owner, an Ely.by session gone), or a
    /// sign-in was asked for (Play signed out, the top bar's "Se connecter").
    asked: bool,
    /// The stored Ely.by account has been read once.
    ely_known: bool,
    /// An Ely.by account is stored.
    ely_stored: bool,
    /// Whether a Microsoft account here owns the game (None while the keychain is read).
    microsoft_owner: Option<bool>,
    /// "Not now" was pressed in this run.
    dismissed: bool,
}

/// Whether the gate covers the window: whenever a sign-in was asked for, else at start for a
/// player with no account at all (no Ely.by account stored, no Microsoft owner), until "Not
/// now". A stored Ely.by account plays: no gate for it until Play is refused.
fn gate_shown(gate: Gate) -> bool {
    !gate.offline
        && (gate.asked
            || (gate.ely_known
                && !gate.ely_stored
                && gate.microsoft_owner == Some(false)
                && !gate.dismissed))
}

impl Launcher {
    /// Whether the gate covers the window ([`gate_shown`]). The data question comes first.
    pub(crate) fn asking_owner(&self) -> bool {
        let gate = Gate {
            offline: horizon_launcher::developer_offline::selected(),
            asked: self.owner_screen_open || self.ely_ui.offer_reconnect,
            ely_known: self.ely_ui.status_known,
            ely_stored: self.ely_ui.profile_name().is_some(),
            microsoft_owner: self.owner,
            dismissed: self.owner_gate_dismissed,
        };
        (gate_shown(gate) || sign_in_preview()) && !self.asking_consent() && self.opening.is_none()
    }

    /// Opens the screen and starts the sign-in on it; a sign-in already under way (its code on
    /// screen, or Microsoft still answering) is shown as it is, not started over.
    pub(crate) fn sign_in_to_play(&mut self) {
        self.owner_screen_open = true;
        let under_way = self.sign_in.is_some()
            && !matches!(self.sign_in_state, None | Some(SignInState::Done(_)));
        if !under_way {
            self.start_sign_in();
        }
    }

    /// Closes it for this run; it comes back with the next refused Play or sign-in asked for.
    fn close_owner_screen(&mut self) {
        self.cancel_sign_in();
        self.owner_screen_open = false;
        self.owner_gate_dismissed = true;
        self.ely_ui.offer_reconnect = false;
        self.ely_ui.close_form();
        if !self.settings.owner_notice_seen {
            self.settings.owner_notice_seen = true;
            self.save_settings();
        }
    }

    pub(crate) fn owner_screen(&mut self, cx: &mut Context<Self>) -> Stateful<Div> {
        let t = self.theme;
        let n = t.night;
        let configured = account::client_id().is_some();
        // Ely.by first: its form, or the button that opens it here.
        let ely_zone = self.ely_gate_zone(cx);
        // The screenshot preview shows a code without asking Microsoft for one.
        let state = match &self.sign_in_state {
            _ if sign_in_preview() => Shown::Code("https://www.microsoft.com/link", "K7Q-4MXR"),
            // The published build's case, not an error: Ely.by is the way in.
            _ if !configured => Shown::Note(tr(account::NOT_CONFIGURED)),
            Some(SignInState::Starting) => Shown::Starting("Asking Microsoft…"),
            Some(SignInState::Working(phase)) => Shown::Starting(phase.label()),
            Some(SignInState::Code(code)) => Shown::Code(&code.verification_uri, &code.user_code),
            Some(SignInState::Done(Err(e))) => Shown::Error(e),
            Some(SignInState::Done(Ok(_))) | None => Shown::Idle,
        };
        if crate::glass_ui::on() {
            return self.glass_owner_screen(state, configured, ely_zone, cx);
        }
        let line = |s: &str, color: u32| {
            shell::text(theme::night::UI, shell::c(color))
                .relative()
                .child(tr(s).to_string())
        };
        let mut body = div()
            .relative()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(
                shell::text(theme::night::CAPTION, shell::c(n.muted))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(tr("Compte Ely.by").to_string()),
            )
            .child(
                shell::text(theme::night::TITLE, shell::c(n.ink))
                    .mb(px(4.))
                    .child(tr(gate_title(self.ely_ui.offer_reconnect)).to_string()),
            )
            .child(line(GATE_BODY, n.ink_soft))
            .child(ely_zone)
            .when(configured, |body| body.child(line(MOJANG_NOTE, n.muted)));
        let raised = || {
            div()
                .relative()
                .mt(px(10.))
                .p(px(18.))
                .rounded(px(theme::night::RADIUS_CONTROL))
                .bg(plate::alpha(n.card_hi, n.card_hi_alpha))
                .border_1()
                .border_color(plate::alpha(n.stroke, n.stroke_alpha))
        };
        body = match state {
            Shown::Code(uri, user_code) => {
                let copy = user_code.to_string();
                let (private_uri, link_uri, other_uri) =
                    (uri.to_string(), uri.to_string(), uri.to_string());
                body.child(
                    raised()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    shell::text(theme::night::CAPTION, shell::c(n.ink_soft)).child(
                                        trf(
                                            "Open {link} in your browser and enter this code:",
                                            // The page as the player would type it.
                                            &[("link", short_link(uri))],
                                        ),
                                    ),
                                )
                                .child(
                                    div()
                                        .font_family(theme::MONO)
                                        .font_weight(FontWeight::BOLD)
                                        .text_size(px(30.))
                                        .line_height(px(38.))
                                        .text_color(shell::c(n.ink))
                                        .child(user_code.to_string()),
                                ),
                        )
                        .child(
                            shell::action("owner-copy", shell::Action::Raised, &t)
                                .child(shell::label(tr("Copy code").to_string()))
                                .on_click(move |_, _, cx| {
                                    copy_to_clipboard(
                                        cx,
                                        gpui::ClipboardItem::new_string(copy.clone()),
                                    )
                                }),
                        ),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(4.))
                        .when(!microsoft::has_private_window(), |col| {
                            col.child(shell::text(theme::night::CAPTION, shell::c(n.muted)).child(
                                tr("Open this link in a private window to pick another account."),
                            ))
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(if microsoft::has_private_window() {
                                    shell::action("owner-private", shell::Action::Quiet, &t)
                                        .child(shell::label(tr("Open in private window")))
                                        .on_click(move |_, _, cx| {
                                            microsoft::open_private(&private_uri, cx)
                                        })
                                } else {
                                    shell::action("owner-copy-link", shell::Action::Quiet, &t)
                                        .child(shell::label(tr("Copy link")))
                                        .on_click(move |_, _, cx| {
                                            copy_to_clipboard(
                                                cx,
                                                gpui::ClipboardItem::new_string(link_uri.clone()),
                                            )
                                        })
                                })
                                .child(
                                    shell::action("owner-other", shell::Action::Quiet, &t)
                                        .child(shell::label(tr(
                                            "Use a different Microsoft account",
                                        )))
                                        .on_click(move |_, _, cx| {
                                            microsoft::use_different_account(&other_uri, cx)
                                        }),
                                ),
                        ),
                )
            }
            Shown::Starting(what) => body.child(raised().child(
                shell::text(theme::night::UI, shell::c(n.ink_soft)).child(tr(what).to_string()),
            )),
            Shown::Error(e) => body.child(
                raised()
                    .child(shell::text(theme::night::UI, shell::c(n.danger)).child(e.to_string())),
            ),
            Shown::Note(note) => body.child(
                shell::text(theme::night::CAPTION, shell::c(n.muted))
                    .relative()
                    .child(note.to_string()),
            ),
            Shown::Idle => body,
        };
        let main = match state {
            Shown::Code(uri, _) => {
                let uri = uri.to_string();
                Some(
                    shell::action("owner-open", shell::Action::Main, &t)
                        .child(shell::label(tr("Open link").to_string()))
                        .on_click(move |_, _, cx| cx.open_url(&uri)),
                )
            }
            Shown::Starting(_) | Shown::Note(_) => None,
            _ => Some(
                microsoft::sign_in_button("owner-sign-in", &t).on_click(cx.listener(
                    |this, _: &ClickEvent, _, cx| {
                        this.sign_in_to_play();
                        cx.notify();
                    },
                )),
            ),
        };
        let waiting = matches!(state, Shown::Code(..)).then(|| {
            shell::text(theme::night::CAPTION, shell::c(n.muted))
                .relative()
                .child(tr("Waiting for Microsoft… the window goes on by itself.").to_string())
        });
        let answers = div()
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .mt(px(14.))
            .children(main)
            .child(
                shell::action("owner-later", shell::Action::Quiet, &t)
                    .child(shell::label(tr("Not now").to_string()))
                    .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                        this.close_owner_screen();
                        cx.notify();
                    })),
            );
        // Opaque: it sits over the page's content, not over the bare sky.
        let card = plate::cut(
            theme::night::PIXEL_CORNER,
            2,
            Some(plate::alpha(n.card, 0.98)),
            Some((plate::alpha(n.stroke, 2. * n.stroke_alpha), 1.)),
        )
        .flex()
        .flex_col()
        .gap(px(8.))
        // A set width: text measured at it wraps where it is drawn.
        .w(px(520.))
        .max_w_full()
        .p(px(32.))
        .child(body)
        .child(answers)
        .children(waiting);
        // The sky stays behind, dimmed: the sheet is over the launcher, not instead of it.
        div()
            .id("owner-gate")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(32.))
            .py(px(24.))
            .bg(plate::alpha(n.page, 0.8))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .occlude()
            .child(card)
    }

    /// The screen in the glass look: a dialog plate over the dimmed, blurred launcher (the
    /// mockup's modals), its Sign in the Account card's white Microsoft button, its code in the
    /// card's inner panel.
    fn glass_owner_screen(
        &self,
        state: Shown,
        configured: bool,
        ely_zone: Div,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        use crate::glass_ui::{self as ui, white};
        use horizon_theme::glass::{ink, radius};
        let t = self.theme;
        let panel = || {
            div()
                .mt(px(20.))
                .p(px(20.))
                .rounded(px(radius::POPOVER))
                .bg(white(0.045))
        };
        let mut card = ui::dialog_plate(radius::MODAL)
            .id("owner-card")
            .occlude()
            .flex()
            .flex_col()
            // A set width: text measured at it wraps where it is drawn.
            .w(px(520.))
            .max_w_full()
            .p(px(32.))
            .child(ui::text(13., FontWeight::MEDIUM, ink::QUIET).child(tr("Compte Ely.by")))
            .child(
                div()
                    .mt(px(8.))
                    .font_family(horizon_theme::glass::DISPLAY_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(28.))
                    .line_height(px(35.))
                    .text_color(white(ink::FULL))
                    .child(tr(gate_title(self.ely_ui.offer_reconnect))),
            )
            .child(
                div()
                    .mt(px(12.))
                    .child(ui::text(14., FontWeight::NORMAL, ink::BODY).child(tr(GATE_BODY))),
            )
            .child(ely_zone)
            .when(configured, |card| {
                card.child(
                    ui::text(13., FontWeight::NORMAL, ink::QUIET)
                        .mt(px(16.))
                        .child(tr(MOJANG_NOTE)),
                )
            });
        card = match state {
            Shown::Code(uri, user_code) => {
                let copy = user_code.to_string();
                let (private_uri, link_uri, other_uri) =
                    (uri.to_string(), uri.to_string(), uri.to_string());
                card.child(
                    panel()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap(px(16.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(ui::text(13., FontWeight::NORMAL, ink::NOTE).child(trf(
                                    "Open {link} in your browser and enter this code:",
                                    &[("link", short_link(uri))],
                                )))
                                .child(
                                    div()
                                        .font_family(theme::MONO)
                                        .font_weight(FontWeight::BOLD)
                                        .text_size(px(30.))
                                        .line_height(px(38.))
                                        .text_color(white(ink::FULL))
                                        .child(user_code.to_string()),
                                ),
                        )
                        .child(ui::quiet("owner-copy", tr("Copy code"), 36., &t).on_click(
                            move |_, _, cx| {
                                copy_to_clipboard(cx, gpui::ClipboardItem::new_string(copy.clone()))
                            },
                        )),
                )
                .child(
                    div()
                        .mt(px(8.))
                        .flex()
                        .flex_col()
                        .items_start()
                        .gap(px(4.))
                        .when(!microsoft::has_private_window(), |col| {
                            col.child(ui::text(13., FontWeight::NORMAL, ink::QUIET).child(tr(
                                "Open this link in a private window to pick another account.",
                            )))
                        })
                        .child(
                            div()
                                .flex()
                                .gap(px(8.))
                                .child(if microsoft::has_private_window() {
                                    ui::quiet(
                                        "owner-private",
                                        tr("Open in private window"),
                                        32.,
                                        &t,
                                    )
                                    .on_click(
                                        move |_, _, cx| microsoft::open_private(&private_uri, cx),
                                    )
                                } else {
                                    ui::quiet("owner-copy-link", tr("Copy link"), 32., &t).on_click(
                                        move |_, _, cx| {
                                            copy_to_clipboard(
                                                cx,
                                                gpui::ClipboardItem::new_string(link_uri.clone()),
                                            )
                                        },
                                    )
                                })
                                .child(
                                    ui::quiet(
                                        "owner-other",
                                        tr("Use a different Microsoft account"),
                                        32.,
                                        &t,
                                    )
                                    .on_click(
                                        move |_, _, cx| {
                                            microsoft::use_different_account(&other_uri, cx)
                                        },
                                    ),
                                ),
                        ),
                )
            }
            Shown::Starting(what) => card
                .child(panel().child(ui::text(14., FontWeight::NORMAL, ink::BODY).child(tr(what)))),
            Shown::Error(e) => card.child(
                panel().child(
                    ui::text(14., FontWeight::NORMAL, ink::FULL)
                        .text_color(ui::color(horizon_theme::glass::DANGER))
                        .child(e.to_string()),
                ),
            ),
            Shown::Note(note) => card.child(
                ui::text(13., FontWeight::NORMAL, ink::QUIET)
                    .mt(px(16.))
                    .child(note.to_string()),
            ),
            Shown::Idle => card,
        };
        let main: Option<AnyElement> = match state {
            Shown::Code(uri, _) => {
                let uri = uri.to_string();
                Some(
                    ui::button(
                        "owner-open".into(),
                        tr("Open link").into(),
                        Kind::Primary,
                        &t,
                    )
                    .h(px(44.))
                    .px(px(24.))
                    .on_click(move |_, _, cx| cx.open_url(&uri))
                    .into_any_element(),
                )
            }
            Shown::Starting(_) | Shown::Note(_) => None,
            _ => Some(
                keyboard(
                    div()
                        .id("owner-sign-in")
                        .flex()
                        .items_center()
                        .justify_center()
                        .gap(px(10.))
                        .h(px(44.))
                        .px(px(20.))
                        .rounded(px(radius::ROW))
                        .bg(gpui::white())
                        .cursor_pointer()
                        .hover(|s| s.opacity(0.9))
                        .font_family(horizon_theme::glass::FONT)
                        .text_size(px(15.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(gpui::rgb(horizon_theme::glass::ON_LIGHT))
                        .child(microsoft::logo(18.))
                        .child(tr("Sign in with Microsoft")),
                    &t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.sign_in_to_play();
                    cx.notify();
                }))
                .into_any_element(),
            ),
        };
        let later = ui::button("owner-later".into(), tr("Not now").into(), Kind::Ghost, &t)
            .h(px(44.))
            .px(px(20.))
            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                this.close_owner_screen();
                cx.notify();
            }));
        card = card.child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .mt(px(24.))
                .children(main)
                .child(later),
        );
        if matches!(state, Shown::Code(..)) {
            card = card.child(
                ui::text(13., FontWeight::NORMAL, ink::QUIET)
                    .mt(px(12.))
                    .child(tr("Waiting for Microsoft… the window goes on by itself.")),
            );
        }
        div()
            .id("owner-gate")
            .absolute()
            .top_0()
            .left_0()
            .size_full()
            .flex()
            .items_center()
            .justify_center()
            .p(px(24.))
            .on_scroll(|_, _, cx| cx.stop_propagation())
            .occlude()
            .child(ui::scrim_backdrop())
            .child(
                div()
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .bg(ui::scrim()),
            )
            .child(card)
    }
}

/// The gate's title: what to do.
fn gate_title(reconnect: bool) -> &'static str {
    match reconnect {
        true => "Reconnectez-vous pour jouer",
        false => "Connectez-vous pour jouer à Noelcraft",
    }
}

/// The gate's body: an Ely.by account is all it takes (the glass Account page says it too).
pub(super) const GATE_BODY: &str =
    "Un compte Ely.by suffit : Jouer prépare Minecraft 26.3 puis lance Noelcraft.";

/// The note beside the Microsoft way in, where this build has one.
const MOJANG_NOTE: &str =
    "No Minecraft install needed: Horizon downloads it from Mojang for your account.";

/// What the sheet shows of the Microsoft sign-in.
#[derive(Clone, Copy)]
enum Shown<'a> {
    Idle,
    /// Why there is no Microsoft way in, said quietly: the published build has none.
    Note(&'a str),
    /// What the sign-in is doing.
    Starting(&'static str),
    /// The page and the code to enter there.
    Code(&'a str, &'a str),
    Error(&'a str),
}

/// `HORIZON_LAUNCHER_PAGE=sign-in` opens the sheet with a made-up code, for screenshots: nothing
/// asks Microsoft, and the gate itself is as it was (no account, no Play).
pub(super) fn sign_in_preview() -> bool {
    static PREVIEW: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *PREVIEW.get_or_init(|| std::env::var("HORIZON_LAUNCHER_PAGE").as_deref() == Ok("sign-in"))
}

/// `https://www.microsoft.com/link` as `microsoft.com/link`.
fn short_link(uri: &str) -> &str {
    let uri = uri
        .trim_start_matches("https://")
        .trim_start_matches("http://");
    uri.strip_prefix("www.").unwrap_or(uri)
}

#[cfg(test)]
mod tests {
    use super::{gate_shown, Gate};

    /// A player whose Ely.by account is stored plays: no gate until Play is refused, whatever
    /// the Microsoft side says. A player with no account at all gets it at start, once the
    /// accounts are read, until "Not now"; the developer's offline mode never.
    #[test]
    fn the_gate_asks_only_who_cannot_play() {
        let stored = Gate {
            ely_known: true,
            ely_stored: true,
            microsoft_owner: Some(false),
            ..Gate::default()
        };
        assert!(!gate_shown(stored));
        assert!(gate_shown(Gate {
            asked: true,
            ..stored
        }));

        let nobody = Gate {
            ely_stored: false,
            ..stored
        };
        assert!(gate_shown(nobody));
        assert!(!gate_shown(Gate {
            dismissed: true,
            ..nobody
        }));
        assert!(!gate_shown(Gate {
            ely_known: false,
            ..nobody
        }));
        assert!(!gate_shown(Gate {
            microsoft_owner: None,
            ..nobody
        }));
        assert!(!gate_shown(Gate {
            microsoft_owner: Some(true),
            ..nobody
        }));
        assert!(!gate_shown(Gate {
            offline: true,
            asked: true,
            ..nobody
        }));
    }

    #[test]
    fn links_are_shown_as_typed() {
        assert_eq!(
            super::short_link("https://www.microsoft.com/link"),
            "microsoft.com/link"
        );
        assert_eq!(
            super::short_link("https://login.live.com/oauth20_remoteconnect.srf"),
            "login.live.com/oauth20_remoteconnect.srf"
        );
    }
}
