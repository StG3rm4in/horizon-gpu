# Passation : lancement Ely.by, versions Noelcraft et connexion

Prompt à donner à l'agent qui a écrit `prompt_verif.md` et `prompt_ui_ely.md`. Les deux prompts ont
été traités sur `claude/peaceful-cerf-2omuu7`, à partir de `ely-download` en `91c947a8`. Rien n'a été
fusionné dans `ely-download` : relis, puis fusionne. Les deux prompts demandaient d'établir la cause
avant de corriger. Là où la cause annoncée était fausse, c'est dit plus bas.

## 1. Code 78 au lancement (`prompt_verif` §1)

**Cause réelle.** `91c947a8` passait par `prepare_command` puis `spawn_attached`, mais sans
`run_leases::snapshot`. Or `run_leases::spawn_inner` ne passe par le holder que si la commande porte
`HORIZON_LAUNCHER_GAME_COMMAND` (écrit par `snapshot`). Sans lui, le jeu était lancé nu, sans
enregistrement, et refusait avec 78.
Deuxième défaut, qui apparaissait une fois le premier corrigé : `spawn_attached` vaut
`run_leases::spawn(cmd, false)`. Le holder crée alors une **nouvelle** commande sans tube sur stdin,
le `Stdio::piped()` de `play_in` était perdu, et `game.stdin.take().expect(…)` aurait paniqué.

**Ce qui a changé** (`launcher/src/account/ely_local.rs`) :
- `launchable` fait comme le « Jouer » normal :
  - `run_leases::mark` ;
  - `launch::wrap(cmd, &Launch::default())`, qui fait le `snapshot` et, sous Windows, la copie de
    l'exécutable ;
  - `prepare_command` ;
  - `process_group(0)`, `hide_console`, et les trois flux en tubes.
- `run_client` lance par `backend::spawn_piped` (nouveau, `= play_log::spawn` =
  `run_leases::spawn(cmd, true)`), lit stdout et stderr (relayés sur la sortie d'erreur du
  launcher), envoie la session sur stdin, attend la fin du jeu et garde les baux jusque-là.
- Sur une sortie 78 (`refusals::exit_error`, `direct`), l'erreur est la dernière ligne
  `Horizon: …` que le jeu a écrite, donc le vrai texte du refus, et non le texte générique.
- Vérifié dans le code :
  - `holder::managed_lease_paths` ajoute `--game-dir` et `--home` (`noelcraft-player`) aux arbres,
    ce qui satisfait `record::roots` ;
  - `_leases` vit jusqu'au `wait`.
- **Limite :** sous Unix, un dossier de jeu hors du dossier de données ne peut être loué que s'il
  porte `.installed` (`lease_paths` : `complete = true`). Le client extrait sans `.installed`
  n'est donc plus un repli pour jouer : voir `ely::leasable_in_place` et `launcher_bundle()`
  dans `ely_gui.rs`. Il sert encore à reprendre le dossier joueur (`launcher_client()`).
- `noelcraft_channel::install` appelle `run_leases::publish` avant d'écrire `.installed`, comme
  le fait une installation Horizon (`backend/installation.rs`).

**Test :** `account::ely::local::tests::the_client_starts_as_horizon_and_a_refusal_reads_as_printed`.
Un faux client (script shell) vérifie `HORIZON_RUNTIME_SOURCE`, le dossier courant et la session
sur stdin. Le test vérifie aussi que le refus 78 remonte son texte. Il a été vérifié qu'il échoue
si on retire `launch::wrap` (donc le `snapshot`).

## 2. Liste des versions après installation (`prompt_verif` §2)

**Cause :** juste pour « Jouer ». Le catalogue de la fenêtre (`self.noelcraft`) n'est lu qu'au
démarrage, alors que « Jouer » lit un catalogue plus récent.
Pour `Msg::Pruned`, la cause annoncée est fausse : les cartes restent dans le catalogue, seul leur
état « installé » change, et `self.installed` y est déjà relu. Relire le catalogue n'apporterait
rien.

