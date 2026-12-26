# Known-packs registry packet receipts (future engine #622)

This is an opt-in observer in `moddedmc-bot`, not an executed scenario or a new
engine qualification. Keep the app's pinned engine unchanged. A later paired
runtime test requires a separately qualified engine including
[mmc-engine #622](https://github.com/devmogged/mmc-engine/pull/622) and an exact
matching bot. No fixture downloads or original assets are required.

For an isolated future stock 26.3 protocol run, opt in with
`MODDEDMC_BOT_CAPTURE=1` and exactly one
`MODDEDMC_BOT_REGISTRY_CAPTURE=empty` or
`MODDEDMC_BOT_REGISTRY_CAPTURE=advertised-core`.
Without the latter, the historical bot remains unchanged: an empty known-packs
answer, no configuration capture, and play tag updates omitted from the ordinary
capture.

* `empty` keeps the normal empty known-packs answer while recording the actual
  advertisement.
* `advertised-core` selects only the single actual offered tuple whose namespace
  is `minecraft`, ID is `core`, and version is the bot's pinned
  `CURRENT_MC_VERSION` string. The offer must decode exactly. Missing,
  malformed, duplicate and trailing-byte offers fail closed. This is a protocol
  emulation of the server's known-core selection branch; the bot does **not**
  load vanilla core registry resources and it does not represent an unaided
  stock Java client acknowledging a pack.

Use a fresh owned run/current working directory and distinct stock player names
for every connection. On configuration finish, after the bot sends the normal
finish acknowledgement, the observer exclusively creates
`bot-NAME.empty.config.packets` or
`bot-NAME.advertised-core.config.packets`. The phase and selected mode are
separate from the existing play capture. A successful play join is still
required; an incomplete/error run is not acceptance. The file holds only
received configuration Known Packs, Registry Data, Update Tags and Finish
Configuration frames, in that order, with the same big-endian framing as the
existing play capture: signed i32 packet ID, u32 payload length, exact payload
bytes. The observer bounds the total to 32 MiB and registry headers to 128
distinct IDs; it rejects missing/duplicate/out-of-order phases, duplicate
registry IDs, malformed offer and header counts, or a nonempty finish payload.
It intentionally captures opaque registry/tag bodies rather than claiming full
NBT or tag semantics. A future independent verifier must decode the complete
received bodies, with no ambiguous matching by substring or packet length.

In either opt-in mode, play `UPDATE_TAGS` is retained in the normal
`bot-NAME.packets` fence windows, using the existing 32 MiB budget. All other
ordinary play capture exclusions remain. As before, a normal fence flushes the
play window; the configuration file is never overwritten automatically.

Future acceptance (not yet run):

1. Fresh 26.3 no-mod world, two distinct successful peers per answer mode,
   same datapack version. Decode the exact current configuration registry and
   tag semantic tables. Compare genuinely equivalent peers semantically, not
   assumed cache-hit timing or incidental wire order.
2. Enable a higher-priority synthetic ordinary datapack that changes a known
   noncombat registry entry and named item/block/mob-effect tag membership.
   Verify server reload acknowledgement and actual changed state, two
   subsequent new peers in each mode, the live play effect-tag update for
   already-connected 26.3 peers, and unchanged unrelated controls. Do not
   infer client registry changes from server commands or packet lengths alone.
3. Cold clean restart with the revised pack still active; repeat complete
   received-table checks. The known-core protocol-emulated response is
   distinct from a real Java client resource-loading proof. Older client
   protocol translation and actual cache-hit performance remain separate.

Synthetic tests exercise the pinned protocol writers, exact offer selection,
phase filtering and raw framing, malformed/duplicate/overflow refusal, play
tag retention and exclusive evidence file creation. They do not start a
server or establish any future live cache behavior.


## Adopted-pin differential readiness (not yet executed)

The exact owner adoption `7f0a832a95f636773c5421439456f00bd2db6280` pins
`566f8a1a48b3cfc3ac1fecc3c8e47104a40ef0cc`, a descendant of engine #622.
The owner-controlled [ordinary baseline cache job](https://github.com/devmogged/moddedMC-rust/actions/runs/51992593501/job/160754051982)
completed its matching `pack-dev` and `moddedmc-bot` build and saved
`perf-gate-base-ubuntu-24.04-7f0a832a95f636773c5421439456f00bd2db6280`.
That earlier owner pair is exact only for its immutable source revision.
Later main `62bbfdd28d1f402d6b4b0ea24f8242c9cda45c2d` adds menu and nested
container observations to the bot (not used by this fixture); its natural
[baseline cache job](https://github.com/devmogged/moddedMC-rust/actions/runs/51994105388/job/160759104709)
completed matching builds and saved the exact newer pair. The twelve native
build-input paths are byte-identical on the fixture base `272f011c`. A future explicitly
approved proof must use one already published exact owner cache with no
restore prefix/fallback, require a true hit and exact `commit.txt`, verify
the regular ELF pair and hash both before use. No artifact substitution or
dependency download on a cache miss. Compare the proof's actual tracked
host/bot/API/build inputs against the selected build revision, including
the exact submodule gitlink, before launch. If verifying the frozen earlier
owner pair, label that scope explicitly, not latest main. No release asset
retrieval or re-run for a missing cache.

The authored packs keep the same entry names and IDs across the real reload:
`fixture:cache_marker` painting metadata title A→B, the later overlay
overrides the existing `minecraft:kebab` title with a distinct authored text,
and `fixture:cache_control` remains unchanged. Resource IDs point to a stock
identifier only; there are no texture/audio/model/asset payloads and no
painting is spawned or rendered. Named item, block and mob-effect tags change
from one known vanilla holder to another; each has an unchanged control.
Actual native block predicates and non-debit item-tag counts 2→3, control 4,
and exact player inventory prove the tag changes reached server state.
The enabled-overlay list is only a setup witness, not the packet test.

Ten distinct 26.3 protocol peers provide two interleaved joins per answer
mode for revision A, two per mode after enabling B on the same server,
and both modes after one clean cold restart. Two A peers remain connected
across the reload; a final actual play fence for each contains one and only
one complete changed mob-effect tag broadcast between its two exact plain
chat markers. The bot's existing exclusive configuration receipt prevents
accidental same-name file overwrite. The wrapper only selects the appropriate
mode by known player name and `exec`s the matched bot on the private loopback
port (the existing reader-language test uses the same launch pattern).
Using a fresh username exercises the same warm server catalog; it is not
same-account reconnection evidence.

`verify.py` decodes all received configuration entry boundaries, including
typed unnamed NBT (modified UTF-8, ordered lists, canonical compound maps),
all registry/tag keys, exact holder arrays, and the single live effect-tag
section. Frame/window, cumulative receipt, node/depth, array/list and regular
file bounds reject malformed or oversized input. It verifies that known-core
and empty peers have identical logical entry IDs/order and tag tables,
retained nonempty data agrees across modes, ordinary chat is elided only in
known-core mode while raw chat remains present, revisions change only the
selected two registry entries and three tags, same-mode warm peers agree and
cold B agrees semantically with B. Typed ordinary holder IDs come from the
exact already checked-out `blocks.json`, `items.json` and `effect.json`.
It also checks two complete normal boot acknowledgments, exact bot joins
and final fence receipts in a bounded scenario log. Verify the scenario
returned success independently: the log alone is not a general executable
attestation. No byte equality assertion relies on incidental compound or tag
section ordering. This decodes complete **received** tables and exact
controls, not an independent enumeration of every vanilla data entry; it
cannot prove internal cache hits, old-client key isolation, or an actual
vanilla core resource-loading acknowledgment.

### Exact future isolated execution

The fixture is outside ordinary runtime scenario discovery. Before the
separately approved one-shot proof, verify all fixture files/authored bytes,
the actual matching source pin and metadata, and the restored existing
owner-cache identity. Verify the runner/host and bot's tracked code identity.
No new mod packages or source/media retrieval. In a fresh owned checkout
choose one unique absent repo-relative `run/` path and fresh capture cwd.
Create only the new run directory and its `pumpkin.toml` from
`pumpkin.template.toml`, replacing exactly the decimal loopback port token.
The pinned updater defaults ON; the explicit template disables it,
telemetry, Bedrock/OIDC, query, management, LAN broadcast and configured
resource packs, and enables only offline unencrypted loopback Java with
compression. Set `MODDEDMC_PACKAGED_ASSETS_ONLY=1`, clear inherited asset-JAR
and proxy variables, and require the runner's common checkout cache and
all run-cache ancestors have no JAR metadata entries before running, without
reading/hashing any JAR. The stock no-mod run must have no staged archives
or resource-pack acquisition. The positive-archive `-PackagedAssetsOnly`
runner mode does not admit this zero-mod configured run; no #5058 receipt
is asserted.

Set `MATCHED_BOT` to the absolute verified cached bot path and
`REGISTRY_PROBE_PORT` to the same selected port. Run the existing
`scripts/scenario.ps1` by absolute checkout path from the private capture cwd
with the exact cached host, the executable
`mode-bot.sh`, `-NoCache -Keep -FailFast -Compression -ViewDistance 4
-DefaultSimulationDistance 4 -Seed 23410`, explicit port and repo-relative
RunDir. Do not use `-Fresh`, open any public tunnel, dispatch an unrelated
workflow, or retrieve another artifact. The test runner owns the only
server/bot processes. Save full stdout and raw log, check actual success,
configuration-only input and no local fallback; preserve a red receipt.
Only after actual success examine the selected ten configuration and two
play captures from this exact case with:

```sh
python3 tests/fixtures/known-packs-registry-capture/verify.py "$owned_capture_dir" "$owned_run_dir/scenario.log" engine/pumpkin/assets
```

No new runtime result is asserted by this readiness source. The ordinary
synthetic reader tests are discoverable through
`scripts/test_port_known_packs_registry_capture.py` and neither start a
server nor resolve private data. No new production hook, engine/pin change,
live Java client/GUI, audio/media or performance claim.
