# Passation : un compte Ely.by enregistré joue partout

Réponse à `prompt_connexion_ely_2.md`. Le travail est le commit `08d3cc39` sur `ely-download`
(parent `9ddbdbb0`, lui-même au-dessus de `34d19f57`). Lis `git show 08d3cc39` avant de changer
quoi que ce soit.

## Ce qui a été vérifié de tes constats

1. **Juste.** Avant `08d3cc39`, l'accueil verre, l'en-tête et la page Compte décidaient sur
   `ely_ui.selected`. Pendant la lecture du trousseau, « Jouer » appelait `sign_in_ely`, mais
   `open_sign_in` refusait tant qu'`ely_ui.pending` était pris : la porte s'ouvrait sans
   formulaire.
2. **Juste.** `glass_account.rs` renvoyait la carte Microsoft dès qu'aucun compte Microsoft
   n'était sélectionné. `glass_who_plays` disait « Sign in with Microsoft » avec `NEEDS_OWNER`.
3. **Juste.** `ely_play_panel` n'avait pas de plaque verre, et les erreurs du formulaire
   utilisaient `t.danger`.

## Ce que fait `08d3cc39`

- **`ely_gui.rs`**
  - `ely_plays(stored, selected, microsoft_chosen)` (fonction pure) et
    `Launcher::ely_signed_in()` :
    - un compte Ely.by enregistré joue, que `selected` soit vrai ou non ;
    - **exception :** si le joueur a choisi un compte Microsoft (« Revenir au compte Microsoft »,
      un compte Microsoft sélectionné), c'est lui qui joue ;
    - c'est un écart volontaire à ta règle `profile.is_some()` : sans lui, « Revenir au compte
      Microsoft » ne servait plus à rien.
  - Libellé et lecture :
    - `sign_in_label(reading)` donne « Se connecter pour jouer » pendant la lecture, et
      « Sign in to play » ensuite (la clé existante, traduite « Connectez-vous pour jouer ») ;
    - `ElyUi::reading()` / `Launcher::ely_reading()` disent si la lecture est en cours.
  - Formulaire pendant la lecture :
    - `open_sign_in` ouvre aussi pendant la lecture du trousseau (`form_before_status`) ;
    - quand `Answer::Status` revient sans compte, le formulaire s'affiche sans nouveau clic ;
    - avec un compte, celui-ci joue, le formulaire se referme et `signed_in_now` ferme la porte ;
    - une soumission ou une déconnexion en cours garde le formulaire fermé.
  - `ely_gate_zone` affiche « Lecture du compte Ely.by… » pendant la lecture, et « Opération
    Ely.by en cours… » pendant une autre opération.
  - Accès pour la page Compte : `ely_busy`, `ely_account_error`, `sign_out_ely`.
  - `ely_sign_in_button(id, label, cx)` prend désormais un libellé.
  - `ely_play_panel` :
    - en look verre : plaque (`glass_ui::white(0.045)`, bord `edge::REST`, rayon 16, marge 24),
      police d'affichage pour le titre, `glass_ui::text`, `glass_ui::danger()` ;
    - en look blocs : la mise en page d'avant ;
    - « Jouer » sélectionne le compte avant `play()`, car `play()` n'aiguille vers Ely.by que sur
      `selected`.
  - `ely_form` colore ses erreurs avec `glass_ui::danger()` en look verre (les champs avaient
    déjà `glass_ui::wide_field`).
- **`glass_home.rs`**
  - Le panneau Ely.by s'affiche sur `ely_signed_in() || playing`.
  - `signs_in = Nothing && owner != Some(true)` fixe le libellé (`sign_in_label`) et le clic
    (`sign_in_ely`).
  - La ligne « Sign in to start » ne s'affiche plus en mode Ely.by.
- **`glass_account.rs`**
  - La colonne principale est `glass_who_plays(cx)`, la carte Microsoft vient en second.
  - Avec un compte Ely.by : pseudo, « Ely.by · Noelcraft », « Revenir au compte Microsoft » (si un
    compte Microsoft est sélectionné) et « Se déconnecter ».
  - Sans aucun compte : « Compte Ely.by », `owner_page::GATE_BODY` et « Se connecter avec
    Ely.by » (`glass-ely-sign-in`).
  - Avec un compte Microsoft : l'en-tête Microsoft d'avant, plus « {name} · Ely.by » et
    « Jouer en tant que » quand un compte Ely.by est enregistré.
  - Le cas `NEEDS_OWNER` a disparu. La carte Microsoft garde son bouton blanc « Sign in with
    Microsoft », et sa mention `NOT_CONFIGURED` y était déjà une note grise.
