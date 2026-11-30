# Passation : la mise à jour du launcher Noelcraft

Réponse à `prompt_maj_launcher.md` (un joueur en 1.0.5 reçoit le jeu 1.0.7, jamais le launcher
1.0.7). Le travail est le commit `d93a2b37` sur `ely-download` (parent `8165313a`). Lis
`git show d93a2b37` avant de changer quoi que ce soit.

## La cause

1. **Le launcher ne se remplaçait pas.** `noelcraft_channel::update_launcher` commençait par
   `if !super::self_update_allowed() … { return Ok(false) }`. Or `self_update_allowed()` est faux
   dès que le binaire est compilé avec `HORIZON_LAUNCHER_PINNED`, que ton script de construction
   pose. La mise à jour était donc abandonnée sans message, puis `bring_up_to_date` installait le
   jeu seul. Résultat : le jeu 1.0.7 dans la fenêtre du launcher 1.0.5.
2. **« Vérifier » mentait.** Le bouton ne lit que les releases du launcher Horizon
   (`check_updates` → `releases_and_updates`), qu'un build Noelcraft vide exprès
   (`owns_launcher`). `updates.launcher` restait donc `None`, et la carte affichait « à jour »
   sans rien comparer.

**Les autres hypothèses étaient fausses :**
- Le nom de l'asset : `launcher_asset()` donne bien `horizon-launcher-windows-x64.zip`, le nom
  publié.
- Le repli de `--version` : en cas d'échec, `in_place` retombait sur `VERSION` = 1.0.5, plus
  ancien que 1.0.7, ce qui aurait déclenché la mise à jour.
- `take_plays_after_start` : l'exemption n'est vraie qu'après un redémarrage avec `--play-ely`.

`cannot_replace_itself()` pouvait arrêter la mise à jour de la même façon, depuis un dossier en
lecture seule ou temporaire. Ce n'est pas prouvé pour ce joueur, mais c'est corrigé aussi.

## Ce que fait `d93a2b37`

- **`backend.rs`**
  - `self_update_allowed()` délègue à `self_update_allowed_with(development, pinned,
    switched_off)`. C'est la condition du **canal Horizon**, inchangée : `PINNED` le bloque
    toujours.
  - Nouvelles fonctions exposées : `noelcraft_owns_launcher`, `noelcraft_launcher_state`,
    `noelcraft_version_of`, `noelcraft_launcher_target`, `noelcraft_launcher_copy`, ainsi que
    `pub use LauncherState`.
- **`backend/noelcraft_channel.rs`**
  - `update_allowed(development, switched_off, managed)` est la condition du canal Noelcraft. Elle
    refuse un build de développement, `HORIZON_LAUNCHER_NO_SELF_UPDATE` et un paquet géré
    (`package_managed_launcher()`). Elle ne lit pas `PINNED`.
  - `launcher_is_current(Option<&str>, tag)` : une version illisible (`None`) n'est pas à jour.
    Dans le doute, le launcher se met à jour.
  - `LauncherState { Current, Behind(version) }` et `launcher_state` alimentent la carte de
    Réglages.
  - `destination(running, replaceable, data)` et `launcher_target()` :
    - si le launcher peut être remplacé là où il tourne, la mise à jour va dans ce fichier ;
    - sinon (`cannot_replace_itself()`), elle va dans `<data_dir>/launcher/<nom du binaire>`.
  - `copy_to_start()` : un build Noelcraft qui ne peut pas être remplacé là où il tourne démarre
    à la place sa copie du dossier de données, si celle-ci annonce une version au moins aussi
    récente.
  - `place_at` : sur place, c'est `place_staged` comme avant ; pour la copie, c'est
    `replace_binary`, après avoir créé le dossier.
  - `update_launcher` :
    - la condition est `update_allowed`, et seule une AppImage est encore ignorée ;
    - la cible est `launcher_target()` ;
    - le binaire téléchargé est toujours refusé s'il n'annonce pas la version de la release (pas
      de boucle de mises à jour) ;
    - le retour vaut `Ok(true)` dès qu'un launcher plus récent que **ce processus** est en place
      (posé par cet appel ou par une autre fenêtre), et la fenêtre redémarre alors dessus.
