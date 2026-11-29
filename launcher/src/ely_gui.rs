//! The desktop form and Play controls for the separate Ely.by credential slot.
use super::*;
use horizon_launcher::account::ely::{self, SignInAttempt, SignInError};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

const STORE_ERROR: &str = "Impossible d’accéder au compte Ely.by dans le coffre du système.";
const SERVER_ERROR: &str = "Adresse du serveur Noelcraft absente ou invalide dans noelcraft.json.";

type Notice = &'static str;

#[derive(Default)]
struct Form {
    open: bool,
    challenge: Option<SignInAttempt>,
    error: Option<Notice>,
}

impl Form {
    fn needs_totp(&self) -> bool {
        self.open && self.challenge.is_some()
    }

    fn refused(&mut self, attempt: Option<SignInAttempt>, error: SignInError) {
        if self.open {
            self.error = Some(sign_in_error(
                &error,
                self.needs_totp() || attempt.is_some(),
            ));
            self.challenge = attempt;
        }
    }
}

fn sign_in_error(error: &SignInError, retry: bool) -> Notice {
    match error {
        SignInError::TotpRequired => tr("Ely.by demande un code à six chiffres. Ressaisissez votre mot de passe et entrez le code."),
        SignInError::InvalidTotp => tr("Entrez un code Ely.by valide à six chiffres."),
        SignInError::Rejected if retry => tr("Mot de passe ou code Ely.by incorrect."),
        SignInError::Rejected => tr("Pseudo, adresse e-mail ou mot de passe Ely.by incorrect."),
        SignInError::Unavailable => tr("Impossible de joindre Ely.by. Réessayez dans un instant."),
        SignInError::CredentialStore(_) => STORE_ERROR,
    }
}

#[derive(Clone, Copy)]
enum Field {
    Name = 0,
    Password = 1,
    Code = 2,
}

impl Field {
    fn label(self) -> &'static str {
        match self {
            Self::Name => tr("Pseudo ou e-mail"),
            Self::Password => tr("Mot de passe"),
            Self::Code => tr("Code à six chiffres"),
        }
    }

    fn masked(self) -> bool {
        !matches!(self, Self::Name)
    }
}

/// The argument the restart after a launcher update carries: play as soon as the window is up.
pub(super) const PLAY_ELY: &str = "--play-ely";