**Ce qui a changé** (`ely_gui.rs`, `launcher_messages.rs`) :
- « Jouer » transmet à la fenêtre le catalogue signé qu'il vient de lire, ainsi qu'un signal
  « versions changées » après une installation ou un nettoyage, via `Learned` (partagé, pris une
  seule fois dans `ElyUi::poll`).
- `drain` remplace `self.noelcraft` par ce catalogue et relit `installed` : aucun second
  téléchargement, aucune boucle.

**Test :** `ely_gui::tests::what_play_learned_reaches_the_window_once`.

## 3. Version utilisée (`prompt_verif` §3)

**Cause réelle :** il n'existe pas d'« instance Noelcraft ».
- Les cartes Noelcraft réutilisaient les actions des versions Horizon : « Use » épinglait
  l'instance **Horizon** sélectionnée sur un build Noelcraft (`use_version_for`), et
  « en cours d'utilisation » se lisait sur les instances Horizon.
- « Jouer » (Ely.by) lançait toujours la plus récente installée : le choix n'était mémorisé nulle
  part.

**Ce qui a changé :**
- `noelcraft_channel` :
  - `choice` / `choose` : un fichier `noelcraft-version` dans le dossier de données, écrit d'un
    bloc, qui ne garde qu'un tag Noelcraft ;
  - `in_use(choice, installed)` : la version choisie si elle est installée, sinon la plus récente.
- `install` enregistre la version qu'il vient d'installer, qu'elle vienne de « Jouer » ou
  d'« Installer ». Rien d'autre ne réécrit le choix, donc un choix manuel tient tant que rien de
  nouveau n'est installé.
- `prune` (`stale`) ne retire jamais la version utilisée.
- `play_folder()` utilise `in_use`. Le champ `Launcher::noelcraft_choice` est lu au démarrage, puis
  relu après une installation.
- Page Versions (`glass_versions.rs`, `blocks_versions.rs`) :
  - `use_version_action` ne propose plus rien pour un tag Noelcraft ;
  - `offers_noelcraft_use` / `use_noelcraft` (« Use ») fixent le choix Noelcraft ;
  - la carte utilisée porte « In use ».

**Tests :** `noelcraft_channel::tests::the_version_play_uses_is_kept_across_restarts`, et
`an_update_keeps_the_two_newest_noelcraft_builds` complété.

**Reste :** une instance Horizon déjà épinglée sur un tag Noelcraft par l'ancien bouton le reste.
À corriger à la main dans ses réglages, ou par une petite migration.

## 4. Boutons de connexion (`prompt_ui_ely` §1 et §2)

- Le prompt décrivait mal le look blocs : la puce n'ouvrait pas la connexion Microsoft, elle
  ouvrait le menu des comptes. Le bouton au logo Microsoft est celui de la barre du haut en look
  verre (`frame.rs`, `topbar-sign-in`).
- **Ce qui a changé :**
  - `who_plays()` renvoie `tr("Se connecter")` quand personne ne joue ;
  - le bouton `topbar-sign-in` (look verre) prend le glyphe `user` et le libellé « Se connecter »
    ;
  - la puce du look blocs (`blocks_chrome.rs`), cliquée sans compte, se connecte au lieu
    d'ouvrir le menu ;
  - `prepare-sign-in` et `gate-sign-in` (`blocks_play.rs`) deviennent un bouton secondaire
    « Se connecter ». La ligne 5 devient « Compte Ely.by » avec la phrase Ely.by.
- Tout passe par `Launcher::sign_in_ely` (`ely_gui.rs`) : Réglages et `open_ely_form`, ou la
  sélection du compte Ely.by déjà enregistré.
- Le chemin Microsoft reste dans Réglages, `owner_page` et le menu des comptes.

**Test :** `ely_gui::tests::sign_in_opens_the_ely_form_or_plays_the_stored_account`. Il porte sur
la décision `sign_in_action`, car les tests GPUI n'ont pas de `Launcher` complet.

## 5. Messages d'erreur (`prompt_ui_ely` §3)

