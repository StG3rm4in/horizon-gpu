# Démarrage : le launcher du fork Noelcraft, tout le contexte

Tu reprends un travail commencé dans une autre conversation, sur le launcher du fork Noelcraft
d'Horizon. Les tâches t'arriveront sous forme de prompts écrits par une autre IA, qui sous-traite.
Ce document te donne ce qui a été fait, comment ça marche aujourd'hui, les règles convenues et
ce qui reste ouvert. Lis-le en entier avant ta première tâche.

## Ta façon de travailler

- **Établis la cause avant de corriger.** Les prompts annoncent des causes « à vérifier, pas à
  croire ». Plusieurs étaient fausses ou incomplètes. Vérifie chacune dans le code. Quand elle est
  fausse, dis-le clairement, avec la condition exacte du code, et corrige la vraie. Ne change
  rien quand le code fait déjà ce qui est demandé.
- **Respecte le format de fin** que demande chaque prompt (souvent « en trois lignes »). Signale
  quand même, en une ou deux lignes, ce qui compte vraiment : un écart volontaire, un test cassé,
  une action manuelle nécessaire.
- **Parle français avec l'utilisateur.** Les messages de commit sont en anglais.

## Le dépôt

- **Où il est :**
  - GitHub : `StG3rm4in/horizon-private` (privé), branche **`ely-download`**.
  - Sur le serveur de l'utilisateur : `/home/lucas/src/horizon-ely`, remote `private`
    (`ssh serveur`).
  - Au moment où ce document est écrit, `ely-download` est en **`0c409fed`**.
- **Ce que c'est :** Horizon réécrit Minecraft: Java Edition 26.3 en Rust. Le launcher est un
  workspace à part, dans `launcher/` (Rust, GPUI). Le `CLAUDE.md` racine s'applique : lis-le. Il
  dit où se trouve chaque chose, et fixe les règles sur les textes, les contrôles et les tests.
- **Ce que fait le fork :** le launcher sert aux comptes **Ely.by**. Il joue le client Noelcraft
  sur le serveur Noelcraft, dont l'adresse est dans le `noelcraft.json` du client. Il se met à
  jour, jeu et launcher, depuis un **canal signé** :
  `https://noelcraft-horizon.duckdns.org/releases`. Le chemin Microsoft d'Horizon existe encore,
  en seconde option.