/// Whether this process was started with [`PLAY_ELY`], read once from the arguments before the
/// CLI parser sees them (which would refuse it as an unknown subcommand).
static PLAY_AFTER_START: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Records [`PLAY_ELY`] from the arguments after the program name.
pub(super) fn note_play_flag(args: impl Iterator<Item = std::ffi::OsString>) {
    if args.into_iter().any(|a| a == PLAY_ELY) {
        PLAY_AFTER_START.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

/// Whether this window was started to play (it is not before the first Play).
pub(super) fn started_to_play() -> bool {
    PLAY_AFTER_START.load(std::sync::atomic::Ordering::Relaxed)
}

/// Takes the first Play's exemption from the launcher update, once: the launcher that restarted
/// into this one is already current, but a later Play from the same window is not.
pub(super) fn take_plays_after_start() -> bool {
    PLAY_AFTER_START.swap(false, std::sync::atomic::Ordering::Relaxed)
}

enum PlayResult {
    Done,
    Error(String),
    MissingGame(Option<PathBuf>),
    /// The stored Ely.by session is gone or refused: the panel offers to sign in again.
    SignIn,
    /// A newer launcher replaced this one: restart into it and play from there.
    Restart,
}

enum Answer {
    Status(Result<Option<String>, String>),
    SignedIn(Result<String, SignInError>, Option<SignInAttempt>),
    SignedOut(Result<(), String>),
    Play(PlayResult),
}

pub(super) struct ElyUi {
    form: Form,
    fields: [line_edit::LineEdit; 3],
    focus: [FocusHandle; 3],
    focused: [bool; 3],
    pending: Option<Receiver<Answer>>,
    profile: Option<String>,
    pub(super) selected: bool,
    pub(super) playing: bool,
    account_error: Option<Notice>,
    pub(super) play_error: Option<String>,
    prism: Option<PathBuf>,
    /// Play stopped on the Ely.by session: the panel offers "Se reconnecter".
    offer_reconnect: bool,
    /// "Se reconnecter" signed the stale account out: the form opens once that is done.
    reconnecting: bool,
    /// A launcher update replaced this binary: `Launcher::drain` restarts into it and plays.
    pub(super) restart: bool,
    /// What the update before playing is doing, written by the thread that plays.
    progress: SharedProgress,
    /// The last `progress` the panel drew, so a change redraws it.
    shown: Progress,
    /// A play ended, and it may have installed or removed Noelcraft versions: `Launcher::drain`
    /// reads the installed versions again for the Versions page.
    pub(super) installed_changed: bool,
    /// What Play learned for the Versions page, written by the thread that plays.
    learned: SharedLearned,
    /// The signed catalogue Play read, for `Launcher::drain` to show on the Versions page.
    pub(super) catalogue: Option<Vec<Release>>,
}

impl ElyUi {
    pub(super) fn new(cx: &mut Context<Launcher>) -> Self {
        let mut state = Self {
            form: Form::default(),
            fields: [
                line_edit::LineEdit::new(String::new(), 320, 30),
                line_edit::LineEdit::private(1024, 30),
                line_edit::LineEdit::private(6, 6),
            ],
            focus: std::array::from_fn(|_| cx.focus_handle()),
            focused: [false; 3],
            pending: None,
            profile: None,
            selected: false,
            playing: false,
            account_error: None,
            play_error: None,
            prism: None,
            offer_reconnect: false,
            reconnecting: false,
            restart: false,
            progress: SharedProgress::default(),
            shown: Progress::default(),
            installed_changed: false,
            learned: SharedLearned::default(),
            catalogue: None,
        };
        state.start(|| Answer::Status(ely::status()));
        state
    }

    fn start(&mut self, job: impl FnOnce() -> Answer + Send + 'static) {
        debug_assert!(self.pending.is_none());
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(job());
        });
    }

    pub(super) fn note_focus(&mut self, window: &Window) {
        self.focused = std::array::from_fn(|i| self.focus[i].is_focused(window));
    }

    pub(super) fn profile_name(&self) -> Option<String> {
        self.profile.clone()
    }

    pub(super) fn close_form(&mut self) -> bool {
        let was_open = self.form.open;
        self.form = Form::default();
        for field in &mut self.fields {
            field.set(String::new());
        }
        was_open
    }

    fn submit(&mut self) {
        if self.pending.is_some() || !self.form.open {
            return;
        }
        let username = self.fields[Field::Name as usize].text().trim().to_owned();
        let password = self.fields[Field::Password as usize].take();
        let code = self.fields[Field::Code as usize].take();
        if username.is_empty() || password.is_empty() {
            self.form.error = Some(tr(
                "Entrez votre pseudo ou e-mail et votre mot de passe Ely.by.",
            ));
            return;
        }
        let retry = self.form.needs_totp();
        if retry && (code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit())) {
            self.form.error = Some(tr(
                "Entrez le code Ely.by à six chiffres et ressaisissez votre mot de passe.",
            ));
            return;
        }
        let attempt = self.form.challenge.take();
        self.form.error = None;
        self.start(move || {
            let attempt = match attempt.map_or_else(SignInAttempt::new, Ok) {
                Ok(attempt) => attempt,
                Err(error) => return Answer::SignedIn(Err(error), None),
            };
            let result = attempt.submit(&username, &password, retry.then_some(code.as_str()));
            let challenge = match &result {
                Err(SignInError::TotpRequired) => Some(attempt),
                Err(_) if retry => Some(attempt),
                _ => None,
            };
            Answer::SignedIn(result, challenge)
        });
    }

    /// Takes what finished and the update's progress; true when the window has to redraw.
    pub(super) fn poll(&mut self) -> bool {
        let progress = self
            .progress
            .lock()
            .map(|progress| progress.clone())
            .unwrap_or_default();
        let moved = progress != self.shown;
        self.shown = progress;
        let (catalogue, installed) = self
            .learned
            .lock()
            .map(|mut learned| learned.take())
            .unwrap_or_default();
        let learned = catalogue.is_some() || installed;
        if catalogue.is_some() {
            self.catalogue = catalogue;
        }
        self.installed_changed |= installed;
        self.poll_answer() || moved || learned
    }

    fn poll_answer(&mut self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        let answer = match pending.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        match answer {
            Some(Answer::Status(Ok(profile))) => self.profile = profile,
            Some(Answer::SignedIn(Ok(name), _)) => {
                self.close_form();
                self.account_error = None;
                self.profile = Some(name);
            }
            Some(Answer::SignedIn(Err(error), attempt)) => self.form.refused(attempt, error),
            Some(Answer::SignedOut(Ok(()))) => {
                self.profile = None;
                self.selected = false;
                self.account_error = None;
                // "Se reconnecter": the form opens on Settings, where the window already is.
                if std::mem::take(&mut self.reconnecting) {
                    self.form.open = true;
                }
            }
            Some(Answer::Status(Err(_)) | Answer::SignedOut(Err(_))) => {
                self.account_error = Some(STORE_ERROR);
            }
            Some(Answer::Play(result)) => {
                self.playing = false;
                self.installed_changed = true;
                match result {
                    PlayResult::Done => {}
                    PlayResult::Error(error) => self.play_error = Some(error),
                    PlayResult::MissingGame(prism) => {
                        self.play_error = Some(ely::PlayError::MissingGame.to_string());
                        self.prism = prism;
                    }
                    PlayResult::SignIn => {
                        self.play_error = Some(ely::PlayError::SignIn.to_string());
                        self.offer_reconnect = true;
                    }
                    // A new launcher is in place: the window quits and the new one plays.
                    PlayResult::Restart => self.restart = true,
                }
            }
            None if self.playing => {
                self.playing = false;
                self.installed_changed = true;
                self.play_error = Some(tr("Le lancement de Noelcraft a été interrompu.").into());
            }
            None => self.account_error = Some(tr("L’opération Ely.by a été interrompue.")),
        }
        true
    }
}