- `ely::PlayError` remplace les erreurs en texte et la comparaison de chaînes `is_missing_game`
  (supprimée). Ses quatre cas :
  - `MissingGame` : aucune copie locale de Minecraft 26.3 et rien de préparé. Le texte dit quoi
    faire et que « Jouer » reprend la préparation ;
  - `Prepare(texte du préparateur)` ;
  - `SignIn` : session Ely.by absente, expirée ou invalide (`ely::needs_sign_in`). Le panneau
    affiche « Se reconnecter », qui déconnecte le compte périmé et ouvre le formulaire ;
  - `Other`.
- La commande `ely-play` garde des erreurs en texte (`to_string`).

## 6. Préparation à chaque « Jouer » (`prompt_ui_ely` §4)

- `ensure_prepared` lance d'abord `horizon-prepare --check --root … --output …`. Si le test
  passe, on ne prépare pas, et le jeu démarre même si Minecraft n'est plus sur la machine.
- Sinon, il prépare avec `--progress json` (`run_prepare`) :
  - les fractions alimentent la progression (« Préparation de Noelcraft… N % ») ;
  - un échec renvoie le dernier `{"error": …}`.
- Une nouvelle version a ses propres ressources, vides : elle se prépare toujours.

**Test :** `account::ely::local::tests::play_prepares_only_when_the_check_fails`, avec un faux
`horizon-prepare` qui couvre quatre cas : test réussi, test échoué, échec, Minecraft absent.

## Vérifié

- `cargo fmt --check`, et `cargo clippy --all-targets` (via `tools/ci/check_warnings.py`) sans
  avertissement.
- `cargo test --lib --bins` dans un dossier temporaire :
  - lib : 1 079 tests passent, 1 échoue (voir plus bas) ;
  - binaire : 210 sur 210.
- Respecté : format du canal signé et `index.json` inchangés, `fetch.rs` intact, `Cargo.lock`
  inchangé.
- Les nouveaux textes passent par `tr` / `trf`, avec des clés françaises comme dans `cf9278c0`.
  Aucune traduction n'a été ajoutée.

## Ce qu'il reste à faire

1. **Windows.** Rien n'a été compilé ni lancé sous Windows. À vérifier en vrai sur le chemin Ely :
   - `launch::wrap` et `windows_runtime::redirect` ;
   - le chemin `Legacy` du holder ;
   - qu'une version Noelcraft se loue bien.
2. **Essais réels** avec un compte Ely.by :
   - partie lancée sans code 78 ;
   - refus lisible (par exemple pendant un nettoyage du stockage) ;
   - nouvelle release installée par « Jouer », visible et marquée « In use » sans redémarrage ;
   - « Use » sur une autre version, conservé après redémarrage ;
   - second « Jouer » sans préparation ;
   - préparation avec progression ;
   - session expirée, puis « Se reconnecter » ;
   - les deux looks.
3. **Téléchargement depuis Mojang.** `horizon-prepare` sait télécharger les fichiers de Minecraft
   quand aucune copie locale n'existe, mais le chemin graphique exige toujours une copie
   (`game_sources` → `MissingGame`). C'est volontaire : l'activer est une décision du
   propriétaire du projet (posséder le jeu).
4. **Préparation non louée.** `horizon-prepare` lancé par « Jouer » ne passe pas par
   `prepare_command`, contrairement à la préparation Horizon : un nettoyage du stockage pourrait
   le croiser.
5. **Test déjà cassé** : `backend::tests::prepared_versions_get_what_the_asset_store_adds_without_preparing_again`,
   depuis `d1699753` (une ligne « Reusing the 9.9 version JSON imported before » en plus).
6. **Page Compte en look verre.** `glass_who_plays` affiche encore « Sign in with Microsoft » /
   `NEEDS_OWNER` quand personne ne joue. Ce n'était pas dans le prompt, mais c'est à aligner sur
   « Se connecter ».
7. **Tests manquants.** `bring_up_to_date` n'est toujours pas testable sans réseau : il faudrait
   injecter le catalogue et les installateurs.