- **`ely_gui.rs`**
  - `bring_up_to_date` appelle toujours `update_launcher`, sans exemption, avant d'installer le
    jeu. `take_plays_after_start` a disparu ; `started_to_play` sert encore au lancement
    automatique après un redémarrage.
  - `restart_after_update(play)` démarre `noelcraft_launcher_target()`, avec `--play-ely` si la
    mise à jour vient de « Jouer », sans sinon.
  - `ChannelUpdate { Idle, Running(version, fraction), Failed(error) }`.
  - `noelcraft_launcher_row` est la carte Lanceur d'un build Noelcraft, dans les deux looks.
    Elle affiche la version en place (`VERSION`), puis :
    - « {version} available » et un bouton « Update to {version} » quand elle est en retard ;
    - « up to date » seulement quand la comparaison avec le catalogue l'a établi ;
    - rien si le catalogue n'a pas été lu ;
    - l'avancement pendant le téléchargement, et l'erreur en cas d'échec.
    - « Check now » relit à la fois le canal Horizon et le catalogue Noelcraft (`fetch_noelcraft`).
  - `update_noelcraft_launcher` lance `backend::update_launcher`, la même fonction que « Jouer ».
    Elle refuse pendant une partie ou pendant une autre mise à jour.
- **`backend/messages.rs`, `launcher_messages.rs`** :
  - `Msg::ChannelLauncherProgress` met à jour l'avancement ;
  - `Msg::ChannelLauncherDone(Ok(true))` redémarre sans jouer ;
  - `Ok(false)` relit le catalogue ;
  - `Err` affiche l'erreur.
- **`blocks_settings.rs`** : un build Noelcraft remplace `launcher` et `launcher_action` par
  `noelcraft_launcher_row`. Le look verre reçoit les mêmes valeurs par `Built`.
- **`startup.rs`** : après `cli::run()`, si `noelcraft_launcher_copy()` renvoie une copie, le
  launcher la démarre avec les mêmes arguments, puis quitte.
- **`main.rs`, `launcher_setup.rs`** : ajout du champ `channel_update`.

## Tests (`backend::noelcraft_channel::tests`)

- `a_launcher_behind_the_release_is_not_up_to_date` : 1.0.5 face à `noelcraft-v1.0.7` est
  `Behind("1.0.7")` ; 1.0.7 et 1.0.8 sont `Current`.
- `an_unreadable_launcher_version_updates` : une version `None` n'est pas à jour.
- `a_launcher_that_cannot_be_replaced_updates_into_the_data_folder` : la cible est
  `<data>/launcher/horizon-launcher.exe` si le dossier n'est pas remplaçable, le fichier lui-même
  sinon.
- `a_pinned_build_updates_from_the_noelcraft_channel` : `self_update_allowed_with(false, true,
  false)` est faux (le canal Horizon refuse un build épinglé), `update_allowed(false, false,
  false)` est vrai, et le développement, l'interrupteur et le paquet géré bloquent toujours.
- `a_launcher_is_current_from_the_release_version_on` est passé à la signature `Option`.

**Vérifié :**
- `cargo fmt --check` et `cargo clippy --all-targets` passent sans avertissement.
- `cargo test --bins` : 215 sur 215.
- Bibliothèque : 1 083 passent, 1 échoue, déjà cassé avant :
  `prepared_versions_get_what_the_asset_store_adds_without_preparing_again`, depuis `d1699753`.
- `grep -n PINNED launcher/src/backend.rs` : seul `self_update_allowed` le lit.
- Le format de `index.json`, la signature, `fetch.rs`, `Cargo.lock` et le script de
  construction sont intacts.

## Ce qu'il reste à faire

1. **Les joueurs en 1.0.5 (et toute version construite avant ce commit) doivent installer le
   prochain launcher à la main, une fois.** Le refus est compilé dans leur binaire, qui ne peut
   pas se remplacer seul. Ce n'est qu'à partir du launcher construit avec `d93a2b37` que les
   mises à jour se font toutes seules. Prévois le message.
2. **Construction de la prochaine release.** `HORIZON_LAUNCHER_VERSION` doit être égal à la
   version de la release (sans le `v`), sinon le launcher téléchargé est refusé. Et le
   `SHA256SUMS` signé doit couvrir les archives du launcher.
3. **Essais réels sous Windows :**
   - mise à jour 1.0.x vers 1.0.y depuis « Jouer », puis depuis Réglages ;
   - launcher lancé depuis un ZIP ouvert dans l'Explorateur (dossier temporaire), puis depuis
     un dossier en lecture seule : la copie va dans le dossier de données, et les démarrages
     suivants lui passent la main ;
   - `HORIZON_LAUNCHER_NO_SELF_UPDATE` posé ;
   - version illisible (antivirus).
4. **Raccourcis.** Quand la copie du dossier de données prend le relais, le raccourci ou le
   fichier d'origine reste ancien : chaque démarrage lance d'abord l'ancien, qui passe la main.
   Décide s'il faut aussi recréer le raccourci vers la copie.
5. **Échec silencieux restant.** Si `--version` échoue sur la machine (antivirus), chaque
   « Jouer » retélécharge le launcher, puis le refuse au contrôle de version. Ce n'est pas une
   boucle, mais c'est un téléchargement inutile à chaque fois. Envisage de mémoriser l'échec.