fn preset_server(bundle: &Path) -> Result<String, Notice> {
    let text = fs::read_to_string(bundle.join("noelcraft.json")).map_err(|_| SERVER_ERROR)?;
    let config: serde_json::Value = serde_json::from_str(&text).map_err(|_| SERVER_ERROR)?;
    let address = config["server"].as_str().ok_or(SERVER_ERROR)?;
    ely::server_address(address.trim()).map_err(|_| SERVER_ERROR)
}

/// The folder the launcher runs from.
fn launcher_folder() -> Option<PathBuf> {
    env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_owned))
}

/// The folder the launcher runs from when it is an extracted Noelcraft client.
fn launcher_client() -> Option<PathBuf> {
    launcher_folder().filter(|folder| ely::is_client_folder(folder))
}

/// The extracted client the launcher runs from when the game can start from it as it is, which
/// plays when no version is installed yet (offline, or a launcher without the release key).
fn launcher_bundle() -> Option<PathBuf> {
    launcher_client().filter(|folder| ely::leasable_in_place(folder))
}

/// The folder of the Noelcraft version to play: the one Play uses (the last installed or chosen
/// with Use, else the newest), else the extracted client the launcher runs from.
fn play_folder() -> Option<PathBuf> {
    let installed = backend::installed();
    let choice = backend::noelcraft_choice();
    backend::noelcraft_in_use(choice.as_deref(), &installed)
        .map(backend::version_dir)
        .or_else(launcher_bundle)
}

