# Passation : mise à jour automatique Noelcraft (launcher)

Prompt à donner à l'agent qui a écrit le canal de mise à jour Noelcraft (commits `95c48d03`,
`400a09ee` et `2c24fcd9` sur `ely-download`). Il résume ce qu'une revue a trouvé, ce que le commit
`0f57de5c` a corrigé, et ce qu'il te reste à faire. Lis aussi la section « Noelcraft update channel
(launcher) » de `tools/ely/NOTES.md`, qui décrit le contrat de publication.

## Ce qui ne marchait pas

Tous ces défauts ont été reproduits ou lus dans le code de `2c24fcd9`.

1. **Le jeu ne se mettait jamais à jour après la première installation.**
   `backend::release_order("noelcraft-vX.Y.Z")` ne connaît pas le préfixe : toutes les versions
   Noelcraft valaient `Before02([])`, donc étaient égales. `compare_versions(installé, release)`
   était toujours `>=` dès qu'une version était installée.
2. **Le launcher ne se mettait jamais à jour.**
   `compare_launcher_versions("0.2.0", "noelcraft-v1.0.1")` renvoyait `Greater` : `0.2.0` se lit
   en semver, le tag Noelcraft en `Before02([])`.
3. **Le redémarrage après mise à jour tuait le nouveau launcher.**
   `--play-ely` n'était pas retiré des arguments, et `cli::run()` (clap) le refusait :
   `unexpected argument '--play-ely' found`, puis le processus quittait.
   Même avec ce point réglé, `play()` partait au premier affichage. À ce moment, le compte Ely.by
   n'était ni lu (lecture asynchrone) ni sélectionné (`ely_ui.selected` démarre à `false`), donc
   c'est Horizon qui aurait démarré.
4. **Sous Linux, le remplacement du launcher échouait.**
   `stage_channel_launcher` nommait toujours l'archive `download.zip`. `place_checked` la
   rouvrait donc comme un ZIP alors que c'était un `.tar.gz`.
5. **Ordre alphabétique entre versions Noelcraft.**
   `v1.0.9` passait avant `v1.0.10`, dans `installed()` comme dans le tri du catalogue.
6. **Risques en plus :**
   - la mise à jour du launcher Horizon d'origine pouvait remplacer le launcher Noelcraft ;
   - un échec de mise à jour bloquait « Jouer » même avec une version installée ;
   - un client extrait ne se lançait plus hors ligne ;
   - aucune progression n'était affichée ;
   - une installation depuis la page Versions déplaçait la sélection Horizon (`apply_install`) ;
   - les anciennes versions n'étaient jamais supprimées ;
   - l'entrée Uninstall Windows gardait l'ancien numéro ;
   - une AppImage aurait été remplacée par un binaire nu.
7. **Trouvé en chemin : chaque version jouait dans son propre `.local/ely-player`.**
   Une mise à jour repartait donc d'un dossier joueur vide (options, serveurs, captures).

## Ce que `0f57de5c` a changé

- **`launcher/src/backend/noelcraft_channel.rs`**
  - `version_of`, `compare` et `newest` ordonnent les tags Noelcraft par leur propre version.
    L'ordre Horizon (`release_order`) n'est volontairement pas touché : les tags Noelcraft y
    restent les plus bas, ce qui les garde hors des mises à jour et de la sélection Horizon.
  - `update_launcher` compare le launcher en place à la version de la release
    (`launcher_is_current`). Il lance `--version` sur le binaire téléchargé et le refuse s'il
    n'annonce pas cette version, ce qui empêche une boucle de mises à jour. Il revérifie sous
    le verrou, et ignore les AppImage.
  - `owns_launcher` : un launcher compilé avec `NOELCRAFT_RELEASE_PUBLIC_KEY` est un launcher
    Noelcraft.
  - `player_dir` / `adopt_player_dir` : un dossier joueur partagé, `noelcraft-player` dans le
    dossier de données du launcher. Au premier lancement, il reprend (par `rename`) le dossier
    utilisé en dernier.
  - `stale` / `prune` : après une mise à jour, on garde les 2 versions les plus récentes. Les
    fichiers joueur d'une version supprimée sont mis de côté dans
    `noelcraft-player-old/<tag>`. Le réglage de suppression automatique est respecté.