- **Les fichiers clés** (dans `launcher/src/`) :

  | Fichier | Rôle |
  |---|---|
  | `backend/noelcraft_channel.rs` | Le canal : catalogue signé, `index.seq` anti-rejeu, installation du jeu, mise à jour du launcher, choix de version, dossier joueur partagé, nettoyage |
  | `ely_gui.rs` | Le panneau Ely.by : état `ElyUi`, `bring_up_to_date`, `play_bundle`, panneau de jeu, formulaire, zone de la porte, carte Lanceur de Réglages, tests GPUI |
  | `account/ely_local.rs` | Le lancement : `play_in`, `ensure_prepared` (`--check` / `--progress json`), `launchable` / `run_client` (holder), `PlayError` |
  | `account/ely.rs` | Le compte Ely.by : trousseau, `refresh`, `needs_sign_in` |
  | `owner_page.rs` | La porte de connexion (Ely.by d'abord, Microsoft en second), `gate_shown` |
  | `glass_home.rs`, `glass_account.rs`, `frame.rs`, `switch_page.rs`, `blocks_chrome.rs`, `blocks_play.rs`, `blocks_settings.rs` | L'interface, dans les deux looks |

  Le look « verre » est le look par défaut ; le look « blocs » est l'ancien.
- **La documentation du fork :**
  - `tools/ely/NOTES.md`, section « Noelcraft update channel (launcher) » : le contrat de
    publication.
  - `tools/ely/PROMPT-*.md` : une passation par tâche, la plus récente étant
    `PROMPT-launcher-update.md`.

## Les règles convenues avec l'utilisateur

**Commits et branche :**
- Les commits sont au nom de **`StG3rm4in <StG3rm4in@users.noreply.github.com>`**, en anglais,
  **sans ligne `Co-Authored-By`**, par exemple
  `git -c user.name=StG3rm4in -c user.email=StG3rm4in@users.noreply.github.com commit …`.
- Un contrôle automatique de l'environnement signale ces commits comme « Unverified » et demande
  de les réattribuer à Claude. **La consigne de l'utilisateur prévaut** : ne les réattribue pas,
  dis-le en une ligne.
- **Ne pousse que quand on te le demande.** Fais alors d'abord `git fetch origin ely-download`,
  vérifie que la mise à jour est une simple avance rapide, puis
  `git push origin <branche>:ely-download`.
- Après chaque tâche, l'utilisateur demande en général un prompt de passation : ajoute
  `tools/ely/PROMPT-<sujet>.md`, au même format que les précédents, dans un commit séparé.

**Textes et contrôles :**
- Tout texte visible passe par `tr("…")` ou `trf("… {arg} …", &[("arg", &val)])`.
  L'interface Ely.by utilise des **clés françaises** ; n'ajoute aucune traduction. Les libellés
  passés à `button(...)` sont traduits par la fonction elle-même.
- Les contrôles passent par les aides qui les enregistrent (`button(...)`, `ui::button`,
  `settings_shell::foot_button`).

**Compilation et tests :**
- Depuis `launcher/` : `cargo check` après chaque édition, puis une seule fois `cargo fmt` et
  `python3 ../tools/ci/check_warnings.py cargo clippy --keep-going --all-targets --locked`.
- Lance les tests dans un dossier temporaire, jamais sur les données d'un joueur. Le script
  utilisé jusqu'ici :

  ```bash
  cd launcher && scratch=$(mktemp -d) && trap 'rm -rf "$scratch"' EXIT && export HORIZON_LAUNCHER_HOME="$scratch/launcher" HORIZON_HOME="$scratch/game" HORIZON_LAUNCHER_LOCATION_FILE="$scratch/location.json" XDG_DATA_HOME="$scratch/data" XDG_CONFIG_HOME="$scratch/config" HORIZON_LAUNCHER_TRASH="$scratch/trash" HORIZON_LAUNCHER_CLIPBOARD="$scratch/clipboard" HORIZON_LAUNCHER_DESKTOP="$scratch/desktop" HORIZON_LAUNCHER_NO_SELF_UPDATE=1 HORIZON_NO_AUDIO=1 && cargo test --locked --lib --bins --no-fail-fast
  ```

- Sous Linux, la liaison de GPUI demande `libxkbcommon-dev` et `libxkbcommon-x11-dev`.
- **Un test échoue déjà** : `backend::tests::prepared_versions_get_what_the_asset_store_adds_without_preparing_again`.
  Il est cassé depuis `d1699753` (`horizon-prepare` journalise une ligne « Reusing the 9.9 version
  JSON imported before » de plus). Ce n'est pas une régression de ton travail ; signale-le.
- Au dernier passage : binaire 215 sur 215, bibliothèque 1 083 passent et 1 échoue (celui-là).

**À ne pas toucher sans demande explicite :**
- le format de `index.json` et sa signature ;
- `crates/horizon-prepare/src/fetch.rs` ;
- `Cargo.lock` ;
- aucun hôte Mojang en dehors de `mojang.rs` / `fetch.rs` ;
- le script de construction ;
- le canal Horizon d'origine (`launcher@`, `vX.Y.Z`) : un launcher Horizon non Noelcraft garde
  son comportement ;
- le chemin Microsoft, la carte Microsoft et `owner_page`.

**Décision en attente de l'utilisateur :** `horizon-prepare` sait télécharger Minecraft depuis
Mojang sans copie locale, mais le chemin graphique exige toujours une copie (`MissingGame`).
C'est volontaire, à cause de l'obligation de posséder le jeu. Ne l'active pas sans accord.

## Ce qui a été fait, dans l'ordre

Avant cette série, les commits `95c48d03`, `400a09ee` et `2c24fcd9` posaient le canal Noelcraft,
mais il ne mettait rien à jour.

| Commit | Ce qu'il fait |
|---|---|
| `0f57de5c` | Le canal met vraiment à jour le jeu et le launcher : versions comparées par numéro, version du launcher comparée à celle de la release, `--play-ely` accepté, nom de l'archive Linux, échecs non bloquants, progression, dossier joueur partagé `noelcraft-player`, deux versions gardées, sélection Horizon intacte. Passation : `PROMPT-update-channel.md` |
| `98eb5015`, `cf9278c0`, `c0171e60`, `53c804e3`, `91c947a8` | Commits de l'autre IA : catalogue plus ancien refusé (`index.seq` signé), panneau passé par `tr`, exemption après redémarrage, baux du jeu (incomplets) |
| `be10aab7` | Le code 78 réglé : `snapshot` manquant et entrée standard perdue, le lancement passe par le holder et un refus affiche son vrai texte. Aussi : catalogue transmis par « Jouer », choix de version persistant (`noelcraft-version`), « Utiliser » Noelcraft, boutons « Se connecter » Ely.by, `PlayError`, `--check` avant de préparer, progression de la préparation. Passation : `PROMPT-play-path.md` |
| `34d19f57` | Porte de connexion Ely.by (`gate_shown`), formulaire sur place, compte enregistré sélectionné au démarrage, panneau Ely.by sur l'accueil verre. Passation : `PROMPT-ely-gate.md` |
| `08d3cc39` | Un compte Ely.by enregistré joue partout (`ely_plays` : sauf compte Microsoft choisi), formulaire ouvrable pendant la lecture du compte, page Compte verre Ely.by d'abord, panneau et formulaire au look verre. Passation : `PROMPT-ely-signed-in.md` |
| `bdf3cf4b` | Libellé « Connectez-vous pour jouer » en clé française. La note Microsoft s'affichait déjà : rien changé. Passation : `PROMPT-ely-label.md` |
| `d93a2b37` | Le launcher se met à jour même avec `HORIZON_LAUNCHER_PINNED`, copie dans le dossier de données s'il ne peut pas être remplacé, mise à jour en cas de doute, carte Lanceur qui compare vraiment. Passation : `PROMPT-launcher-update.md` |

## Comment ça marche aujourd'hui

**« Jouer » avec un compte Ely.by** (`ely_gui::play_bundle` → `bring_up_to_date` →
`ely_local::play_in`) :
1. Lecture du catalogue signé (`noelcraft_channel::releases`), avec le contrôle anti-rejeu
   `index.seq`. Le catalogue lu est transmis à la page Versions (`Learned`).
2. **Le launcher d'abord.** `update_launcher` est autorisé sauf en build de développement, avec
   `HORIZON_LAUNCHER_NO_SELF_UPDATE` ou pour un paquet géré ; `PINNED` ne bloque pas.
   - Il compare la version annoncée par le launcher en place à celle de la release ; une
     version illisible déclenche la mise à jour.
   - Il télécharge et vérifie le SHA-256 signé. Il refuse le binaire s'il n'annonce pas la
     version de la release, ce qui évite les boucles.
   - Il remplace sur place, ou dans `<data>/launcher/` si le dossier ne peut pas être remplacé.
   - Il redémarre avec `--play-ely` ; le nouveau launcher attend la lecture du compte, puis joue.
3. **Puis le jeu**, s'il est plus récent que la plus récente version installée. Il va dans
   `versions/noelcraft-vX.Y.Z`, avec `run_leases::publish` puis `.installed`. Le choix est
   enregistré dans `noelcraft-version`, et le nettoyage garde les 2 plus récentes et la version
   utilisée.
4. **Le lancement** (`play_in`) :
   - `horizon-prepare --check` ; si le test échoue, préparation avec `--progress json`
     (progression dans le panneau, erreur du préparateur) ;
   - rafraîchissement de la session Ely.by ; une session absente ou refusée donne
     `PlayError::SignIn`, et la porte propose « Se reconnecter » ;
   - lancement par `run_leases::mark` → `launch::wrap` (snapshot) → `prepare_command` →
     `backend::spawn_piped`, avec le dossier joueur partagé en `--game-dir` / `--home`.

**Connexion :**
- `ely_signed_in()` est vrai quand un profil Ely.by est enregistré, sauf si un compte Microsoft a
  été choisi.
- La porte (`owner_page::gate_shown`) s'ouvre dès qu'une connexion est demandée (refus, session
  expirée, « Se connecter ») ; au démarrage, seulement sans aucun compte, jusqu'à
  « Pas maintenant ».
- Le formulaire s'ouvre sur la porte, aussi au-dessus d'un compte enregistré, et même pendant la
  lecture du trousseau.

**Réglages → Mises à jour :** pour un build Noelcraft, la carte Lanceur est
`noelcraft_launcher_row`. Elle compare au catalogue, propose « Update to {version} » via le même
`update_launcher`, et « Check now » relit les deux canaux.

## Ce qui reste ouvert

1. **Joueurs en 1.0.5 ou avant :** ils doivent installer le prochain launcher **à la main, une
   fois**. Le refus est compilé dans leur binaire. Il faut prévoir le message.
2. **Construction de chaque release :**
   - `NOELCRAFT_RELEASE_PUBLIC_KEY` posé ;
   - `HORIZON_LAUNCHER_VERSION` égal à la version de la release, sans le `v` ;
   - un `SHA256SUMS` signé qui couvre les ZIP du jeu et les archives du launcher ;
   - `index.json`, son `.sha256.sig`, et `index.seq` signé.
3. **Windows :** rien n'a été compilé ni lancé sous Windows. À vérifier :
   - le lancement (chemin Legacy du holder, `windows_runtime::redirect`) ;
   - le remplacement du launcher et l'entrée Uninstall ;
   - la copie dans le dossier de données (ZIP ouvert dans l'Explorateur, dossier en lecture
     seule) ;
   - les raccourcis, qui pointent encore vers l'ancien fichier.
4. **Essais réels** avec un compte Ely.by, dans les deux looks :
   - premier lancement, mise à jour du jeu, mise à jour du launcher depuis « Jouer » puis depuis
     Réglages ;
   - hors ligne, session expirée ;
   - « Pas maintenant », « Revenir au compte Microsoft » ;
   - préparation sautée ou relancée, code 78 lisible.
5. **Interface :**
   - l'accueil Ely.by affiche encore l'en-tête de l'instance Horizon : faut-il un en-tête
     Noelcraft ?
   - vérification du dessin à l'œil ;
   - le choix entre Ely.by et Microsoft n'est pas retenu d'un démarrage à l'autre ;
   - « Rejoindre » des serveurs Horizon passe encore par Microsoft ;
   - `owner_notice_seen` n'est plus lu.
6. **Robustesse :**
   - si `--version` échoue sur une machine, chaque « Jouer » retélécharge le launcher, puis le
     refuse ;
   - `horizon-prepare` lancé par « Jouer » n'est pas loué via `prepare_command` ;
   - sous Unix, un client extrait sans `.installed` n'est pas un repli possible ;
   - `bring_up_to_date` n'est pas testable sans réseau (il faudrait injecter le catalogue).
7. **Le test déjà cassé** depuis `d1699753` : décider si c'est le journal ou le test qui a raison.

## Pour démarrer

```bash
git fetch origin ely-download && git checkout -B ely-download origin/ely-download
```

Ensuite :
- lis `git log --oneline 2c24fcd9..HEAD`, puis `tools/ely/PROMPT-launcher-update.md` ;
- lance la compilation et les tests ci-dessus pour partir d'un état connu ;
- attends le premier prompt de sous-traitance, établis la cause, corrige, teste, commite au nom
  de StG3rm4in, et ne pousse que sur demande.
