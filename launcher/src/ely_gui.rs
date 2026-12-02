//! The desktop form and Play controls for the separate Ely.by credential slot.
use super::*;
use horizon_launcher::account::ely::{self, SignInAttempt, SignInError};
use horizon_launcher::backend::{Identity, Who};
use horizon_launcher::noelcraft_java::{Interaction, Stage};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::{
    env,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
};

type JavaQuestion = (String, mpsc::Sender<bool>);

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

enum PlayResult {
    Done,
    Error(String),
    MissingGame(Option<PathBuf>),
    /// The session of the identity that plays is gone or refused: the panel offers to sign in
    /// again.
    SignIn(ely::PlayError),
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
    /// Play stopped on the Ely.by session: the sign-in gate covers the window and offers
    /// "Se reconnecter" (`Launcher::asking_owner`).
    pub(super) offer_reconnect: bool,
    /// The stored account has been read once (`Answer::Status`): before, the gate can't tell a
    /// player without an account from one whose account is still being read.
    pub(super) status_known: bool,
    /// A sign-in just succeeded: `Launcher::drain` closes the gate it ran on.
    pub(super) signed_in_now: bool,
    /// The form was opened while the stored account was still being read: if one is stored
    /// after all, it plays and the form closes again (`Answer::Status`).
    form_before_status: bool,
    /// A launcher update replaced this binary: `Launcher::drain` restarts into it and plays.
    pub(super) restart: bool,
    /// What the update before playing is doing, written by the thread that plays.
    progress: SharedProgress,
    java_question: Option<Receiver<JavaQuestion>>,
    cancel_java: Arc<AtomicBool>,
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
        let mut state = Self::idle(std::array::from_fn(|_| cx.focus_handle()));
        state.start(|| Answer::Status(ely::status()));
        state
    }

    /// The state before anything is read, its fields focused through `focus`.
    fn idle(focus: [FocusHandle; 3]) -> Self {
        Self {
            form: Form::default(),
            fields: [
                line_edit::LineEdit::new(String::new(), 320, 30),
                line_edit::LineEdit::private(1024, 30),
                line_edit::LineEdit::private(6, 6),
            ],
            focus,
            focused: [false; 3],
            pending: None,
            profile: None,
            selected: false,
            playing: false,
            account_error: None,
            play_error: None,
            prism: None,
            offer_reconnect: false,
            status_known: false,
            signed_in_now: false,
            form_before_status: false,
            restart: false,
            progress: SharedProgress::default(),
            java_question: None,
            cancel_java: Arc::default(),
            shown: Progress::default(),
            installed_changed: false,
            learned: SharedLearned::default(),
            catalogue: None,
        }
    }

    /// Opens the sign-in form, also over an account already stored (signing in again replaces
    /// it: "Se reconnecter"). While the stored account is still being read it opens too, and
    /// shows once that is done; another Ely.by operation (a sign-in, a sign-out, a game) keeps it
    /// shut. True when it opened.
    pub(super) fn open_sign_in(&mut self) -> bool {
        if self.pending.is_some() && self.status_known {
            return false;
        }
        self.account_error = None;
        self.form.open = true;
        self.form_before_status = !self.status_known;
        true
    }

    /// Whether the stored account is still being read (at start, before `Answer::Status`).
    pub(super) fn reading(&self) -> bool {
        !self.status_known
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

    /// Takes what finished and the update's progress: whether an Ely.by sign-in just succeeded
    /// (the caller saves the choice), and whether the window has to redraw.
    pub(super) fn poll(&mut self) -> (bool, bool) {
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
        let (chose_ely, redraw) = self.poll_answer();
        (chose_ely, redraw || moved || learned)
    }

    /// Applies the answer that arrived: whether an Ely.by sign-in just succeeded (the caller saves
    /// the choice), and whether the window has to redraw.
    fn poll_answer(&mut self) -> (bool, bool) {
        let Some(pending) = &self.pending else {
            return (false, false);
        };
        let answer = match pending.try_recv() {
            Ok(answer) => Some(answer),
            Err(TryRecvError::Empty) => return (false, false),
            Err(TryRecvError::Disconnected) => None,
        };
        self.pending = None;
        // Whether a sign-in just succeeded here; the caller saves that choice.
        let mut chose_ely = false;
        match answer {
            // A player already signed in is ready to play: the account read at start plays.
            Some(Answer::Status(Ok(profile))) => {
                self.status_known = true;
                self.selected = profile.is_some();
                // Asked for while the account was read, and one is stored: it plays, nothing to
                // sign in.
                if std::mem::take(&mut self.form_before_status) && profile.is_some() {
                    self.close_form();
                    self.signed_in_now = true;
                }
                self.profile = profile;
            }
            // The account just signed in (again) is the one that plays.
            Some(Answer::SignedIn(Ok(name), _)) => {
                self.close_form();
                self.account_error = None;
                self.profile = Some(name);
                self.selected = true;
                self.offer_reconnect = false;
                self.play_error = None;
                self.signed_in_now = true;
                // Signed in from here: that account plays, saved by the caller ([`ElyUi::poll`]).
                chose_ely = true;
            }
            Some(Answer::SignedIn(Err(error), attempt)) => self.form.refused(attempt, error),
            Some(Answer::SignedOut(Ok(()))) => {
                self.profile = None;
                self.selected = false;
                self.account_error = None;
            }
            Some(Answer::Status(Err(_))) => {
                self.status_known = true;
                self.account_error = Some(STORE_ERROR);
            }
            Some(Answer::SignedOut(Err(_))) => self.account_error = Some(STORE_ERROR),
            Some(Answer::Play(result)) => {
                self.playing = false;
                self.java_question = None;
                self.installed_changed = true;
                match result {
                    PlayResult::Done => {}
                    PlayResult::Error(error) => self.play_error = Some(error),
                    PlayResult::MissingGame(prism) => {
                        self.play_error = Some(ely::PlayError::MissingGame.to_string());
                        self.prism = prism;
                    }
                    PlayResult::SignIn(error) => {
                        self.play_error = Some(error.to_string());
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
        (chose_ely, true)
    }
}

fn preset_server(bundle: &Path) -> Result<String, Notice> {
    horizon_launcher::backend::noelcraft_servers(bundle)
        .and_then(|servers| servers.into_iter().next())
        .ok_or(SERVER_ERROR)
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
    java_status: Option<String>,
    downloading_java: bool,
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
    // The launcher first, unless the one in place is already the release's or newer: an older
    // one is replaced and the window restarts into it before the game is installed. No restart
    // loop: a release's launcher that reports another version is refused before it goes in.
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

/// A Noelcraft launcher update started from Settings' Launcher card.
#[derive(Clone, Debug, Default, PartialEq)]
pub(super) enum ChannelUpdate {
    #[default]
    Idle,
    /// Downloading the launcher of this version, this far.
    Running(String, f32),
    Failed(String),
}

/// [`Who`] from the saved choice and what the machine holds. Pure, so the whole table is tested.
/// A Microsoft account that does not own the game is still `Microsoft`: switching to Ely.by would
/// change the UUID, the name and the data without the player asking.
fn who_from(choice: Option<Identity>, ely_stored: bool, microsoft_here: bool) -> Who {
    match choice {
        Some(Identity::Ely) if ely_stored => Who::Ely,
        Some(Identity::Ely) if microsoft_here => Who::Microsoft,
        Some(Identity::Ely) => Who::Nobody,
        Some(Identity::Microsoft) if microsoft_here => Who::Microsoft,
        Some(Identity::Microsoft) if ely_stored => Who::Ely,
        Some(Identity::Microsoft) => Who::Nobody,
        None if ely_stored => Who::Ely,
        None if microsoft_here => Who::Microsoft,
        None => Who::Nobody,
    }
}

/// What Play says to a player no account plays for: while the stored Ely.by account is still
/// read, then once there is none. French keys, as the rest of the Ely.by panel.
pub(super) fn sign_in_label(reading: bool) -> &'static str {
    match reading {
        true => "Se connecter pour jouer",
        false => "Connectez-vous pour jouer",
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

/// A launcher update put a newer launcher in place: this process quits, and the new one (this
/// file, or its copy in the data folder) starts, with `--play-ely` when the update came from
/// Play, which then plays as soon as its window is up.
pub(super) fn restart_after_update(play: bool) -> Result<(), String> {
    let args: Vec<std::ffi::OsString> = match play {
        true => restart_arguments(env::args_os().skip(1)),
        false => env::args_os().skip(1).filter(|a| a != PLAY_ELY).collect(),
    };
    std::process::Command::new(backend::noelcraft_launcher_target())
        .args(args)
        .spawn()
        .map(|_| ())
        .map_err(|e| {
            trf(
                "Launcher mis à jour, mais impossible de le relancer : {error}",
                &[("error", &e.to_string())],
            )
        })
}

fn play_bundle(
    progress: &SharedProgress,
    learned: &SharedLearned,
    who: Who,
    questions: mpsc::Sender<JavaQuestion>,
    cancel: &AtomicBool,
) -> PlayResult {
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
    let confirm = |detail: &str| {
        let (reply, answer) = mpsc::channel();
        questions.send((detail.to_owned(), reply)).is_ok() && answer.recv() == Ok(true)
    };
    let report = |stage: Stage| {
        if let Ok(mut shown) = progress.lock() {
            shown.downloading_java = matches!(stage, Stage::Download { .. });
            shown.java_status = Some(match stage {
                Stage::Search => tr("Looking for a compatible Java runtime…").into(),
                Stage::Download {
                    bytes,
                    total,
                    bytes_per_second,
                } => trf(
                    "Downloading Java 25: {percent}% · {bytes}/{total} MB · {speed} MB/s",
                    &[
                        ("percent", &(100 * bytes / total).to_string()),
                        ("bytes", &format!("{:.1}", bytes as f64 / 1e6)),
                        ("total", &format!("{:.1}", total as f64 / 1e6)),
                        ("speed", &format!("{:.1}", bytes_per_second / 1e6)),
                    ],
                ),
                Stage::Verify => tr("Checking the Java download…").into(),
                Stage::Extract => tr("Extracting Java…").into(),
                Stage::Probe => tr("Checking the Java installation…").into(),
                Stage::Prepare => {
                    shown.step = Some((tr("Préparation de Noelcraft…"), 0));
                    shown.java_status = None;
                    return;
                }
                Stage::Launch => tr("Starting Noelcraft…").into(),
            });
        }
    };
    let runtime = Interaction {
        confirm: &confirm,
        report: &report,
        cancel,
    };
    let played = ely::play_in_with_java(
        &bundle,
        None,
        None,
        None,
        &server,
        &player,
        who,
        Some(&preparing),
        Some(&runtime),
    );
    if cancel.load(Ordering::Relaxed) {
        return PlayResult::Done;
    }
    set_step(progress, None);
    match played {
        Ok(0) => PlayResult::Done,
        Ok(code) => PlayResult::Error(trf(
            "Noelcraft s’est arrêté avec le code {code}.",
            &[("code", &code.to_string())],
        )),
        Err(ely::PlayError::MissingGame) => PlayResult::MissingGame(prism_executable()),
        Err(error @ (ely::PlayError::SignIn | ely::PlayError::MicrosoftSignIn)) => {
            PlayResult::SignIn(error)
        }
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
    /// accounts have been read, with the saved identity: the window opens on neither, and Play
    /// would otherwise start Horizon. With no account stored, it only opens.
    pub(super) fn play_after_update(&mut self) {
        if !self.play_after_start || self.ely_ui.pending.is_some() || !self.ely_ui.status_known {
            return;
        }
        self.play_after_start = false;
        if self.plays_with_identity() != Who::Nobody {
            self.play_ely();
        }
    }

    pub(super) fn prompt_java(&mut self, window: gpui::AnyWindowHandle, cx: &mut Context<Self>) {
        let Some((detail, reply)) = self
            .ely_ui
            .java_question
            .as_ref()
            .and_then(|rx| rx.try_recv().ok())
        else {
            return;
        };
        match cx.update_window(window, |_, window, cx| {
            window.prompt(
                gpui::PromptLevel::Info,
                tr("Java 25 is required"),
                Some(&detail),
                &[tr("Cancel"), tr("Download and install")],
                cx,
            )
        }) {
            Ok(answer) => cx
                .spawn(async move |_, _| {
                    let _ = reply.send(matches!(answer.await, Ok(1)));
                })
                .detach(),
            Err(_) => {
                let _ = reply.send(false);
            }
        }
    }

    pub(super) fn play_ely(&mut self) {
        // The identity is fixed here, once: what the window shows is what plays, even if the
        // keychain or the settings file stops answering while the game prepares.
        let who = self.plays_with_identity();
        if self.ely_can_start() && who != Who::Nobody {
            self.ely_ui.play_error = None;
            self.ely_ui.prism = None;
            self.ely_ui.offer_reconnect = false;
            self.ely_ui.playing = true;
            if let Ok(mut progress) = self.ely_ui.progress.lock() {
                *progress = Progress::default();
            }
            let progress = self.ely_ui.progress.clone();
            let learned = self.ely_ui.learned.clone();
            let (questions, receiver) = mpsc::channel();
            self.ely_ui.java_question = Some(receiver);
            self.ely_ui.cancel_java = Arc::default();
            let cancel = self.ely_ui.cancel_java.clone();
            self.ely_ui.start(move || {
                Answer::Play(play_bundle(&progress, &learned, who, questions, &cancel))
            });
        }
    }

    pub(super) fn ely_play_panel(&self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        // The glass look's plate and type, as its other panels (the Account page's cards); the
        // blocks look keeps its own.
        use horizon_theme::glass::ink;
        let glass = t.glass;
        let line = |alpha: f32| match glass {
            true => glass_ui::text(14., FontWeight::NORMAL, alpha).whitespace_normal(),
            false => div().whitespace_normal(),
        };
        let play = if self.ely_ui.playing {
            let status = self.ely_ui.shown.java_status.clone().unwrap_or_else(|| {
                match self.ely_ui.shown.step {
                    Some((step, percent)) => format!("{step} {percent} %"),
                    None => tr("Noelcraft en cours de lancement ou ouvert…").into(),
                }
            });
            line(ink::BODY).child(status).into_any_element()
        } else if self.ely_can_start() {
            button("ely-play", tr("Jouer"), Kind::Primary, &t)
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    // The panel shows for the stored account even before it was chosen: Play
                    // plays it.
                    this.ely_ui.selected = true;
                    this.play();
                    cx.notify();
                }))
                .into_any_element()
        } else {
            line(ink::BODY)
                .child(tr("Une opération est en cours…"))
                .into_any_element()
        };
        let panel = div().flex().flex_col().gap(px(12.));
        let (panel, title, notice, danger) = match glass {
            true => (
                panel
                    .rounded(px(16.))
                    .bg(glass_ui::white(0.045))
                    .border_1()
                    .border_color(glass_ui::white(glass_ui::edge::REST))
                    .p(px(24.)),
                div()
                    .font_family(horizon_theme::glass::DISPLAY_FONT)
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(22.))
                    .line_height(px(28.))
                    .text_color(glass_ui::white(ink::FULL)),
                glass_ui::white(ink::QUIET),
                glass_ui::danger(),
            ),
            false => (panel.p(px(20.)), div(), t.muted, t.danger),
        };
        panel
            .child(title.child(tr("Noelcraft · Minecraft 26.3")))
            .child(line(0.65).child(self.ely_ui.profile.clone().unwrap_or_default()))
            .child(div().flex().child(play))
            .children(
                (self.ely_ui.playing && self.ely_ui.shown.downloading_java).then(|| {
                    button("ely-cancel-java", tr("Cancel"), Kind::Secondary, &t).on_click(
                        cx.listener(|this, _, _, _| {
                            this.ely_ui.cancel_java.store(true, Ordering::Relaxed);
                        }),
                    )
                }),
            )
            .children(
                self.ely_ui
                    .shown
                    .notice
                    .clone()
                    .map(|text| line(ink::QUIET).text_color(notice).child(text)),
            )
            .children(
                self.ely_ui
                    .play_error
                    .clone()
                    .map(|error| line(ink::FULL).text_color(danger).child(error)),
            )
            .children(self.ely_ui.offer_reconnect.then(|| {
                div().flex().child(
                    button("ely-reconnect", "Se reconnecter", Kind::Secondary, &t).on_click(
                        cx.listener(|this, _: &ClickEvent, window, cx| {
                            this.sign_in_ely(window, cx);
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
            if self.plays_with_identity() == Who::Ely {
                card = card.child(tr("Compte sélectionné pour Noelcraft"));
            } else if self.someone_plays() {
                card = card.child(tr("Compte enregistré pour Noelcraft"));
            }
            if !busy {
                let select = if self.plays_with_identity() == Who::Ely {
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
                                this.choose_identity(Identity::Microsoft);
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
                                    this.choose_identity(Identity::Ely);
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
        } else if self.ely_form_open() && !self.asking_owner() {
            card = card.child(self.ely_form(cx));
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
                    .account_error
                    .map(|error| div().text_color(t.danger).child(error)),
            )
    }

    /// "Se connecter" where nobody plays (the top bar, the Play page's rows, Play itself): the
    /// sign-in gate over the window with Ely.by's form open on it, where the player clicked.
    /// Never Microsoft: its sign-in stays on the gate, in Settings and in the account menu.
    pub(super) fn sign_in_ely(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The gate, whichever button asked: the account picker would not close it.
        self.owner_screen_open = true;
        self.ely_ui.offer_reconnect = false;
        self.open_ely_form(window, cx);
    }

    /// A secondary button saying `label` ("Se connecter", "Se connecter avec Ely.by"), which
    /// runs [`Self::sign_in_ely`].
    pub(super) fn ely_sign_in_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        button(id, label, Kind::Secondary, &self.theme).on_click(cx.listener(
            |this, _: &ClickEvent, window, cx| {
                this.sign_in_ely(window, cx);
                cx.notify();
            },
        ))
    }

    /// Opens Ely.by's form, focused on its first field, also over an account already stored
    /// (signing in again replaces it). Where it is drawn: the gate while it covers the window,
    /// else the Settings card.
    pub(super) fn open_ely_form(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.ely_ui.open_sign_in() {
            window.focus(&self.ely_ui.focus[Field::Name as usize], cx);
        }
    }

    /// Ely.by's sign-in form: the name, the password, the code when Ely.by asks for one, then
    /// "Se connecter" and "Annuler".
    pub(super) fn ely_form(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .child(self.ely_field(Field::Name, cx))
            .child(self.ely_field(Field::Password, cx));
        if self.ely_ui.form.needs_totp() {
            form = form.child(self.ely_field(Field::Code, cx));
        }
        form.child(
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
        )
        .children(self.ely_ui.form.error.map(|error| {
            let danger = if t.glass {
                glass_ui::danger()
            } else {
                t.danger
            };
            div().text_color(danger).whitespace_normal().child(error)
        }))
    }

    /// Settings' Launcher card in a Noelcraft build, both looks: this launcher's version, the
    /// newest one the signed catalogue publishes and where this one stands against it (never "up
    /// to date" without having compared), with Update when it is behind, else Check now, which
    /// reads the catalogue again. None in a Horizon build, which keeps its own card.
    pub(super) fn noelcraft_launcher_row(
        &self,
        cx: &mut Context<Self>,
    ) -> Option<(String, Option<AnyElement>)> {
        if !backend::noelcraft_owns_launcher() {
            return None;
        }
        let t = self.theme;
        let release = match &self.noelcraft {
            Load::Ready(list) => list.iter().find(|r| r.launcher.is_some()).cloned(),
            _ => None,
        };
        let state = release
            .as_ref()
            .map(|r| backend::noelcraft_launcher_state(Some(backend::VERSION), &r.tag));
        let said = match (&self.channel_update, &state) {
            (ChannelUpdate::Running(version, done), _) => Some(trf(
                "downloading {version}, {percent}%",
                &[
                    ("version", version),
                    ("percent", &format!("{:.0}", done * 100.)),
                ],
            )),
            (ChannelUpdate::Failed(error), _) => {
                Some(trf("the update failed: {error}", &[("error", error)]))
            }
            (_, Some(backend::LauncherState::Behind(version))) => {
                Some(trf("{version} available", &[("version", version)]))
            }
            (_, Some(backend::LauncherState::Current)) => Some(tr("up to date").to_owned()),
            // The catalogue not read (yet): nothing said rather than a guess.
            (_, None) => None,
        };
        let text = match said {
            Some(said) => format!("{}  ·  {said}", backend::VERSION),
            None => backend::VERSION.to_owned(),
        };
        let action = match (&self.channel_update, state, release) {
            (ChannelUpdate::Running(..), _, _) => None,
            (_, Some(backend::LauncherState::Behind(version)), Some(release)) => Some(
                button(
                    "update-launcher",
                    trf("Update to {version}", &[("version", &version)]),
                    Kind::Secondary,
                    &t,
                )
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    this.update_noelcraft_launcher(release.clone());
                    cx.notify();
                }))
                .into_any_element(),
            ),
            _ => Some(
                button(
                    "check",
                    "Check now",
                    if t.glass {
                        Kind::Secondary
                    } else {
                        Kind::Ghost
                    },
                    &t,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _, cx| {
                    this.channel_update = ChannelUpdate::Idle;
                    this.check_updates();
                    this.fetch_noelcraft();
                    cx.notify();
                }))
                .into_any_element(),
            ),
        };
        Some((text, action))
    }

    /// Settings' Update: the launcher `release` publishes, the way Play brings it
    /// (`backend::update_launcher`), then a restart into it without playing. Not while a game
    /// runs, nor while another update does.
    fn update_noelcraft_launcher(&mut self, release: Release) {
        let busy = matches!(self.channel_update, ChannelUpdate::Running(..));
        if busy || self.ely_ui.playing || self.client.is_some() {
            return;
        }
        let version = backend::noelcraft_version_of(&release.tag)
            .unwrap_or_default()
            .to_owned();
        self.channel_update = ChannelUpdate::Running(version, 0.);
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            let result = backend::update_launcher(&release, |done| {
                let _ = tx.send(Msg::ChannelLauncherProgress(done));
            });
            let _ = tx.send(Msg::ChannelLauncherDone(result));
        });
    }

    /// Whether an Ely.by account plays ([`who_from`]): the top bar, the Account page and the
    /// Settings show its name.
    pub(super) fn ely_signed_in(&self) -> bool {
        self.plays_with_identity() == Who::Ely
    }

    /// Whether an account plays at all: Home shows the Noelcraft Play, which plays the client on
    /// the Noelcraft server with the saved identity, whatever it is.
    pub(super) fn someone_plays(&self) -> bool {
        self.plays_with_identity() != Who::Nobody
    }

    /// Who plays now ([`who_from`]), from the saved choice and what the machine holds.
    pub(super) fn plays_with_identity(&self) -> Who {
        who_from(
            self.settings.identity,
            self.ely_ui.profile.is_some(),
            !self.accounts.accounts.is_empty(),
        )
    }

    /// Remembers the identity the player picked. Written before anything is launched from it.
    pub(super) fn choose_identity(&mut self, identity: Identity) {
        if self.settings.identity == Some(identity) {
            return;
        }
        self.settings.identity = Some(identity);
        self.save_settings();
    }

    /// Whether the stored Ely.by account is still being read.
    pub(super) fn ely_reading(&self) -> bool {
        self.ely_ui.reading()
    }

    /// Whether an Ely.by operation runs (reading the account, a sign-in, a sign-out, a game).
    pub(super) fn ely_busy(&self) -> bool {
        self.ely_ui.pending.is_some()
    }

    /// Why the system's keychain refused the Ely.by account, if it did.
    pub(super) fn ely_account_error(&self) -> Option<&'static str> {
        self.ely_ui.account_error
    }

    /// Signs the stored Ely.by account out, unless an Ely.by operation runs.
    pub(super) fn sign_out_ely(&mut self) {
        if self.ely_ui.pending.is_none() {
            self.ely_ui.start(|| Answer::SignedOut(ely::sign_out()));
        }
    }

    /// The gate's Ely.by part: its form while open, else the button that opens it there ("Se
    /// reconnecter" over an account already stored), or what runs meanwhile.
    pub(super) fn ely_gate_zone(&mut self, cx: &mut Context<Self>) -> Div {
        let t = self.theme;
        let zone = div().relative().mt(px(16.)).flex().flex_col().gap(px(10.));
        if self.ely_form_open() {
            return zone.child(self.ely_form(cx));
        }
        if self.ely_ui.pending.is_some() {
            return zone.child(match self.ely_ui.reading() {
                true => tr("Lecture du compte Ely.by…"),
                false => tr("Opération Ely.by en cours…"),
            });
        }
        let label = match self.ely_ui.profile.is_some() {
            true => "Se reconnecter",
            false => "Se connecter avec Ely.by",
        };
        zone.child(
            div()
                .flex()
                .child(
                    button("owner-ely", label, Kind::Primary, &t).on_click(cx.listener(
                        |this, _: &ClickEvent, window, cx| {
                            this.open_ely_form(window, cx);
                            cx.notify();
                        },
                    )),
                ),
        )
        .children(
            self.ely_ui
                .account_error
                .map(|error| div().text_color(t.danger).child(error)),
        )
    }

    /// Whether the form is open now, nothing else running: the gate and the Settings card draw
    /// it, never both at once.
    pub(super) fn ely_form_open(&self) -> bool {
        self.ely_ui.form.open && self.ely_ui.pending.is_none()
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
    use std::fs;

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

    /// The Ely.by state of a window, nothing read yet, its answers sent through the returned
    /// channel as the background job would.
    fn ely_ui(cx: &mut gpui::TestAppContext) -> (ElyUi, mpsc::Sender<Answer>) {
        let mut ui = cx.update(|cx| ElyUi::idle(std::array::from_fn(|_| cx.focus_handle())));
        let (tx, rx) = mpsc::channel();
        ui.pending = Some(rx);
        (ui, tx)
    }

    /// A player already signed in is ready to play: the account read at start is selected, and
    /// one read as missing is not.
    #[gpui::test]
    fn the_account_read_at_start_plays(cx: &mut gpui::TestAppContext) {
        let (mut ui, tx) = ely_ui(cx);
        assert!(!ui.status_known);
        tx.send(Answer::Status(Ok(Some("Player".into())))).unwrap();
        assert!(ui.poll().1);
        assert!(ui.status_known && ui.selected);
        assert_eq!(ui.profile_name().as_deref(), Some("Player"));

        let (mut ui, tx) = ely_ui(cx);
        tx.send(Answer::Status(Ok(None))).unwrap();
        ui.poll();
        assert!(ui.status_known && !ui.selected);
    }

    /// The gate's button opens the form over an account already stored ("Se reconnecter");
    /// signing in again keeps that account playing and ends the reconnect.
    #[gpui::test]
    fn the_form_opens_over_a_stored_account(cx: &mut gpui::TestAppContext) {
        let (mut ui, tx) = ely_ui(cx);
        tx.send(Answer::Status(Ok(Some("Player".into())))).unwrap();
        ui.poll();
        ui.offer_reconnect = true;
        assert!(ui.open_sign_in());
        assert!(ui.form.open);

        let (tx, rx) = mpsc::channel();
        ui.pending = Some(rx);
        assert!(!ui.open_sign_in(), "a sign-in already runs");
        tx.send(Answer::SignedIn(Ok("Player".into()), None))
            .unwrap();
        ui.poll();
        assert!(!ui.form.open && ui.selected && ui.signed_in_now && !ui.offer_reconnect);
    }

    /// Asked for while the stored account is still read, the form opens and shows once the
    /// reading ends; when an account was stored after all, it plays and the form closes.
    #[gpui::test]
    fn the_form_opens_while_the_account_is_read(cx: &mut gpui::TestAppContext) {
        let (mut ui, tx) = ely_ui(cx);
        assert!(ui.reading());
        assert!(ui.open_sign_in());
        tx.send(Answer::Status(Ok(None))).unwrap();
        ui.poll();
        assert!(ui.form.open && ui.pending.is_none(), "the form shows");

        let (mut ui, tx) = ely_ui(cx);
        assert!(ui.open_sign_in());
        tx.send(Answer::Status(Ok(Some("Player".into())))).unwrap();
        ui.poll();
        assert!(!ui.form.open && ui.selected && ui.signed_in_now);
    }

    /// Play signs in while nobody plays, and says so from the Ely.by account, in French keys:
    /// "Se connecter pour jouer" while it is read, "Connectez-vous pour jouer" once there is none.
    #[test]
    fn play_says_how_to_sign_in_from_the_ely_account() {
        assert_eq!(sign_in_label(true), "Se connecter pour jouer");
        assert_eq!(sign_in_label(false), "Connectez-vous pour jouer");
    }

    /// A stored Ely.by account plays without being chosen; a Microsoft account chosen instead
    /// ("Revenir au compte Microsoft") plays then. A choice whose account has gone falls back to
    /// the other one, and a Microsoft account that does not own the game stays the one that
    /// plays. With neither account, nobody plays and the gate opens.
    #[test]
    fn the_saved_identity_decides_who_plays() {
        use Identity::{Ely, Microsoft};
        // Nothing chosen: the rule from before the choice, a stored Ely.by account first.
        assert_eq!(who_from(None, true, false), Who::Ely);
        assert_eq!(who_from(None, true, true), Who::Ely);
        assert_eq!(who_from(None, false, true), Who::Microsoft);
        assert_eq!(who_from(None, false, false), Who::Nobody);
        // Ely.by chosen: it plays while its account is stored, else Microsoft when it is there.
        assert_eq!(who_from(Some(Ely), true, true), Who::Ely);
        assert_eq!(who_from(Some(Ely), true, false), Who::Ely);
        assert_eq!(who_from(Some(Ely), false, true), Who::Microsoft);
        assert_eq!(who_from(Some(Ely), false, false), Who::Nobody);
        // Microsoft chosen: the same, the other way round.
        assert_eq!(who_from(Some(Microsoft), true, true), Who::Microsoft);
        assert_eq!(who_from(Some(Microsoft), false, true), Who::Microsoft);
        assert_eq!(who_from(Some(Microsoft), true, false), Who::Ely);
        assert_eq!(who_from(Some(Microsoft), false, false), Who::Nobody);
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