/// What the update before playing is doing, for the Play panel. The thread that plays writes it;
/// the window reads it at each `drain`.
#[derive(Clone, Default, PartialEq)]
pub(super) struct Progress {
    /// The step under way and how far it is, in whole percent.
    step: Option<(&'static str, u8)>,
    /// An update that failed while the build already here plays anyway.
    notice: Option<String>,
}

type SharedProgress = std::sync::Arc<std::sync::Mutex<Progress>>;

/// What Play learned for the Versions page, which the window takes once (`ElyUi::poll`): the
/// signed catalogue it read, which lists a release published since the window read its own, and
/// whether it installed or removed Noelcraft versions.
#[derive(Default)]
pub(super) struct Learned {
    catalogue: Option<Vec<Release>>,
    installed: bool,
}

impl Learned {
    /// What changed since the last time, each change once.
    fn take(&mut self) -> (Option<Vec<Release>>, bool) {
        (self.catalogue.take(), std::mem::take(&mut self.installed))
    }
}

type SharedLearned = std::sync::Arc<std::sync::Mutex<Learned>>;

fn learn(learned: &SharedLearned, change: impl FnOnce(&mut Learned)) {
    if let Ok(mut learned) = learned.lock() {
        change(&mut learned);
    }
}

fn set_step(progress: &SharedProgress, step: Option<(&'static str, f32)>) {
    if let Ok(mut shown) = progress.lock() {
        shown.step = step.map(|(label, done)| (label, (done.clamp(0.0, 1.0) * 100.0) as u8));
    }
}

fn set_notice(progress: &SharedProgress, notice: String) {
    eprintln!("{notice}");
    if let Ok(mut shown) = progress.lock() {
        shown.notice = Some(notice);
    }
}

/// Brings the client and the launcher up to date before playing: the launcher the signed
/// catalogue's newest release publishes, when that is newer than this one, then the release itself
/// when it is newer than the newest one here. Offline, or with no newer release, the build here
/// plays as it is; a failed update leaves it in place and says why beside Play, and only stops
/// the game when nothing is here to play. `Ok(true)` means a new launcher took this one's place:
/// the window restarts into it, and its own code installs the game.
fn bring_up_to_date(progress: &SharedProgress, learned: &SharedLearned) -> Result<bool, String> {
    let installed = backend::installed();
    let newest = backend::newest_noelcraft(&installed);
    let fallback = newest.is_some() || launcher_bundle().is_some();
    let releases = match backend::noelcraft_releases() {
        Ok(releases) => releases,
        Err(error) if fallback => {
            eprintln!("Noelcraft update check: {error}");
            return Ok(false);
        }
        Err(error) => return Err(error),
    };
    learn(learned, |learned| {
        learned.catalogue = Some(releases.clone())
    });
    let Some(release) = releases.iter().find(|r| r.asset.is_some()) else {
        return Ok(false);
    };
    // Not again in the launcher that has just replaced its predecessor: should a release's
    // launcher report another version than the release's, it would hand over forever.
    if !take_plays_after_start() {
        let updated = backend::update_launcher(release, |done| {
            set_step(progress, Some((tr("Mise à jour du launcher…"), done)))
        });
        set_step(progress, None);
        match updated {
            Ok(true) => return Ok(true),
            Ok(false) => {}
            Err(error) => set_notice(
                progress,
                trf(
                    "Mise à jour du launcher impossible, il reste tel quel.\n{error}",
                    &[("error", &error)],
                ),
            ),
        }
    }
    let up_to_date =
        newest.is_some_and(|tag| backend::compare_noelcraft(tag, &release.tag).is_ge());
    if !up_to_date {
        let installed = backend::install_noelcraft(release, |done| {
            set_step(progress, Some((tr("Téléchargement de Noelcraft…"), done)))
        });
        set_step(progress, None);
        match installed {
            // Older builds go while the game starts; the two newest stay.
            Ok(()) => {
                learn(learned, |learned| learned.installed = true);
                let (kept, learned) = (release.tag.clone(), learned.clone());
                std::thread::spawn(move || {
                    if !backend::prune_noelcraft(&kept).is_empty() {
                        learn(&learned, |learned| learned.installed = true);
                    }
                });
            }
            // The server says whether the build here is still welcome.
            Err(error) if fallback => set_notice(
                progress,
                trf(
                    "Mise à jour de Noelcraft impossible, la version déjà installée est lancée.\n{error}",
                    &[("error", &error)],
                ),
            ),
            Err(error) => return Err(error),
        }
    }
    Ok(false)
}

/// What "Se connecter" does where nobody plays.
#[derive(Debug, PartialEq, Eq)]
enum SignInAction {
    /// An Ely.by account is stored: it plays.
    PlayStored,
    /// Ely.by's sign-in form opens.
    OpenForm,
    /// The stored account is still being read: nothing yet.
    Wait,
}

fn sign_in_action(stored: bool, reading: bool) -> SignInAction {
    match (stored, reading) {
        (true, _) => SignInAction::PlayStored,
        (false, true) => SignInAction::Wait,
        (false, false) => SignInAction::OpenForm,
    }
}

/// The arguments the launcher restarts with after an update: its own, and [`PLAY_ELY`] once.
fn restart_arguments(args: impl Iterator<Item = std::ffi::OsString>) -> Vec<std::ffi::OsString> {
    let mut args: Vec<_> = args.collect();
    if !args.iter().any(|a| a == PLAY_ELY) {
        args.push(PLAY_ELY.into());
    }
    args
}

/// A launcher update took this binary's place: this process quits (its own file is already gone)
/// and the new launcher starts with `--play-ely`, which plays as soon as its window is up.
pub(super) fn restart_after_update() -> Result<(), String> {
    std::process::Command::new(backend::update_target())
        .args(restart_arguments(env::args_os().skip(1)))
        .spawn()
        .map(|_| ())
        .map_err(|e| {
            trf(
                "Launcher mis à jour, mais impossible de le relancer : {error}",
                &[("error", &e.to_string())],
            )
        })
}

fn play_bundle(progress: &SharedProgress, learned: &SharedLearned) -> PlayResult {
    match bring_up_to_date(progress, learned) {
        Ok(false) => {}
        // A launcher replaced itself on disk: this process still runs the old code, so it hands
        // over to the new one, which plays once started (`play_after_start`).
        Ok(true) => return PlayResult::Restart,
        Err(error) => {
            return PlayResult::Error(trf(
                "Mise à jour de Noelcraft impossible.\n{error}",
                &[("error", &error)],
            ))
        }
    }
    let Some(bundle) = play_folder() else {
        return PlayResult::Error(tr("Dossier de Noelcraft introuvable.").into());
    };
    let server = match preset_server(&bundle).or_else(|_| {
        launcher_folder()
            .ok_or(SERVER_ERROR)
            .and_then(|launcher| preset_server(&launcher))
    }) {
        Ok(server) => server,
        Err(error) => return PlayResult::Error(error.into()),
    };
    let player = backend::noelcraft_player_dir(launcher_client().as_deref());
    // The preparation's progress, gone once it is done and the game starts.
    let preparing = |done: f32| {
        let step = (done < 1.0).then(|| (tr("Préparation de Noelcraft…"), done));
        set_step(progress, step);
    };
    let played = ely::play_in(
        &bundle,
        None,
        None,
        None,
        &server,
        &player,
        Some(&preparing),
    );
    set_step(progress, None);
    match played {
        Ok(0) => PlayResult::Done,
        Ok(code) => PlayResult::Error(trf(
            "Noelcraft s’est arrêté avec le code {code}.",
            &[("code", &code.to_string())],
        )),
        Err(ely::PlayError::MissingGame) => PlayResult::MissingGame(prism_executable()),
        Err(ely::PlayError::SignIn) => PlayResult::SignIn,
        Err(error) => PlayResult::Error(trf(
            "Impossible de lancer Noelcraft.\n{error}",
            &[("error", &error.to_string())],
        )),
    }
}

#[cfg(windows)]
fn prism_executable() -> Option<PathBuf> {
    use winreg::{enums::*, RegKey};

    const EXE: &str = "prismlauncher.exe";
    const APP_PATH: &str = r"Software\Microsoft\Windows\CurrentVersion\App Paths\prismlauncher.exe";
    let registered = [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE]
        .into_iter()
        .flat_map(|hive| {
            [
                KEY_READ,
                KEY_READ | KEY_WOW64_64KEY,
                KEY_READ | KEY_WOW64_32KEY,
            ]
            .into_iter()
            .filter_map(move |flags| {
                RegKey::predef(hive)
                    .open_subkey_with_flags(APP_PATH, flags)
                    .ok()?
                    .get_value::<String, _>("")
                    .ok()
                    .map(|value| PathBuf::from(value.trim().trim_matches('"')))
            })
        });
    let installed = [
        "ProgramW6432",
        "ProgramFiles",
        "ProgramFiles(x86)",
        "LOCALAPPDATA",
    ]
    .into_iter()
    .filter_map(env::var_os)
    .flat_map(|base| {
        let base = PathBuf::from(base);
        [
            base.join("PrismLauncher").join(EXE),
            base.join("Programs/PrismLauncher").join(EXE),
        ]
    });
    let on_path = env::var_os("PATH").into_iter().flat_map(|path| {
        env::split_paths(&path)
            .map(|dir| dir.join(EXE))
            .collect::<Vec<_>>()
    });
    registered
        .chain(installed)
        .chain(on_path)
        .find(|path| path.is_absolute() && path.is_file())
}

#[cfg(target_os = "macos")]
fn prism_executable() -> Option<PathBuf> {
    let system = PathBuf::from("/Applications");
    std::iter::once(system)
        .chain(env::var_os("HOME").map(|home| PathBuf::from(home).join("Applications")))
        .map(|dir| dir.join("Prism Launcher.app/Contents/MacOS/prismlauncher"))
        .find(|path| path.is_absolute() && path.is_file())
}

#[cfg(not(any(windows, target_os = "macos")))]
fn prism_executable() -> Option<PathBuf> {
    use std::os::unix::fs::PermissionsExt;
    let path = env::var_os("PATH")?;
    env::split_paths(&path)
        .map(|dir| dir.join("prismlauncher"))
        .find(|path| {
            path.is_absolute()
                && path
                    .metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
        })
}

impl Launcher {
    fn ely_can_start(&self) -> bool {
        self.ely_ui.pending.is_none()
            && self.client.is_none()
            && self.starting_client.is_none()
            && !self.preparing
            && !self.pre_launch_stoppable()
            && self.play_when_prepared.is_none()
    }

    /// The launcher an update has just started (`--play-ely`) plays Noelcraft as soon as the
    /// stored Ely.by account has been read, with that account selected: the window opens on
    /// neither, and Play would otherwise start Horizon. With no account stored, it only opens.
    pub(super) fn play_after_update(&mut self) {
        if !self.play_after_start || self.ely_ui.pending.is_some() {
            return;
        }
        self.play_after_start = false;
        if self.ely_ui.profile.is_some() {
            self.ely_ui.selected = true;
            self.play_ely();
        }
    }

    pub(super) fn play_ely(&mut self) {
        if self.ely_can_start() && self.ely_ui.profile.is_some() {
            self.ely_ui.play_error = None;
            self.ely_ui.prism = None;
            self.ely_ui.offer_reconnect = false;
            self.ely_ui.playing = true;
            if let Ok(mut progress) = self.ely_ui.progress.lock() {
                *progress = Progress::default();
            }
            let progress = self.ely_ui.progress.clone();
            let learned = self.ely_ui.learned.clone();
            self.ely_ui
                .start(move || Answer::Play(play_bundle(&progress, &learned)));
        }
    }

    pub(super) fn ely_play_panel(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let play = if self.ely_ui.playing {
            let status = match self.ely_ui.shown.step {
                Some((step, percent)) => format!("{step} {percent} %"),
                None => tr("Noelcraft en cours de lancement ou ouvert…").into(),
            };
            div().child(status).into_any_element()
        } else if self.ely_can_start() {
            button("ely-play", tr("Jouer"), Kind::Primary, &t)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.play();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            div()
                .child(tr("Une opération est en cours…"))
                .into_any_element()
        };
        div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .p(px(20.))
            .child(tr("Noelcraft · Minecraft 26.3"))
            .child(self.ely_ui.profile.clone().unwrap_or_default())
            .child(div().flex().child(play))
            .children(
                self.ely_ui
                    .shown
                    .notice
                    .clone()
                    .map(|notice| div().text_color(t.muted).whitespace_normal().child(notice)),
            )
            .children(
                self.ely_ui
                    .play_error
                    .clone()
                    .map(|error| div().text_color(t.danger).whitespace_normal().child(error)),
            )
            .children(self.ely_ui.offer_reconnect.then(|| {
                div().flex().child(
                    button("ely-reconnect", "Se reconnecter", Kind::Secondary, &t).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            this.reconnect_ely();
                            cx.notify();
                        }),
                    ),
                )
            }))
            .children(self.ely_ui.prism.clone().map(|path| {
                div().flex().child(
                    button(
                        "ely-open-prism",
                        tr("Ouvrir Prism Launcher"),
                        Kind::Secondary,
                        &t,
                    )
                    .on_click(cx.listener(
                        move |this, _: &ClickEvent, _, cx| {
                            match std::process::Command::new(&path).spawn() {
                                Ok(mut child) => {
                                    std::thread::spawn(move || {
                                        let _ = child.wait();
                                    });
                                }
                                Err(_) => {
                                    this.ely_ui.play_error = Some(format!(
                                        "{}\n{}",
                                        ely::PlayError::MissingGame,
                                        tr("Impossible d’ouvrir Prism Launcher.")
                                    ));
                                }
                            }
                            cx.notify();
                        },
                    )),
                )
            }))
    }

    pub(super) fn ely_account_card(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let busy = self.ely_ui.pending.is_some();
        let mut card = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .p(px(16.))
            .rounded(px(theme::RADIUS))
            .border_1()
            .border_color(t.outline)
            .bg(t.well)
            .child(div().font_weight(FontWeight::SEMIBOLD).child("Ely.by"));
        if let Some(name) = self.ely_ui.profile.clone() {
            card = card.child(div().child(name));
            if self.ely_ui.selected {
                card = card.child(tr("Compte sélectionné pour Noelcraft"));
            }
            if !busy {
                let select = if self.ely_ui.selected {
                    Some(
                        button(
                            "ely-use-microsoft",
                            tr("Revenir au compte Microsoft"),
                            Kind::Ghost,
                            &t,
                        )
                        .on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.ely_ui.selected = false;
                                cx.notify();
                            },
                        )),
                    )
                } else if self.ely_can_start() {
                    Some(
                        button("ely-select", tr("Jouer en tant que"), Kind::Secondary, &t)
                            .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                                if this.ely_can_start() && this.ely_ui.profile.is_some() {
                                    this.ely_ui.selected = true;
                                }
                                cx.notify();
                            })),
                    )
                } else {
                    None
                };
                card = card.children(select).child(
                    button("ely-sign-out", tr("Se déconnecter"), Kind::Ghost, &t).on_click(
                        cx.listener(|this, _: &ClickEvent, _, cx| {
                            if this.ely_ui.pending.is_none() {
                                this.ely_ui.start(|| Answer::SignedOut(ely::sign_out()));
                            }
                            cx.notify();
                        }),
                    ),
                );
            }
        } else if self.ely_ui.form.open && !busy {
            card = card
                .child(self.ely_field(Field::Name, cx))
                .child(self.ely_field(Field::Password, cx));
            if self.ely_ui.form.needs_totp() {
                card = card.child(self.ely_field(Field::Code, cx));
            }
            card = card.child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap(px(8.))
                    .child(
                        button("ely-submit", tr("Se connecter"), Kind::Primary, &t).on_click(
                            cx.listener(|this, _: &ClickEvent, _, cx| {
                                this.ely_ui.submit();
                                cx.notify();
                            }),
                        ),
                    )
                    .child(
                        button("ely-cancel", tr("Annuler"), Kind::Ghost, &t).on_click(cx.listener(
                            |this, _: &ClickEvent, _, cx| {
                                this.ely_ui.close_form();
                                cx.notify();
                            },
                        )),
                    ),
            );
        } else if !busy {
            card = card.child(
                button(
                    "ely-open-form",
                    tr("Se connecter avec Ely.by"),
                    Kind::Secondary,
                    &t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, window, cx| {
                    this.open_ely_form(window, cx);
                    cx.notify();
                })),
            );
        }
        card.children(busy.then(|| div().child(tr("Opération Ely.by en cours…"))))
            .children(
                self.ely_ui
                    .form
                    .error
                    .or(self.ely_ui.account_error)
                    .map(|error| div().text_color(t.danger).child(error)),
            )
    }

    /// "Se connecter" where nobody plays (the top bar, the Play page's rows): Ely.by's form, on
    /// Settings where it is drawn, or the Ely.by account already stored plays. Never Microsoft:
    /// its sign-in stays in Settings and the account menu.
    pub(super) fn sign_in_ely(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        match sign_in_action(self.ely_ui.profile.is_some(), self.ely_ui.pending.is_some()) {
            SignInAction::PlayStored => self.ely_ui.selected = true,
            SignInAction::OpenForm => {
                self.go(Page::Settings);
                self.open_ely_form(window, cx);
            }
            SignInAction::Wait => {}
        }
    }

    /// The secondary "Se connecter" button, which runs [`Self::sign_in_ely`].
    pub(super) fn ely_sign_in_button(
        &self,
        id: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button(id, "Se connecter", Kind::Secondary, &self.theme).on_click(cx.listener(
            |this, _: &ClickEvent, window, cx| {
                this.sign_in_ely(window, cx);
                cx.notify();
            },
        ))
    }

    /// "Se reconnecter" after Play stopped on a refused session: the stale account is signed
    /// out, and its form opens on Settings once that is done.
    fn reconnect_ely(&mut self) {
        if self.ely_ui.pending.is_some() {
            return;
        }
        self.ely_ui.offer_reconnect = false;
        self.ely_ui.play_error = None;
        self.ely_ui.reconnecting = true;
        self.ely_ui.start(|| Answer::SignedOut(ely::sign_out()));
        self.go(Page::Settings);
    }

    pub(super) fn open_ely_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ely_ui.pending.is_none() && self.ely_ui.profile.is_none() {
            self.ely_ui.account_error = None;
            self.ely_ui.form.open = true;
            window.focus(&self.ely_ui.focus[Field::Name as usize], cx);
        }
    }

    fn ely_field(&mut self, field: Field, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let index = field as usize;
        let focused = self.ely_ui.focused[index];
        let control = div()
            .id(match field {
                Field::Name => "ely-name",
                Field::Password => "ely-password",
                Field::Code => "ely-totp",
            })
            .track_focus(&self.ely_ui.focus[index])
            .tab_index(0)
            .flex()
            .items_center()
            .w_full()
            .h(px(32.))
            .px(px(10.))
            .overflow_hidden()
            .border_2()
            .border_color(if focused { t.accent } else { t.outline })
            .bg(t.well)
            .cursor_text()
            .font_family(theme::MONO)
            .text_size(px(13.))
            .child(line_edit::content_with(
                &self.ely_ui.fields[index],
                &t,
                focused,
                false,
                field.masked(),
                field.label().into(),
            ))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                window.focus(&this.ely_ui.focus[index], cx);
                cx.notify();
            }))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, _, cx| {
                match line_edit::handle(&mut this.ely_ui.fields[index], event, cx) {
                    line_edit::Key::Pass => return,
                    line_edit::Key::Enter => this.ely_ui.submit(),
                    line_edit::Key::Escape => {
                        this.ely_ui.close_form();
                    }
                    line_edit::Key::Edited if matches!(field, Field::Name) => {
                        this.ely_ui.form.challenge = None;
                        this.ely_ui.form.error = None;
                        this.ely_ui.fields[Field::Code as usize].set(String::new());
                    }
                    _ => {}
                }
                cx.stop_propagation();
                cx.notify();
            }));
        let control = line_edit::mouse(control, cx, move |this| &mut this.ely_ui.fields[index]);
        let control = if t.glass {
            glass_ui::wide_field(control, focused)
        } else {
            control
        };
        div()
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(field.label())
            .child(control)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn totp_is_visible_only_after_a_challenge_for_the_open_form() {
        let mut form = Form {
            open: true,
            ..Form::default()
        };
        assert!(!form.needs_totp());
        form.refused(None, SignInError::Rejected);
        assert!(!form.needs_totp());
        let attempt = SignInAttempt::new().ok().expect("OS randomness");
        form.refused(Some(attempt), SignInError::TotpRequired);
        assert!(form.needs_totp());
        assert!(form.error.unwrap().contains("six chiffres"));
        form.open = false;
        assert!(!form.needs_totp());
        form = Form::default();
        form.refused(SignInAttempt::new().ok(), SignInError::TotpRequired);
        assert!(form.challenge.is_none());
        assert!(form.error.is_none());
    }

    /// The catalogue Play read reaches the Versions page once, and so does an install: the
    /// window shows what Play installed without reading the catalogue again, nor in a loop.
    #[test]
    fn what_play_learned_reaches_the_window_once() {
        let mut learned = Learned::default();
        assert!(matches!(learned.take(), (None, false)));
        learned.catalogue = Some(Vec::new());
        learned.installed = true;
        assert!(matches!(learned.take(), (Some(_), true)));
        assert!(matches!(learned.take(), (None, false)));
    }

    /// "Se connecter" opens Ely.by's form, or plays the Ely.by account already stored: never a
    /// Microsoft sign-in.
    #[test]
    fn sign_in_opens_the_ely_form_or_plays_the_stored_account() {
        assert_eq!(sign_in_action(false, false), SignInAction::OpenForm);
        assert_eq!(sign_in_action(true, false), SignInAction::PlayStored);
        assert_eq!(sign_in_action(false, true), SignInAction::Wait);
    }

    /// A launcher restarted after an update that updates again keeps one `--play-ely`.
    #[test]
    fn a_restart_carries_play_ely_once() {
        let first = restart_arguments(std::iter::empty());
        assert_eq!(first, [PLAY_ELY]);
        assert_eq!(restart_arguments(first.into_iter()), [PLAY_ELY]);
    }

    #[test]
    fn sign_in_errors_are_french_and_do_not_expose_store_details() {
        assert!(sign_in_error(&SignInError::Rejected, false).contains("mot de passe"));
        assert!(sign_in_error(&SignInError::Rejected, true).contains("ou code"));
        assert!(sign_in_error(&SignInError::Unavailable, false).contains("joindre Ely.by"));
        assert_eq!(
            sign_in_error(&SignInError::CredentialStore("detail".into()), false),
            STORE_ERROR
        );
    }

    #[test]
    fn bundle_server_is_read_and_validated() {
        let temp = tempfile::tempdir().unwrap();
        let config = temp.path().join("noelcraft.json");
        assert_eq!(preset_server(temp.path()), Err(SERVER_ERROR));
        for invalid in ["{", r#"{"server":42}"#, r#"{"server":"example.org:0"}"#] {
            fs::write(&config, invalid).unwrap();
            assert_eq!(preset_server(temp.path()), Err(SERVER_ERROR));
        }
        for address in ["example.org:25565", "[::1]:25565"] {
            fs::write(&config, serde_json::json!({"server": address}).to_string()).unwrap();
            assert_eq!(preset_server(temp.path()).unwrap(), address);
        }
    }

    #[test]
    fn private_fields_cannot_copy_or_recover_submitted_text() {
        let mut field = line_edit::LineEdit::private(32, 20);
        field.insert("secret");
        field.select_all();
        assert_eq!(field.key("c", None, true, false), line_edit::Key::Moved);
        assert_eq!(field.key("x", None, true, false), line_edit::Key::Moved);
        assert_eq!(field.take(), "secret");
        field.insert("other");
        field.key("z", None, true, false);
        assert_eq!(field.text(), "other");
    }
}