- **`launcher/src/backend.rs`**
  - Fonctions exposées : `newest_noelcraft`, `compare_noelcraft`, `prune_noelcraft`,
    `noelcraft_player_dir` (remplace `noelcraft_game_dir`, qui n'était pas utilisé).
  - `stage_channel_launcher` nomme l'archive avec `archive_name(url)`, et
    `unpack_channel_stage` a été séparé pour pouvoir le tester.
  - `releases_and_updates` ne propose plus de launcher Horizon quand `owns_launcher()`.
  - `place_staged` donne la version Noelcraft à l'entrée Uninstall Windows.
- **`launcher/src/ely_gui.rs`**
  - `bring_up_to_date` affiche sa progression (`Progress` partagé, relu à chaque `drain`).
  - Un échec du launcher ou du jeu n'arrête plus la partie s'il y a de quoi jouer : un message
    s'affiche sous « Jouer » et la version présente se lance. Sans version installée, le client
    extrait (`launcher_bundle`) sert de repli.
  - Après une mise à jour du launcher, on redémarre tout de suite, et c'est le nouveau code qui
    installe le jeu.
  - Le launcher redémarré (`plays_after_start`) ne retente pas de mise à jour du launcher.
  - `play_after_update` attend que le compte soit lu, le sélectionne, puis joue.
  - `restart_arguments` n'ajoute `--play-ely` qu'une fois.
- **`launcher/src/cli.rs`** : option cachée `--play-ely` (`_play_ely`).
- **`launcher/src/account/ely_local.rs`** : `play_in` prend le dossier joueur en paramètre, et
  `is_client_folder` a été ajouté.
- **`launcher/src/launcher_messages.rs`**
  - Une installation Noelcraft ne passe plus par `apply_install` : la sélection Horizon ne
    bouge plus, et seules les versions Noelcraft sont nettoyées.
  - La liste des versions installées est relue après une partie.
- **`launcher/src/launcher_play.rs`** : pas d'installation depuis la page Versions pendant que
  « Jouer » met à jour.
- **Tests ajoutés :**
  - `noelcraft_channel::tests::*` : ordre des versions, version du launcher, nettoyage, reprise
    du dossier joueur ;
  - `backend::tests::a_channel_launcher_archive_is_checked_in_its_own_format` ;
  - `cli::tests::the_restart_after_a_noelcraft_update_opens_the_window` ;
  - `ely_gui::tests::a_restart_carries_play_ely_once`.

**Vérifié sous Linux :** `cargo fmt --check`, clippy en `--all-targets` (via
`tools/ci/check_warnings.py`, sans avertissement), et `cargo test --lib --bins` dans un dossier
temporaire. Un seul échec, qui existait déjà : voir plus bas. Rien n'a été lancé en vrai, ni
contre le serveur, ni compilé sous Windows.

## Ce qu'il te reste à faire

1. **Publication.** Compile le launcher de chaque release avec `NOELCRAFT_RELEASE_PUBLIC_KEY` et
   avec `HORIZON_LAUNCHER_VERSION` égal au numéro de la release, sans le `v` (release `v1.0.1`
   → `1.0.1`). Sinon le launcher est refusé avant installation. Vérifie que chaque
   `SHA256SUMS` signé couvre les deux archives du launcher
   (`horizon-launcher-windows-x64.zip`, `horizon-launcher-linux-x86_64.tar.gz`) en plus des ZIP
   du jeu.
2. **Joueurs déjà équipés.** Leur launcher contient l'ancien code, qui ne se met jamais à jour :
   ils doivent installer le nouveau à la main une fois. Prévois le message ou la procédure.
3. **Gel des mises à jour (non corrigé).** `index.sha256.sig` est signé pour le tag fixe
   `noelcraft-prism-index`, sans date. Un serveur peut resservir un ancien catalogue signé
   indéfiniment. Les versions ne reculent pas (on n'installe que plus récent), mais un gel passe
   inaperçu.
   Il faut que l'outil de publication, qui n'est pas dans ce dépôt, signe une date ou un numéro
   de séquence avec le catalogue. Le launcher refuserait alors un catalogue plus ancien que le
   dernier vu, ou trop vieux.
   Attention : le wrapper Prism lit le même `index.json` (tableau au format GitHub). Ajoute
   plutôt un fichier signé à côté que de changer ce format.
4. **Windows.** Le code réservé à Windows (`place_staged` → `installer::after_update`) n'a pas
   été compilé. Lance une compilation Windows (`gh workflow run checks --ref ely-download -f
   windows=true`, voir `docs/ci-runners.md`) ou compile sous Windows.
   Vérifie aussi en vrai qu'un `horizon-launcher.exe --version` lancé depuis
   `.launcher-update/<pid>-<nonce>/unpacked/` répond bien.
5. **Tests en conditions réelles** sur Windows et Linux, avec un compte Ely.by :
   - première installation ;
   - mise à jour du jeu (dossier joueur conservé) ;
   - mise à jour du launcher puis redémarrage, qui doit lancer Noelcraft et non Horizon ;
   - hors ligne avec une version installée ;
   - hors ligne avec seulement le client extrait ;
   - téléchargement coupé en route ;
   - `.tar.gz` sous Linux ;
   - reprise d'un ancien `.local/ely-player` ;
   - nettoyage des anciennes versions, avec réglage activé et désactivé.
6. **Test déjà cassé.**
   `backend::tests::prepared_versions_get_what_the_asset_store_adds_without_preparing_again`
   échoue depuis `d1699753` (« prepare: package exporter sources and fetch the asset index ») :
   `crates/horizon-prepare/src/artifacts.rs` journalise maintenant « Reusing the 9.9 version
   JSON imported before » entre les lignes attendues. Décide si le journal ou le test a raison.
7. **Traductions.** Les textes ajoutés dans `ely_gui.rs` sont en français en dur, comme le reste
   du fichier. `CLAUDE.md` demande `tr()` / `trf()` dans le launcher : à trancher pour tout le
   panneau Ely.by.
8. **Améliorations possibles.**
   - `bring_up_to_date` n'a pas de test, car il appelle le réseau directement : l'injection du
     catalogue et des installateurs le rendrait testable.
   - `plays_after_start` désactive la mise à jour du launcher pour toute la vie du processus
     redémarré, pas seulement pour la première partie.

Lance les tests du launcher dans un dossier temporaire, jamais sur les données d'un joueur :
`python3 tools/pr_ready.py` le fait, ou à la main dans `launcher/` :
`HORIZON_LAUNCHER_HOME`, `HORIZON_HOME`, `XDG_DATA_HOME`, `XDG_CONFIG_HOME`… pointés vers un
`mktemp -d`, puis `cargo test --locked --lib --bins`. Sous Linux, la liaison de GPUI demande
`libxkbcommon-dev` et `libxkbcommon-x11-dev`.
