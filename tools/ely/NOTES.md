# Ely.by port for Horizon 7f548a1617

Save the two patch scripts together. From a writable checkout run `python3 -I patch_ely_core.py ROOT`, with `ROOT` set to the clean target checkout or the generated Windows build tree. Generate the latter from `7f548a1617` with the Noelcraft overlay and existing CI packaging steps. The sample `client_v3.sh` names `65906193d4`, so substitute the target revision for this canary. Apply the patch before building and commit the resulting sources before `xtask package`, which archives preparer sources from `HEAD`. The script edits fork sources and adds the embedded discovery document. It does not use workspace-member ordering, the generated wrapper member or Noelcraft crate paths as anchors.

For Windows, extract the ZIP and place `ely_play.py` beside `horizon-client.exe` and `horizon-prepare.exe` in `noelcraft-client-win-x64`. Run from an interactive terminal.

    py -3 -I .\ely_play.py --server HOST:PORT

Use `--bundle DIR` if the runner lives elsewhere. `--prism-instance DIR` selects a specific instance folder and `--minecraft DIR` selects the official game directory; both are optional and a folder named explicitly is used even when incomplete. With neither, the runner only auto-picks a Prism instance or `.minecraft` that already holds the game, and otherwise lets the preparer download every pinned file from Mojang, resuming what an earlier run kept and checking each file against the pins. `--no-download` restores the import-only behaviour. Rust validates the pinned import and handles missing required libraries or assets. The runner checks Prism-managed Java in the selected Prism root and the default Prism root, or uses `--java-home DIR`. Java 25 is the target pin. Use a fresh extraction for each source-path acceptance test because Horizon shares verified import state under the bundle's `.local`. Resource preparation reads installed game files. The candidate's texture endpoints still allow skin images from `textures.minecraft.net` when referenced by a provider profile.

## Changes from the candidate

- The `AuthSession::new` anchor now includes `xuid: None`. The old constructor suffix also matched `AuthSession::parse` in the target. The Prism selection anchor now includes `= inputs`, matching the current chained expression in `GameFiles::with`. The official-local import edits the current server selection and fallback log as separate anchors. The candidate's identity replacement at `write_import_metadata` was removed. The other candidate anchors still matched in the supplied source.
- The player runner uses the packaged Windows companion executables and root lock file. It tries a matching Prism instance first and passes that instance to `--prism-dir`, then falls back to the official local layout, and passes neither when there is no game folder at all. It prepares before asking for credentials. It clears inherited preparation and session-file overrides and sends the Ely.by session JSON through the client's standard input. The HTTP 401 error fields gate the single hidden TOTP retry. [Ely.by authentication documentation](https://docs.ely.by/en/minecraft-auth.html)
- The core keeps the embedded provider discovery, the existing encrypted join and verify handshakes, and provider-key verification of the original encoded texture value. The Ely.by verify requests disable redirects in both the proxy and direct engine. The proxy emits a startup marker when online authentication uses Ely.by. The Ely.by join transport and HTTP errors avoid logging provider-supplied details. The Mojang and ordinary custom discovery branches retain their existing agents and error handling.
- `patch_ely_launcher.py` is deferred. The Windows canary uses the standalone runner.

## Noelcraft update channel (launcher)

With an Ely.by account, Play reads the signed catalogue at `noelcraft-horizon.duckdns.org/releases`
(`launcher/src/backend/noelcraft_channel.rs`), replaces the launcher when the newest release
publishes a newer one, then installs that release as `versions/noelcraft-vX.Y.Z` when it is newer
than the newest one there. What a release must hold for that to work:

- `index.json` with `index.sha256` signed for `noelcraft-prism-index`, and in each release
  `SHA256SUMS` signed for its tag (`vX.Y.Z`, major from 1), covering `horizon-windows-x64.zip`,
  `horizon-linux-x86_64.zip` and the launcher archives `horizon-launcher-windows-x64.zip` and
  `horizon-launcher-linux-x86_64.tar.gz`.
- The launcher in a release is built with `NOELCRAFT_RELEASE_PUBLIC_KEY` (which also turns off
  Horizon's own launcher updates for it) and with `HORIZON_LAUNCHER_VERSION` set to the release's
  version without the `v` (release `v1.0.1` → `1.0.1`). A launcher whose `--version` says anything
  older is refused before it goes in: it would be downloaded again at every start. The same build
  gets `HORIZON_MSA_CLIENT_ID=b0b614ff-1f45-4a7c-922c-fb5aeae9e881`, so the published launcher can
  sign in with a Microsoft account; the run-time variable still wins over it.
- The signature on `index.json` carries no date, so a server can keep serving an old signed
  catalogue: releases never go backwards, but nothing tells a frozen catalogue from a quiet one.
  Telling them apart needs the publisher to sign a date or a sequence number with the catalogue.

Every Noelcraft version plays in one shared folder, `noelcraft-player` in the launcher's data
folder; the first start takes over the player folder used last (a version's own
`.local/ely-player`, or the extracted client's). After an update the two newest versions stay;
an older one that still holds its own player files has them moved to `noelcraft-player-old/<tag>`.

## Linux tests

Two tests are added. No existing tests are edited.

- `horizon-client-render` — `skins::ely_texture_signatures_use_the_encoded_value_and_skip_the_placeholder`. `cargo test -p horizon-client-render --lib skins::ely_texture_signatures_use_the_encoded_value_and_skip_the_placeholder -- --exact`
- `horizon-server` — `proxy::auth::ely_discovery_routes_to_has_joined`. `cargo test -p horizon-server --lib proxy::auth::ely_discovery_routes_to_has_joined -- --exact`

The workspace was read-only. I inspected the source and compared candidate anchors in memory. Patch application, repeat-application rejection, generated-tree application, compilation and runtime behavior remain unverified. Windows local preparation with networking disconnected, the Noelcraft build and resource match, the real Ely.by canary, and the default Microsoft regression remain to be exercised.

## Live checks carried over from TESTS-ely.md

- Confirm `POST /session/join` accepts `accessToken`, undashed `selectedProfile` and the signed hexadecimal `serverId`. Record success and refusal statuses and whether `selectedProfile` is required. Confirm `GET /session/hasJoined` accepts `username` and `serverId`, returns the `id`, `name` and `properties` the proxy expects, and refuses wrong hashes, missing joins and expired or wrong-provider sessions. Check support and enforcement for `ip` separately on the direct engine.
- Confirm the authenticated identity survives encrypted login and proxy forwarding, an unlisted UUID is refused, provider outage fails closed and ordinary chat works with secure profiles disabled.
- Confirm HTTPS DER key availability, SPKI format and SHA1withRSA over the original base64 property. Check a real skin, slim metadata, cape, changed payload, wrong key, malformed signature, `Cg==`, unlisted host and redirects. Exercise own and remote skins plus name-resolved heads and UUID-resolved mannequins. Restart the client after a key retrieval failure or provider key rotation because the lookup result is cached for the process.
- Confirm actual image paths, redirects, lowercase name lookup and misses, and the UUID profile endpoint with `unsigned=false`, including empty results and extra properties. Check whether the Mojang fallback consists of a Mojang-signed property or a Mojang-hosted image inside an Ely.by-signed property.
- The deferred OAuth experiment still needs a real consent grant with `offline_access`, `account_info` and `minecraft_server_session`, followed by encrypted joins with the initial and refreshed token. Confirm whether a token exchange, special request fields, PKCE or confidential-client handling is needed.