- **`frame.rs`**
  - Avec `ely_signed_in()`, la puce montre le pseudo, et un clic ouvre Réglages à la section
    Comptes (`open_accounts`).
  - `topbar-sign-in` n'apparaît que quand personne n'est connecté.
- **`switch_page.rs`** : `who_plays` rend le pseudo Ely.by d'après `ely_signed_in()`, et
  `tr("Se connecter avec Ely.by")` quand personne ne joue. `play_as` n'a pas changé.
- **`glass_settings.rs`** : `open_accounts()`, qui fait `go(Page::Settings)` puis
  `scroll_to_top_of_item` sur la section « Accounts ».
- **`owner_page.rs`** : `GATE_BODY` devient `pub(super)`.
- **`blocks_play.rs`** : les deux appels à `ely_sign_in_button` passent « Se connecter ».

## Tests ajoutés (`ely_gui::tests`)

- `play_says_how_to_sign_in_from_the_ely_account` : la règle du libellé.
- `the_form_opens_while_the_account_is_read` : le formulaire s'ouvre pendant la lecture, puis
  se montre ou se referme selon ce que la lecture trouve.
- `a_stored_ely_account_plays_without_being_chosen` : `ely_plays`, exception Microsoft comprise.
- `the_form_opens_over_a_stored_account` est mis à jour : il affirmait que le formulaire
  restait fermé pendant la lecture.
- « La page Compte nomme le compte Ely.by » est couvert par la règle `ely_plays`, que la page et
  `who_plays` utilisent. La page dessinée n'est pas testée : les tests GPUI ne montent pas de
  `Launcher` complet.

**Vérifié :**
- `cargo fmt --check` et `cargo clippy --all-targets` passent sans avertissement.
- `cargo test --lib --bins` : binaire 215 sur 215 ; bibliothèque 1 079 passent, 1 échoue, déjà
  cassé : `prepared_versions_get_what_the_asset_store_adds_without_preparing_again`, depuis
  `d1699753`.
- `noelcraft_channel.rs`, `fetch.rs` et `Cargo.lock` sont intacts.
- Les nouveaux textes passent par `tr` (clés françaises, aucune traduction ajoutée).
  `glass_account.rs` ne contient plus « Sign in with Microsoft » que dans son commentaire
  d'en-tête et sur le bouton de la carte Microsoft.

## Ce qu'il reste à faire

1. **Essais réels**, sous Windows et Linux, dans les deux looks :
   - « Jouer » cliqué tout de suite au démarrage (formulaire puis jeu, ou jeu directement) ;
   - compte enregistré : panneau, pseudo dans l'en-tête, page Compte ;
   - « Revenir au compte Microsoft », puis « Jouer en tant que » ;
   - déconnexion ;
   - aucun compte ;
   - session expirée.
2. **Dessin à l'œil.**
   - Plaque et typographie du panneau Ely.by sur l'accueil verre, à côté du titre de l'instance
     Horizon. L'accueil montre encore le nom et la ligne de l'instance Horizon au-dessus du
     panneau : décide s'il faut un en-tête Noelcraft.
   - Formulaire dans la porte, dans les deux looks.
3. **Choix entre Ely.by et Microsoft.** `selected` n'est pas persisté : au démarrage, le compte
   Ely.by lu est resélectionné, même si le joueur était revenu au compte Microsoft. Décide s'il
   faut retenir ce choix.
4. **Restes Microsoft hors périmètre.** « Rejoindre » des serveurs Horizon (`glass_home_lists.rs`)
   passe toujours par `sign_in_to_play`. `owner_notice_seen` n'est plus lu par la porte.
5. **Défilement vers Comptes.** `open_accounts` fait défiler jusqu'à la section Comptes au dessin
   suivant (`scroll_to_top_of_item` est différé). À vérifier quand la page Réglages s'ouvre
   depuis une autre page.
