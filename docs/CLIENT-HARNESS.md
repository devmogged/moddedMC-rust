# Real-client harness protocol v1

Tracking: #1035; A (#1036), B (#1037), scenarios (#1038), reference (#1039).
This is the interface contract, not a claim that every command is implemented.
Subject and reference adapters use the same wire format. Changes require a PR
updating this document and a comment on #1035. No launcher/account automation.

## Transport and lifecycle

The harness owns the isolated server, its console, tick control, one machine-wide
graphical client slot, and a unique run directory. The test-only client listens
on TCP `127.0.0.1` (IPv4 only), never on a LAN interface. The harness generates
a fresh random token (at least 32 bytes encoded as hex) and supplies it privately
with the requested control port. Port 0 requests an OS-assigned port. No token
in scenario files, logs, reports, or command-line arguments. The client is inert
without the explicit test launch configuration. It is not part of companion.jar.

Launcher interface (PowerShell):

```powershell
$env:MODDEDMC_TESTKIT_TOKEN = '<per-run secret>'
scripts/client.ps1 -RunDir cache/client-runs/<unique-id> -Port 0 -Username TestClient
```

`-Uncapped` selects performance mode. `-RunDir` must be a new directory inside
ignored `cache/`; the launcher must reject paths outside it, including links
that escape. The launcher is a long-running foreground supervisor, so spawn it
as an owned child with captured stdout/stderr. It uses the pinned Loom toolchain
and JDK, an offline profile, and `RunDir/game` as game directory, not `.minecraft`.
For a provisioned offline validation, set `MMC_CLIENT_OFFLINE=1` in the harness
process and `GRADLE_USER_HOME` to the approved isolated cache. The stock
launcher then requires the already installed checksum-pinned distribution and
uses Gradle's `--offline` for both tasks. It does not provision missing files.
Do not point this mode at a personal Gradle home or assume the game profile
alone prevents dependency resolution.

In a source checkout, Gradle verifies the testkit Java sources and compiled
classes by content before reusing them. Missing or mismatched build evidence
triggers a full testkit compile. The launcher checks again before the game
starts. If it reports a change during compilation or before launch, check
for a concurrent edit or a restored build directory in that checkout.
Keep the failed run. A client crash cannot qualify a fixture.

For the provisioned 26.3 x86_64 Linux code-only native mirror, explicitly set
`MMC_CLIENT_LINUX_NATIVES_REPO` to its canonical local directory and
`MMC_CLIENT_LINUX_NATIVES_SHA256` to the reviewed 34-file manifest digest.
The offline settings verify every file and expose only 11 exact versions;
ambient Gradle init scripts remain forbidden. In `importer_cohort.py`, supply
the same explicit `rig.linux_natives` object (`path` and `sha256`); do not
rely on inherited environment values. Use the existing pinned wrapper
with `--offline -p client-testkit verifyStockRuntimeArtifacts` to resolve and
verify real selected files without launching the game. This is dependency
readiness, not graphical or gameplay qualification.

### Separately prepared prebuilt stock client (#3115)

A prebuilt bundle is an opt-in binary input for the same isolated harness, not a
launcher replacement. Prepare it in a **separate trusted, fresh and clean** Git checkout
at the exact full commit (no prior project build outputs or local .gradle state) using an already provisioned Java 25 and offline
Gradle cache. The producer uses the normal pinned wrapper and fresh Companion
and testkit jar tasks (no game launch), refuses dirty/skipped/ignored source
inputs and records the build-input fingerprints before and after the build.
It refuses to overwrite an existing output or put the bundle inside the source
checkout. It bundles only the two project-owned JARs and canonical provenance;
the Minecraft distribution, assets, external dependency cache and arbitrary
executable/build scripts are not included.

```powershell
scripts/prepare-client-bundle.ps1 -SourceRoot <clean-checkout> -Commit <full-commit> -OutputZip <absolute-zip> -JavaHome <approved-jdk25> -GradleUserHome <approved-cache>
```

Keep the producer's archive SHA-256 and both full commit IDs **separately**
from the bundle. Pin them explicitly when running the existing harness:

```powershell
$env:MMC_CLIENT_OFFLINE = '1'
$env:GRADLE_USER_HOME = '<approved-cache>'
$env:MMC_CLIENT_BUNDLE = '<absolute-zip>'
$env:MMC_CLIENT_BUNDLE_SHA256 = '<independently recorded 64-hex digest>'
$env:MMC_CLIENT_COMPANION_COMMIT = '<full 40-hex Companion source commit>'
$env:MMC_CLIENT_TESTKIT_COMMIT = '<full 40-hex testkit source commit>'
moddedmc-harness client tests/client/harness-smoke.txt --subject <built-server> --subject-mods <built-mods-dir> --bot <bot> --client-launcher scripts/client.ps1
```

The standard producer records the same checkout commit for both projects, but
the two source pins are explicit. A partial pin request, mismatch, missing or
linked input, unexpected/duplicate member, oversize payload, invalid mod
metadata or changed archive/JAR fails rather than falling back to source build.
The selected checksum binds the exact archive, and the staged two JAR hashes
and loaded runtime version are verified before starting the client. It is not
a signature, a proof that arbitrary downloaded code is safe, or a certification
of the external dependency cache. Use a known producer and the independently
recorded digest for its output.

V1 uses the reviewed current stock 26.3 runtime configuration, with exactly
matching Minecraft, Fabric Loader, Fabric API and Loom versions. It is
**launch-only Gradle**, not Gradle-free: the launcher copies the current
trusted launch project settings into a fresh source-free directory under the
owned run, supplies the two validated JARs on the actual Loom runtime
classpath, and runs no local source compilation or Companion/testkit jar
build. The stock runtime cache must already be fully provisioned; offline
resolution refuses missing prerequisites. Additional client mods/rigs, a Gradle
daemon or a forced source rebuild are not supported with the v1 bundle. To
return to the ordinary source path unset all four MMC_CLIENT_BUNDLE/source-pin
variables and keep the usual offline settings if needed.

The machine-wide slot, new game directory, fresh token, fixture staging,
Windows owned job or authenticated Linux Xvfb, normal protocol, lifetime and
screenshots remain unchanged. The Rust harness checks the actual run receipt
against its requested pins before accepting readiness. The retained report
lists `client/client-bundle.json` (bundle SHA-256, both source commits, both
input fingerprints and JAR hashes, runtime versions) and the usual
`client/companion-build.json` with origin `prebuilt-bundle`. Warm reuse
preserves those receipts without copying binaries. The user supplies an
already built server and mod directory as usual; no Cargo/disk/graphical gate
is bypassed.
For #3115's actual qualification, use the stock smoke scenario above with an
already-built mod archive that generates an eligible hashed pack, and verify the
retained game log has the actual `Loaded verified moddedMC asset pack` (HTTP) or
`Loaded verified moddedMC assets over the game connection` receipt with its
manifest on both the initial join and reconnect. A plain ZIP fallback or runtime
classpath-only check does not establish that graphical/hash-negotiation acceptance.

On Linux the harness uses PowerShell 7 and owns its own authenticated Xvfb
display, with TCP listening disabled. It does not use the caller's desktop.
Provision the pinned Java 25 and Gradle dependencies, plus Xvfb, Xauth, Mesa
EGL/DRI, libX11 and Openbox. An extracted Openbox runtime
can be supplied using `MMC_CLIENT_OPENBOX_HOME`; otherwise the launcher uses
the installed commands. The launcher does not install packages itself.

For Linux software rendering, the harness sets `LIBGL_ALWAYS_SOFTWARE=1`.
The testkit requests OpenGL at launch because Minecraft 26.4.1 skips CPU
Vulkan devices. The render checks still report backend initialization errors.

The client requires a forward-compatible OpenGL core window with an sRGB
framebuffer. A plain Xvfb GLX display may reject that visual. The launcher uses
the SDL3 X11/EGL software path, which still creates and renders a real window.
Before Java starts, the launcher reads the actual X11 root and owner-window EWMH
self-check directly from the private display.

```sh
MMC_CLIENT_OFFLINE=1 GRADLE_USER_HOME="$APPROVED_GRADLE_HOME" \
  "$HARNESS" client tests/client/harness-peer.txt --subject "$SERVER" \
    --bot "$BOT" --run-root cache/linux-client --port 25612
```

On provisioned headless Linux, explicitly select `MMC_CLIENT_HEADLESS_AUDIO=pulse`
(or `rig.headless_audio: "pulse"` in an importer cohort). The offline launcher
owns a private foreground PulseAudio socket, cookie and virtual playback sink;
no ambient audio override, shared Gradle daemon, network listener or recording.
OpenAL uses its real Pulse backend, not its null driver, and must open an unmuted,
uncorked stream belonging to the authenticated game JVM. Retain normal sound
and render assertions. This is software mixer readiness, not a physical audio
or captured-sound claim. Use independent fresh stock cases for these explicit
Linux runtime options until the separately qualified warm origin checker is in use.
Provision the local `pulseaudio` and `pactl` code tools.

For a separately authorized nonmusical playback diagnostic, the pinned OpenAL Soft
native can mix to a real PCM file. Use the process-only `ALSOFT_DRIVERS=wave` and point
`ALSOFT_CONF` to an isolated configuration such as:

```ini
[general]
sample-type = int16
[wave]
file = /absolute/isolated/cache/path/stock-audio.wav
```

Use a fresh output path for each run because the backend replaces its file.
Verify the device actually writes audible game samples; do not use a null
driver, mute the game, or ignore the normal sound diagnostics.

The supervisor holds the display, window manager, Gradle and Java process tree.
Closing its private parent pipe stops it even if the harness is lost. The Linux
client checks actual X11 keyboard focus as well as the same sticky SDL flags
used on Windows. It fails closed if the game acquires focus, the context is
unverified, or the owned window manager exits. Windows keeps its Job Object.

The client writes `RunDir/ready.json` atomically once it can accept commands:
`{"protocol":1,"host":"127.0.0.1","port":49152,"pid":1234,"username":"TestClient"}`.
The PID is the actual JVM, not the Gradle wrapper. Never reuse a stale ready file.
The token is inherited in the private child environment; remove it from the
parent environment after spawn. Do not print it. A launcher exit before readiness
is BLOCKED with captured logs. Default startup deadline 180 seconds, configurable
by the harness for cold downloads. B owns the slot even for reference runs;
manual driving must acquire the same slot or coordinate before launching.
With `MMC_CLIENT_WAIT=block` the harness waits for the slot instead of reporting
BLOCKED; start such runs in the background and keep working while they queue.
Normal shutdown sends one `shutdown` request (30-second deadline), requires its
acknowledgement and a successful launcher exit within a further 30 seconds, then
terminates only the owned launcher if needed. Forced cleanup is a failed stop.
It does not issue automatic frame/JVM requests during teardown, since a timed-out
request invalidates the control connection. Warm batch handoff also requires an
acknowledged `disconnect` with `connected=false` and a finalized successful report
before sharing a client or clearing prior screenshots. A failed disconnect,
shutdown or evidence collection retains the owned client directory for diagnosis;
a failed shutdown also aborts switching to a new client with config fixtures. `RunDir/game/logs/latest.log`, `game/crash-reports/`,
`RunDir/screenshots/` and launcher logs are run artifacts. The harness retains
the last three completed runs per scenario. No golden images or game files in git.

Graphical scenarios can opt into headless peers with `bot join <name>` and
`bot <name> <action>` (the same actions and acknowledgement fences as the
comparison runner). `--bot <exe>` overrides the sibling `moddedmc-bot`
executable. Peers connect only to the isolated server's loopback address and
use the bot's normal companion handshake. They do not acquire another graphical
slot. `TestClient` is reserved, and peer names are unique ignoring case.
The harness stops all peers before a server restart or stop, also on failure;
rejoin each required peer explicitly after `restart`. The report retains peer
logs as `server/bot-<name>-<restart-index>.log`. See `tests/client/harness-peer.txt`.

Use `config-file <source> <dest>` before `start` to give the isolated server a
configuration fixture. The source resolves under `tests/`, and the destination
is relative to the run's `server/config/`. Use `config-update <source> <dest>`
while the server is running and the harness is frozen to replace that same
staged server file before exercising a real reload. Restarts reuse the
current copy. See
[the scenario syntax](HARNESS.md#running-a-subject-client-scenario) for the
shared `world-file` and `config-file` bounds.

Use `client-config-file <source> <dest>` before `start` to stage a configuration
fixture under the isolated client's `game/config/` before its JVM launches.
The source and destination use the same bounds as server fixtures. This does not
reuse the owner's game configuration, and each new run starts from the original
fixture. The subject launcher accepts `-ConfigFixtureDir` for the temporary
fixture stage; other launchers must implement it to support these scenarios.
The Fabric launcher reserves the fixture destination `moddedmc-testkit-language.txt`
for a single language code such as `de_de`. It sets the isolated run's language
in `options.txt` before launch. The default is `en_us`.

## Wire format

UTF-8 newline-delimited JSON objects (LF; accept CRLF), max 1 MiB per line,
one outstanding request per connection, no unsolicited events. First command
must be `hello`; reject and close on invalid/missing token or protocol. The
token is only sent in hello. Each request uses a unique nonempty string `id`
(max 128 characters), `command`, object `args`, and integer `timeout_ms`
(1–300000; default 10000 if omitted). Deadlines use monotonic wall time, not
game ticks. An example exchange (fake token):

```json
{"id":"1","command":"hello","args":{"protocol":1,"token":"example-only"},"timeout_ms":3000}
{"id":"1","status":"PASS","result":{"protocol":1,"minecraft":"26.4.1","adapter":"fabric","capabilities":["hello","join","screenshot"]}}
{"id":"2","command":"join","args":{"host":"127.0.0.1","port":25720},"timeout_ms":60000}
{"id":"2","status":"PASS","result":{"username":"TestClient","dimension":"minecraft:overworld"}}
```

Every reply echoes `id`, has `status`, and contains a JSON object `result`
(possibly empty). Non-PASS replies also contain `error:{"code":"...","message":"..."}`.
PASS means the requested operation or assertion was observed, not visual parity.
FAIL means an observed mismatch or an operation failed. BLOCKED means a required
capability, prerequisite, environment or observation is unavailable. MANUAL_REVIEW
means an artifact requires human visual interpretation; it is never PASS.
NOT_RUN is generated only by the harness for skipped steps. Standard codes:
`AUTH`, `VERSION`, `BAD_REQUEST`, `UNSUPPORTED`, `NOT_CONNECTED`, `TIMEOUT`,
`ASSERTION`, `IO`, `INTERNAL`, `PREREQUISITE`, `MANUAL_REVIEW`. Unknown commands
are BLOCKED/UNSUPPORTED. Invalid arguments are FAIL/BAD_REQUEST. Malformed lines
without a usable id close the connection. Never claim success for a stub.
An assertion whose predicate stays false until its deadline is FAIL/ASSERTION;
a stalled operation is FAIL/TIMEOUT (missing prerequisites are BLOCKED).
The harness sets its socket deadline slightly beyond the request deadline
(e.g. +2 seconds), and on transport loss marks the step failed, closes the
connection, and does not automatically replay mutating commands. A timed-out
operation must release all held keys/buttons and must not execute later. If an
operation cannot be canceled safely, close the connection and terminate that
run rather than allow an overlapping command. No Minecraft access on the
network thread; schedule onto the client thread or use the gametest context.

`hello` advertises only implemented commands in `capabilities`. The harness
may skip unavailable commands as BLOCKED. `ping` returns current state without
mutating it. `shutdown` returns before graceful exit. Only one authenticated
controller is active; a disconnected controller releases held input.

## Commands

All positions are JSON arrays `[x,y,z]`, block positions integers, world-space
coordinates finite doubles. Angles are Minecraft yaw/pitch degrees. Resource
IDs are namespaced strings. Counts are nonnegative integers; duration in ticks
unless explicitly ms or frames. Default operation is one action, not repeated
until timeout. Assertions may wait for their predicate up to the deadline.
Fields listed below are required unless marked optional. Extra fields must not
change the meaning of an existing command. Results may add diagnostic fields.

| Command | args | result / completion |
|---|---|---|
| `hello` | `protocol`, `token` | protocol, minecraft, adapter, capabilities |
| `ping` | none | connected, client_tick, username, dimension (null when disconnected) |
| `join` | `host` (loopback only), `port` | username, dimension; local player and level exist, play connection ready |
| `disconnect` | none | connected=false; no local player/level |
| `reconnect` | none | repeat last successful join, same offline name |
| `wait_resource_pack` | optional `required` (default true), optional `id` | loaded, pack_ids, reload completed; never infer success from server send alone |
| `reload_resources` | optional `required` (default true), optional `id` | reload the current resource pack set through Minecraft and wait for completion |
| `wait_ticks` | `ticks` | elapsed client ticks; not server ticks |
| `assert_block_tooltip` | `rows` (ordered array of strings, empty for hidden) | exact localized rows observed in the companion HUD extraction; waits for the requested presentation |
| `assert_measurement` | `expected` (subset of `label`, `model`, `outline`, `outline_argb`), optional `held_model`, optional `offhand` | waits for actual companion HUD and outline submission, including the unsigned ARGB color when outlined; optionally compares the local player's resolved item-model identity with the requested baked variant and verifies the nonlocal fallback |
| `wait_position` | `pos`, optional `tolerance` (default 0.1) | actual pos; after harness-issued server teleport |
| `arm_landing` | `pos` (expected feet contact XYZ), `crouching` (boolean expected held Sneak) | arm one bounded read-only client movement observation before the drop |
| `landing_trace` | none | retain a snapshot of actual sampled ticks, including an incomplete or rejected landing; does not consume it |
| `assert_landing` | `min_rise`, `max_rise` (0–16 blocks) | wait for a completed landing, require the measured rebound bound and positive observed vertical velocity if a positive rebound is requested; return the trace and clear the observation |
| `look_at` | `pos` OR `yaw`, `pitch` | yaw, pitch, target if hit (including face and distance) |
| `camera` | `pos` (player feet), `yaw`, `pitch`, optional `tolerance` (default 0.01 blocks, max 0.1) | actual camera eye pos, yaw/pitch, target; requires prior server teleport; three stable ticks in first person |
| `wait_chunks` | none | ready, terrain_complete, compile_queue, active_compiles, visible_sections, pending_sections, missing_nearby_chunks, unlit_nearby_chunks, light_work, overlay; stable terrain readiness |
| `move` | `direction` (forward/back/left/right), `ticks` | actual pos; hold then release real mapping |
| `jump`, `sneak`, `use`, `attack` | optional `ticks` (default 1), `phase` (`tap` default, `hold`, `release`), and `sneaking` (boolean, for `use` and `attack` taps) | Uses normal client input. Hold preserves the mapping across steps until release or disconnect. A sneaking tap lets the player's sneak state settle for two client ticks, then presses the action with Sneak still down and releases both mappings on completion or cancellation. For server-observed effects, use `client-step` or a live window. |
| `hotbar_select` | `slot` (0–8) | selected slot; native stock also waits for the authenticated player's exact server-selected slot within the action budget (read-only, no game step) |
| `key_press` | `mapping` (translation key), optional `ticks` (default 1), `phase` as above | resolved mapping; real input |
| `bind_key` | `mapping` (translation key), `key` (vanilla key ID), optional `expected` (previous key ID) | changes and saves the mapping in the isolated client. With `expected`, asserts the previous binding before changing it. Release held mappings first. |
| `open_screen` | `screen` (inventory/chat/pause/advancements), optional advancement root `tab` | class and title. For advancements, `advancement_tab` gives the selected root ID. A requested tab must be selected after the screen opens. |
| `close_screen` | none | screen=null |
| `assert_chat` | `text` (nonempty substring) | most recent matching message in the client chat history |
| `read_action_bar` | none | the current, unexpired vanilla action-bar message, with localized `message`, `span_count`, and ordered `spans` (`text` and `rgb`, null for default color). An empty or expired message returns an empty string. |
| `read_tag` | `registry` (`item` or `block`), `tag` ID, optional `entry` ID | reads the connected client's received registry tag; returns the sorted `members` and, when requested, `contains` for the entry. A missing tag fails. |
| `read_screen` | optional slot index (`tooltip_slot` or `bar_slot`), `advancement` ID, `creative_tab` ID, `include_damage`, `include_item_properties`, `include_tooltips`, `include_experience` (booleans), `expected_class` (class name or null), `button_label` (exact label) | class/title, inventory slots and cursor when applicable, and the selected `advancement_tab` on the advancements screen. `advancement_done` reports progress for the requested entry independently of the visible tab. An entry with a display also reports the client-resolved `advancement_title` and `advancement_description`. With the Creative inventory open, `creative_tab` reports the named tab's display item `count` and ordered item `models`. With `{"bar_slot":N}`, the slot report adds `bar` with `visible`, `width` (pixels) and `color` (RGB integer). `include_damage` adds the exact damage of each client-side slot stack. `include_tooltips` reads the tooltip lines for every occupied slot. With `include_item_properties`, occupied slots and a nonempty carried cursor also report the received `properties` (model ID, hover name and translation key, stack limit, maximum durability and repair tag if named). `include_experience` reports the local player's received XP level and progress. Enchanting screens also report `enchantment_offers` with registry ID, level and required XP level. `button_label` reports `button` with the actual widget's `label`, `active`, `clickable` (its center is reachable through the screen's nested hit test), and `tooltip` (received text or null); absent labels return null and ambiguous labels fail. With `expected_class`, asserts the screen class. Pass null to assert the screen is closed. |
| `screen_key` | `key` (`tab`, `enter`, `escape`, `select_all`, or a vanilla `key.keyboard.*` identifier); optional `slot` for keyboard identifiers | legacy names dispatch to the active screen; keyboard identifiers use its real keyboard handler, optionally targeting the specified visible inventory slot first. Returns current class and title |
| `screen_click` | `dx` and `dy` in GUI pixels from screen center, or `label` for one visible active widget with exact text (including nested dialog buttons) and optional `above_slot` index, or `managed_recipe` with a recipe ID on an open native managed crafting menu; optional `drag_to: [dx,dy]` ends a drag at the given center-relative point on the same screen; optional `button` (0 left/default, 1 right) and `shift` (false/default) | dispatches the corresponding mouse click and modifiers to the current screen and reports `handled`; label clicks reject clipped or ambiguous targets. The managed recipe option uses the companion's existing sender and the current live menu without requiring JEI |
| `screen_move` | `dx` and `dy` in GUI pixels from screen center; optional `rendered` (false/default) | dispatches the active screen's mouse-move event without focusing or moving the OS pointer; with `rendered: true`, also updates the in-client render pointer for hover captures; returns current screen |
| `type_text` | `text` (up to 128 UTF-16 units) | sends character events to the active screen and returns the accepted character count |
| `slot_click` | `slot`, `button` (0/1), optional `mode` (pickup/quick_move/swap/throw) | resulting screen/cursor; use native menu click path |
| `slot_drag` | `slots` (array of indices), `button` (0/1) | resulting screen/cursor; normal quick-craft gesture |
| `scroll` | `amount` (signed double), optional `slot` or `screen_offset` (two GUI coordinates relative to screen center) | scrolls the targeted slot, active screen widget, or current pointer position |
| `screenshot` | `name` (safe basename), optional `pos` look target OR `yaw`,`pitch`, optional `hide_hud`, `show_hitboxes` (both default false), optional `wait_chunks` (default true) | path (relative to RunDir), width, height, camera pos/yaw/pitch, terrain diagnostics, pixel_deviation, bright_fraction; completed nonblank PNG |
| `assert_screenshot_pixels` | `names` (1–16 distinct prior screenshot basenames), `x`, `y`, `width`, `height` (pixel rectangle within 1280×720), `rgb` (six hex digits), inclusive `min`, `max` (total matching pixels across the named frames) | exact framebuffer RGB count and per-frame counts; absent/animated-overlay checks use multiple already captured frames |
| `assert_model` | `pos`, optional `expected` (resource ID), optional `expected_rgb` (0–16777215) and `tint_index` (default 0), optional `expect_no_quads` (requires an empty baked model with a valid particle texture), `lighting`, `terrain_quads` or `display_edges` (default false), optional `display_radius` (1?8 blocks from the cell center) | block/model identity, missing=false; query actual rendered model, not block registry existence; optionally assert its world-position tint. With `lighting`, report `sky_light`, `block_light`, `solid_render`, `light_dampening`, and `particle_min_sky_light` (minimum sky light of tessellated vertices using the particle sprite, or BLOCKED if none). With `terrain_quads`, omit `expected` to observe the actual terrain tessellator and report `terrain_visible`, `terrain_quads`, `waterlogged` (fluid present), and `has_collision`; an intentionally hidden carrier can emit zero quads while retaining its baked model and collision. For moving item models, `display_prefix` matches the given ID prefix. With `display_edges` and `expected`, report the fixed item display's transformed baked extents as `display_bounds` (min/max XYZ relative to the cell) and `display_edges` (block faces reached within 0.01 block), and `display_center_side` (cardinal directions in which the bounds center lies more than 0.01 block from the entity anchor). Use `assert_result` for expected values. |
| `assert_item_tint` | `expected_rgb` (0–16777215) | resolve the held item into a GUI render state and assert that its recorded model colors include the RGB |
| `assert_held_model_animation` | `model`, `layers` (2-16), `ticks` (2-60), optional `min_rotation_step` (degrees), `axis` (x/y/z, default z), `offhand` (default false) | Assert the held model has the given layer count and the last layer changes rotation about the selected axis across client ticks; normalize away model scale. |
| `held_item_state` | optional `offhand` (default false), `min_bar_width`, `max_bar_width` (0-13) | Resolve the held item in first-person and GUI contexts. Reports `layers`, `gui_layers`, `gui_sprites` (sorted texture IDs on the baked GUI faces), `bar_visible`, `bar_width`, `bar_color`, `body_rotation` (rounded degrees), and `attachment_center_px` (last attachment center in model pixels, when present). |
| `assert_item_context` | `slot` (hand/head), `item` (registered model ID), `context` (e.g. gui/head), `expected`, `different` (reference item model IDs) | resolve the actual stack in the specified context; compare non-missing baked sprite, model bounds and light mode with the expected reference; the two reference geometries must differ |
| `assert_break_stage` | `pos`, `stage` (-1 to 9), optional inclusive `max_stage` | waits for the highest native block damage stage at a loaded position, with -1 for no overlay |
| `assert_block_part` | integer block `pos`, baked model ID `expected`, static item model ID `display`, optional `min_sky_light` and `max_sky_light` (0–15) | Check a static part that can use a block model or a display depending on the available carriers. Require exactly one matching display at the cell or a nonempty baked model with the expected identity, valid textures and lit vertex samples. Report `surface_sky_light` for either path. Use `assert_item_displays` for moving parts. |
| `assert_item_displays` | `pos`, `model` (item model resource ID), `count`, optional `min_sky_light`, `display_radius` (1–8 blocks from the cell center), `pose` and `rig` (booleans), and `sprites` (exact list of baked sprite IDs) | Count matching non-missing item display models in the cell or radius. With `rig:true` count only extracted animated geometry passes. Hidden frames and item fallbacks do not qualify. `pose:true` returns the item context, translation, rotation quaternion and scale under `poses`. |
| `assert_world_text` | `text` (exact text, 1–256 characters), `visible` boolean | observes matching text submitted to the world renderer in completed frames; HUD, inventory and chat text do not count |
| `assert_display_cycle` | `pos`, `model`, `alternate`, `period` (2-100), `visible_ticks` (1 to period minus one) | samples two or more cycles of complementary display models and checks their client tick phase |
| `assert_item_display_interpolation` | `models` (distinct item model resource IDs, one live display each after optional `pos` block-cell filtering), `ticks` (2–200) | samples extracted left rotation at partial ticks 0, 0.5 and 1 within each client tick; each model must exhibit a distinct intermediate rotation on at least two client ticks. Detects frame blending, not exact upstream pose equations. |
| `assert_fluid_boxes` | `pos`, `count`, optional `sprites`, `height`, `widths`, `min_sky_light` | active companion fluid frame, resolved animated atlas sprites, local volume dimensions and extracted skylight; excludes vanilla carrier fallback |
| `assert_model` native surface | `pos`, `native_surface` with `top_sprite`, `sloped`, `side_faces` (sorted direction names) and `rgb` | native terrain tessellator output with the loaded neighbors, including top heights, animated atlas UVs, tint and emitted side faces |
| `assert_display_mesh` | `pos` (integer block coordinates), `model`, `count`, `layers` (required when count > 0: ordered objects with `texture`, `quads`, `full_bright`), optional `uv_ticks` (1–200), `carriers` (defaults to `count`), `varying_light` (boolean, requires multiple meshes), `carrier_model` (defaults to `model`), `display_radius` (0–8 blocks between cell coordinates; default 0) | exact active companion mesh submissions from completed world frames, including texture, quad count, actual packed light and UV offset per layer; optionally require UV movement on the same mesh across distinct client ticks or different non-emissive light samples; separately assert matching carrier count in a loaded chunk to distinguish hidden or substituted geometry from removal |
| `assert_placement_presentation` | required `visible`, optional `frame` (0–15), `minimum_activation`/`maximum_activation` (0–10), `alpha_tolerance` (0–0.1), `periodic`, `require_mesh_alpha`, `mesh_key` | completed HUD extraction's local placement cue plus the last submitted private-mesh vertex alpha; checks both against the client wall-clock formula and supplied opacity, and can assert constant or periodic opacity mode and a specific mesh key |
| `assert_ponder_wires` | `scene`, `links` (unordered exact set of objects with `texture`, `quads`, `from`, `to`), optional `min_tick`/`max_tick`; per link optional `min_offset_y`/`max_offset_y` | completed Ponder picture-in-picture wire submissions; checks count, texture, endpoints and shared vertical reveal offset, and returns the actual submitted vertices and scene tick. Empty `links` asserts absence in that scene, not absence of the screen. |
| `assert_ponder_parts` | `scene`, `parts` (unordered exact count) or `contains_parts` (unordered subset), optional `effects` (exact count), `min_tick`/`max_tick`; entries match fields such as `block`, `name`, `model`, `scale`, `active`, or effect texture availability, with optional `ranges` mapping numeric fields to inclusive [min,max] | completed Ponder animated item and effect submissions; rejects empty/missing item models, returns baked sprite, bounds, scene and animation time, transform, progress, extension and tint. |
| `assert_hud_text` | `pattern` (regex, up to 160 characters), optional `present` (default true), `from_center` and `from_bottom` (integer offsets) | matches actual component text submitted in a completed HUD extraction, including Companion overlays. Coordinate filters describe the text call before any pose transform. |
| `set_hud_hidden` | `hidden` boolean | toggles the isolated test client's HUD capture suppression |
| `assert_private_mesh` | `key`, `count` (0 or 1), optional `expected` (nested object of exact submitted fields) | actual private geometry/light from completed world frames; includes texture, quads, packed light, origin, min/max sky/block light, paired strip consistency, varying light, and whether an intermediate frame was observed during the assertion |
| `assert_world_mesh` | `key`, `count` (0 or 1), optional `expected` (nested object of exact submitted fields) | actual public mesh submitted in a completed world frame; `mesh` includes texture, quad count, origin, two anchors, unsigned ARGB color, lighting mode, vertices, light weights and packed light. The result includes min/max sky/block light and varying light; duplicate submissions fail a count of one. Zero is asserted only after a completed world frame. |
| `assert_timed_block_model` | `pos`, `count` (0 or 1), optional `min_scale`, `max_scale`, and `expected` (nested object of exact submitted fields) | Actual timed block-model submission in a completed world frame. `model` includes model ID, remaining lifetime, scale, quad count, sprite IDs, full-bright and cloud tint flags, and face shades. Count zero requires a completed world frame without a submission at the target cell. |
| `assert_renderer` | `entity` (UUID string or numeric runtime ID), optional `expected` (renderer class/resource ID) | resolved entity/renderer, missing=false; vanilla carrier alone is not custom renderer proof |
| `entity_presentation` | `entity` (UUID or runtime ID), optional `expected` (object of exact fields), `ranges` (object of inclusive numeric [min,max] pairs) | waits for a completed world frame submitting the requested living entity or a named Interaction with a matched prepared Companion model; actual renderer/model/texture, custom pose/timeline, living visibility/overlay/layers, hidden parts and selected `attachment_models`, or named actor selected orientation and actual prepared pass/tint (inspect screenshots for geometry) |
| `assert_entity_effect` | `entity` (UUID or runtime ID), `effect` (namespaced registered effect), `amplifier` (-1 for absent, otherwise 0–255) | waits for the exact live entity's negotiated companion effect state; returns entity UUID, runtime ID, effect ID and amplifier. Advance ticks before an absence check; this observes transport, not shader rendering. |
| `entity_bounds` | `entity` (UUID, signed runtime ID or `{"pos":[x,y,z],"type":"minecraft:villager"}` for one matching carrier in a block cell), optional `expected`, `ranges` as above | live client world-space `bounds` and interpolated main `outline_bounds` (each `min`/`max` XYZ), width, height, depth, eye_height, pick_radius, pickable, runtime_id, pos and debug_hitboxes. Living entities also expose body_yaw, head_yaw, scale and baby. Villagers report profession_level and zombie villagers also report converting. |
| `assert_pick` | `expected` (object of exact target fields, or null for a miss), optional `ranges` (inclusive numeric target fields) | waits for three matching client ticks; returns camera and actual pick target |
| `predict_interaction` | `hand` (`main` or `off`) | evaluates the client-only prediction of the currently picked native `Interaction` entity, without sending a use packet; returns `consumes` and `pass` booleans |
| `assert_render_state_changes` | `pos`, `property` (adapter-exposed observable render state), `ticks` | before, after, observed_change; actual rendered state, not server NBT alone |
| `assert_sound` | `id`, optional `since_tick` (default since previous command began) | observed count and tick from playback. Set `stopped:true` to wait for playback to stop. |
| `set_subtitles` | optional `enabled` (default true) | changes the vanilla subtitle overlay option in the isolated client |
| `assert_subtitle` | localized `text`, optional `since_tick` | exact subtitle text submitted by the vanilla HUD |
| `assert_particle` | `id`, optional `since_tick`, optional `item_stack`, optional `count` | observed count and tick for vanilla particle creation or a pack-defined particle added to the client engine. For `minecraft:item`, `item_stack` matches the decoded item, model, count, custom name and actual selected sprite. With `count`, immediately assert the exact number created during the observation window (including zero); advance client ticks before checking absence. |
| `assert_no_render_errors` | optional `since_tick` (default run start) | errors=[]; renderer/reload error evidence and observation scope |
| `frame_stats` | `frames` | frames, p50_ms, p95_ms, p99_ms, fps; real frame intervals, exclude startup/warmup before request |
| `jvm_stats` | none | heap_used_bytes, heap_committed_bytes, heap_max_bytes; optional GC counters |
| `log_tail` | optional `lines` (default 100, max 1000) | lines (array of strings, secrets redacted) |
| `shutdown` | none | exiting=true |

Use `screen_click` with `"control":true` for a Control-click on a rendered cell.
`read_screen {"button_above":{"upper":"First","lower":"Second"}}` compares two distinct exact
labels in the same screen read. Each must identify exactly one visible widget; missing or
ambiguous matches fail the read. The `button_above` boolean is true only when both widgets
have positive height and the upper widget's bottom edge is at or above the lower widget's
top edge. This checks row order without testing clickability; use `button_label` for that.

`read_screen {"include_focused_edit":true}` reports `focused_edit` as the active text field's value,
or null when no text field has focus. With JEI installed, use `{"include_jei_filter":true}` to read
the current `jei_filter` text independently of the screen's search box.

On companion pack screens, `read_screen {"include_layout":true}` includes the nonempty
`labels` submitted for drawing, in order, with screen-relative `x`, `y`, signed ARGB
`color` and `text`. To check the current `slot_hint`, use `screen_move` with
`"rendered":true` and allow a frame to draw. An empty string means no hint was drawn.

With JEI installed, `read_screen {"jei_recipe":"namespace:path"}` reads a visible recipe's category and
input and output stacks, including each projected model and count. Use R on a hovered slot to open
the viewer, then `screen_click {"jei_transfer":"namespace:path"}` to click that recipe's transfer button.
The returned `handled` flag means the screen changed. Check the target inventory separately, as in
[the server recipe fixture](../tests/client/jei-server-recipes.txt). Both options require the optional JEI mod.

`teleport` is a harness-side composite step: send the server console's
teleport command for the run's offline player, then issue `wait_position`.
Do not grant operator permissions to the client or mutate its local position
instead of sending a server teleport. Server tick freeze/step remains owned
by B; wait_ticks measures the independent client tick clock. For a frozen
server, B must arrange server advancement concurrently with inputs/observations
that require server simulation; do not block both sides waiting for each other.
Scenario syntax and server-tick scheduling belong to B in docs/HARNESS.md.

`assert_display_mesh` observes only the companion's mesh submission in a
completed world frame. It never forces a render or treats an item-model sprite
as custom geometry. The result lists mesh entities by UUID, with ordered layers
containing texture, quads, full_bright, packed_light and UV offsets. When
`uv_ticks` is supplied, the result contains `before`, `after` and
`observed_change`, requiring different client ticks and matching entity/layer
identities. Run UV assertions in a bounded `live`/`freeze` window so the
server's tick-freeze packet does not pause the display's animation clock.
By default the matching carrier count must equal the submitted mesh count;
for count zero a matching carrier still present is a failure. A scenario
testing viewer-local visibility can explicitly supply `carriers` (from count
through 512) to require present carriers with no submitted geometry. Keep the
same camera for the positive and negative visibility assertions. An incompatible
companion is BLOCKED.

To exercise the probe independently of a port, build
`tests/client/fixtures/model-probe/Cargo.toml`, pass the DLL to its
`pack.ps1 -Library`, and run `tests/client/pack/active-display-mesh.txt`
with the generated `mesh` directory as `--subject-mods`. The same scenario
with the generated `good` directory must fail at the first positive mesh
assertion after passing the ordinary item-model assertion.

For full-stack item particles (#1263), build
`tests/client/fixtures/item-particle-probe/Cargo.toml` and run its
`pack.ps1 -Library <fresh DLL> -OutDir <new fixture directory>`.
Use that directory as `--subject-mods` for
`tests/client/host-item-stack-particles.txt`. The optional
`assert_particle.item_stack` object matches all five fields together:
`item` (wire carrier), `model` (item model component), `count`, `name`
(custom name text), and `sprite` (the actual baked sprite selected for a
successfully created breaking-item particle). A missing or fallback carrier
sprite does not satisfy the assertion.

`entity_presentation` observes a living entity or a Companion-modeled named
Interaction submitted by the normal world renderer and publishes only after
that frame completes. It never invokes a
renderer on demand. Off-screen/unloaded entities or unsupported renderers
cannot satisfy the query. `expected` matches exact top-level fields; `ranges`
matches inclusive numeric intervals. The command waits for a matching fresh
frame up to the request deadline. Custom native mob frames report the actual
pose, selected texture, elapsed pose ticks (including partial ticks), total
keyframe duration, clamped animation progress, zero-based keyframe index
(-1 after the keyframe sequence ends) and linear progress within the active
keyframe. These are the native model's timeline values, not server NBT.
Vanilla/fallback entities report their extracted vanilla pose and null
custom-animation fields. `visible` reports whether the body render type was
selected (including outlines/translucency); `invisible`,
`invisible_to_player` and `hurt_overlay` are the extracted render-state flags.
`layers` lists layer submit calls actually made, not a count of emitted
triangles; a layer may decide to emit no geometry. Custom hidden model parts
are reported in `hidden_parts`. The probe samples one requested entity only.
For custom model passes, `model_passes` retains the exact object of visible
part names, material mode and render-type match. The individual fields are
also available as `model_pass.<pass>.<field>`, including `part_count`,
the declared and actually emitted repeated instance counts (`scatter_declared`,
`scatter_rendered`), and whether the pass uses `vertex_wave`. A vertex-wave
flag identifies the active deformation path;
the resulting appearance still requires a fixed-camera capture and review.

For named Interactions, a sample additionally requires the actual queued model
preparation to use the same extracted Companion Frame and selected model objects,
render type and tint. `actor_selected_orientation`, `actor_selected_material`,
`actor_selected_pass`, `actor_selected_yaw`, `actor_selected_pitch`,
`actor_style_argb` and `actor_selected_argb` describe the exact selected
render-frame inputs (yaw/pitch are not a measurement of the final pose
matrix). `actor_model_prepared`, `actor_submitted_render_type`,
`actor_submitted_argb`, `actor_model_matches`, `actor_render_type_matches` and
`actor_color_matches`
are matched to the actual queued preparation. Missing holder/frame, unrelated
or stale frame, or incorrect submitted model/pass/tint cannot qualify the sampled
named actor. No living health, hurt or layer flags are invented for it.
The geometric orientation, blending and texture still require an actual
fixed-camera visual result and an independently delivered named actor model.

The `pack/entity-presentation-timeline.txt` regression isolates animation
timing from mob AI. Build `tests/client/fixtures/entity-presentation/Cargo.toml`
in the worktree's target directory with `cargo build --locked --manifest-path`
and pass the resulting `entity_presentation_probe.dll` as `-Library` to the
fixture's `pack.ps1`. Pass a locally packaged Alex's Mobs 1.22.9 MMC containing
the native rattlesnake model and texture as `-AssetPack`. The script prints an
isolated mods directory for `--subject-mods`. This fixture uses the actual
client model and native presentation interface, but does not exercise the
port's attack AI; `pack/entity-presentation-rattlesnake.txt` covers that
separately. No released assets are committed with the fixture.

`pack/entity-presentation-dynamic.txt` uses an original layered colony model
in the same fixture. It checks `model_passes` (parts, material mode and actual
render-type match), `part_pose.<name>` (prepared model translation,
rotation and scale, in that order), and `material_uv_scale.<name>` (actual
submitted UV mapping) after the queued model renders. These
observations include ancestor visibility and the current pass's draw mask.
The test moves outside tracking range and returns, reloads the resources,
restarts and reconnects, then separates and hides the second head.

`entity_bounds` observes a tracked entity's actual client AABB, dimensions,
eye height and pick radius without moving or rendering it. `outline_bounds`
is the world-space main box translated to the debug renderer's interpolated
position; it does not describe additional multipart boxes. `assert_pick`
uses the game's completed camera pick, including its actual hit point and
distance from the eye position used for that pick. The face is null for an
entity hit, and the whole target is null for a miss. Camera observations
without a recorded matching pick leave distance null rather than estimating it.
`pack/entity-bounds-vanilla.txt` covers the vanilla control, block face and
miss; `pack/saints-dragons-carrier-bounds.txt` uses the actual native port
with stable saved carrier UUIDs and tests both scales, growth and retracking.
The geometry regression can use the no-`original-assets` package; its
screenshots show vanilla carrier models and real debug outlines, not dragon
model parity. The fallback pack's unrelated item-model warnings are tracked
in #1936; run `assert_no_render_errors` separately for full-pack diagnostics.

For deterministic captures, the harness's camera composite sends an exact
server teleport to the specified **feet** coordinates and then calls the
wire `camera` command. The client waits for first-person camera position
and angles to settle; it returns the eye coordinates for comparison. Use
explicit centered coordinates (e.g. 0.5,150,-3.5), a stationary player on a
solid platform, fixed daylight/weather and equivalent world fixtures on both
sides. A camera command never changes the player's local position.

## Evidence and launch constraints

Stock scenarios may add `reject-log REGEX` as a negative server-console
assertion. A reached guard remains pending until every authored normal stop,
then checks the complete owned per-boot server console files before the
report can pass or a warm client can be reused. Missing, linked, unreadable,
empty, unexpected or matching logs fail. This does not replace a gameplay
assertion. The optional JSON form
`reject-log {"pattern":"...","ignore_registered_info":["moddedmc: registered content block example:trapped_chest (24 states)"]}`
accepts only unique literal registered-block INFO messages with the exact
owned plaintext timestamp/INFO envelope; other severities, IDs, counts or
extra text are still checked. It does not accept an arbitrary ignore regex.

For asynchronous read-only native goal logs, an exact `cmd moddedmc goals
namespace:kind` immediately followed by `await-console 5000 REGEX` may
wait for the current request's own INFO output (milliseconds, 1–30000).
The harness first drains the actual FIFO goal queue with one unique
read-only unknown-kind sentinel, then issues the authored query once
and waits only on its fresh scoped console cursor. It verifies the
unchanged frozen raw game age before and after. Ordinary `expect` stays
synchronous; there is no command reissue, implicit retry, sleep or game tick.

For an ordinary one-tap paid Stock interaction whose authoritative post-state
may arrive after the graphical key acknowledgement, use this explicit bounded
read-only receipt immediately before its unchanged exact paid aggregate:

    client use {"phase":"tap"}
    await-state 5000
    cmd execute if entity @a[name=TestClient,gamemode=survival,limit=1] if data entity TestClient Inventory[{Slot:0b}] unless entity @e[type=minecraft:item,x=0,y=148,z=0,dx=15,dy=12,dz=15] run say ExactPaidMarker
    expect \bExactPaidMarker$

The original actual use (or existing one-tap client-step) and marker command
are still executed exactly once. A single explicit existing closed-screen
read after the tap is allowed. The receipt derives only the identical
condition chain from the adjacent unique marker, checks a strict compact
read-only entity/block/data/loaded grammar and waits on fresh uniquely fenced
native console predicates within the stated absolute deadline (milliseconds,
1–30000). Unsupported redirects, ambiguous replies and missing fences fail;
the actual paid marker still must pass. No new game tick, repeated gesture,
mutable command or generic ordinary expect retry. Both typed completed and
raw frozen ages must agree before and after the receipt. Keep the preceding
paid offer, actual physical target and all post-action/cold custody assertions.

1280x720 framebuffer, render distance 6, 60 FPS default or uncapped, no shaders,
no pause on lost focus. Do not bring the window to the foreground, move the
owner's cursor, send global input, or manipulate the owner's launcher/profile.
Use in-client input only. If safe unfocused rendering cannot be established,
mark the run BLOCKED; never silently steal focus. The screenshot is produced
from the game framebuffer, not a desktop capture. Safe screenshot names match
`[A-Za-z0-9_-]{1,80}`; append `.png` in `screenshots/`. Reject traversal and
existing output names, and do not allow arbitrary file paths from the wire.
The subject screenshot waits for three stable terrain-ready ticks by default:
vanilla's terrain-complete predicate and no active dispatcher workers, loaded and lit 3x3 camera chunks,
compiled visible meshes with uploaded geometry, no pending light work or
resource-reload overlay. A deadline without readiness fails with diagnostics.
The saved PNG is checked for spatial RGB deviation and near-black coverage in
its central region (deviation below 2 or bright fraction below 1% fails).
Failed PNGs remain local for diagnosis. This is a blank-frame guard, not a
visual-parity metric; intentionally uniform/dark scenes need other evidence.
`show_hitboxes` temporarily enables the vanilla entity debug renderer for
the capture, including its frame gizmos, and restores the previous debug
profile or entry setting on exit. Reduced debug information blocks this option.
`hide_hud` temporarily suppresses the HUD and first-person hand, retaining
intentional menu screens. Isolated test clients disable toasts, tutorial,
onboarding, narrator, Realms notices, optional telemetry, view bob and dynamic
FOV. For scenarios that intentionally capture notifications, set
`MODDEDMC_TESTKIT_SHOW_TOASTS=1` in the native testkit launch environment.
Other runs keep the default toast suppression. Reference adapter capability
support must be verified separately.
For animated rig scenarios, set `MODDEDMC_TESTKIT_RIGS=1` to load the companion's pinned
GeckoLib and the testkit's Fabric API into the isolated client. Use `rig:true` with a positive
count to check the renderer is active. This checks extraction. Inspect a capture for the actual
pose, texture and placement.
For other optional companion renderers, set
`MODDEDMC_TESTKIT_EXTRA_MODS` to the absolute paths of the client JARs separated
by the platform path separator. Ivy's rig sound fixture uses GeckoLib 5.5.7
and the Fabric API for 26.4.
Frame percentiles use sorted frame intervals and nearest-rank p50/p95/p99;
FPS is frames divided by summed interval seconds. B collects process CPU/RAM
and optional GPU/VRAM separately. Request `frame_stats` and `jvm_stats` during
the scenario when those samples are needed; unavailable metrics are null, not zero.
Screenshots of licensed assets and reference goldens remain local. Differential
comparisons use equivalent cameras, semantic assertions, and tolerance rather
than exact pixel equality. A missing-model negative control must fail.

## Pinned Fabric API investigation (first slice)

The local cached POM for Fabric API `0.166.2+26.3` resolves
`fabric-client-gametest-api-v1` version `6.0.12+131f8d475d`. Inspection of that
exact JAR with `javap` confirms `ClientGameTestContext.waitTicks`, `waitFor`,
`runOnClient`, `computeOnClient`, `takeScreenshot`, and `TestInput` tick-based
key/mouse hold/release, look, scroll and resize. `TestDedicatedServerContext`
has a no-argument `connect()` for its managed server; the public context has
no external-address join helper. Testkit will investigate using the context's
client-thread callback to join an external server via vanilla connection flow
rather than replacing the test loop preemptively. The JAR's WindowMixin has
event-cancellation and synthetic focus hooks; that is code evidence only,
not proof of Windows unfocused rendering or absence of focus stealing.
Loom is pinned to `1.19.6`. The implemented `scripts/client.ps1` runs
`runClientGameTest` using an isolated game directory, the companion jar, and
the separate testkit. It uses the vanilla connection screen on the client
thread to join a loopback server, without an account or launcher profile.

## Subject adapter evidence and limits

Hand-driven Windows runs on the real 26.3 client joined a main-built Rust
server as `W9Test`. The framebuffer screenshot was inspected; it showed the
world, HUD and join message. The native SDL window is created with
`NOT_FOCUSABLE` and activation hints disabled; window creation and completed
frames are sampled for input focus. The adapter refuses to continue if these
checks fail. `ping` and `join` report `native_window_unfocused`.

A subsequent run observed six baked stone quads with the actual
`minecraft:block/stone_mirrored` model and stone sprite; an assertion expecting
dirt failed. It observed a vanilla sheep renderer, one note-block sound,
five flame particles, and a native inventory pickup/drag of eight items into
two stacks of four. These are real-client checks, not visual parity claims
for any port. The first frame sample included chunk loading and is not a
performance baseline.

The subject adapter reads activated server packs and pending reload state,
actual baked variant identities, extracted mob/item-display render states,
and display rotation (the currently supported render-state property).
Sound and particle observations retain 6000 client ticks; older requests
are BLOCKED. Render diagnostics include renderer/reload errors and failed
asset warnings since startup, with bounded history. Actual required custom
pack delivery, custom mob rendering and Create rotation need their own
scenario results; the vanilla smoke does not establish them.

The capture follow-up's Windows run `w9-capture-v3` settled at player feet
`[0.5,100,0.5]`, camera eye `[0.5,101.61999988555908,0.5]`, yaw 0 and
pitch 29.25. The terrain barrier reported 71 visible sections, zero pending
compiles/uploads, zero missing/unlit nearby chunks and no light work.
The inspected normal screenshot showed a lit stone block and terrain with
no recipe or social-interactions toasts; the HUD-hidden capture omitted
chat, crosshair, hotbar and hand, and the next normal capture restored them.
Two HUD-hidden captures in the stationary scene had identical SHA-256
`c347c788c8baf86b1c4b5b6366c020fd182883a91999a7465b433f08d5faf57f`.
The same blank-frame detector rejected the original near-black V8 screenshot
(bright fraction 0.00630) and accepted V3 (0.99681). This demonstrates
capture repeatability in one fixed scene, not mod visual parity across runs.


## Parallel Linux slots and warm client batches

On Linux machines with sufficient CPU and RAM, the harness supports multiple isolated Xvfb client slots and warm JVM reuse across consecutive scenarios:

- Set `MMC_CLIENT_SLOTS=<1..16>` (default `1`) so concurrent workers acquire independent `client-slot-<N>` locks and Xvfb displays instead of serializing behind a single lock.
- Set `MMC_CLIENT_GRADLE_DAEMON=1` to keep the Gradle daemon warm across launches. The stock launcher reuses a Companion JAR only when its local receipt matches the content fingerprint of source, resources, Gradle build/settings/properties, wrapper and other checkout-local inputs, the modeled Java/Gradle context, actual JAR SHA-256, and generated Fabric mod metadata. File timestamps are not freshness evidence. A missing/stale receipt or `MMC_CLIENT_REBUILD_COMPANION=1` requests the normal isolated Gradle jar task with up-to-date and build-cache shortcuts disabled.
- The lock around verification/build/staging covers cooperating launches from the **same checkout** only. Distinct worktrees still run independently. If another launcher from the same checkout is building, this lock waits at most 120 seconds inside the harness's startup window (180 seconds by default); on timeout it reports contention, not a failed first build. Use separate worktrees for simultaneous cold starts. The JVM uses a hash-verified copy in its new run directory, not the mutable shared `build/libs` path. `client/companion-build.json` in the retained report identifies the checkout commit (a reference, not a clean-tree claim), input and JAR hashes, version, and whether the copy came from a local cache or a Gradle build. Warm reports copy the original active client's receipt without copying the JAR.
- This is a local freshness guard for the trusted stock checkout, not a cryptographic release signature or a verified dependency supply chain. The separate opt-in prebuilt workflow above uses exact externally supplied pins instead of this source-cache receipt. The guard detects Gradle user-home properties/init files, a nonstandard wrapper distribution configuration, installed distribution init scripts under the declared wrapper path, and named JVM/Gradle environment overrides; these disable cache reuse without reading or storing override contents. It assumes a trusted stock wrapper distribution and dependency cache, rather than certifying their individual installed binaries or mutable external plugins. The normal Gradle path, graphical isolation, fresh token and offline requirements are unchanged. Use separate worktrees for parallel launches with different source/config; do not edit or clean their inputs during a run.
- Use `moddedmc-harness client-batch <scenario1> [scenario2 ...] --subject <server> --subject-mods <mods> --bot <bot> --client-launcher scripts/client.ps1` to run consecutive scenarios without custom client config fixtures inside a single warm Minecraft 26.3 client JVM (disconnecting between servers, using disjoint server ports, and clearing screenshots between runs).


## Per-tick landing observation (#4503)

`arm_landing` binds the test client's current player and level, not a server
position, predicted path or desktop input. The same existing client tick hook
records at most 180 consecutive client ticks. Each sample includes the actual
`tick`, `x`, `feet_y`, `z`, `velocity_y`, `grounded`, `sneak_held`, `sneaking`
and `crouching` (actual pose). The summary `crouching` is the required held
Sneak for the active drop; the samples distinguish key, player status and pose.
The separate preceding pad is retained but never qualifies the fall; the
controlled teleport from that outside pad into the target column is allowed.
A discontinuity between consecutive observations already inside the target
pad cannot qualify the start. The observer requires an airborne start at least 2 blocks above the specified floor, descent
and a near-floor position witness, followed by 28 observed ticks; it does not
infer the grounded flag from the surface witness. A skipped/repeated tick,
nonfinite value, changed player/level, leaving the pad, late Sneak, discontinuity,
falling below the floor or timeout rejects the observation.

Use `landing_trace` after the controlled drop to retain the bounded raw samples
before `assert_landing` checks the range and consumes the observation. An
unmet landing predicate at its command deadline is an assertion failure; an
incomplete snapshot explicitly has null start/contact/peak values until they
are observed. Another arm is refused while the previous observation is active
or awaiting consumption. Explicit disconnect clears it. Server health and
actual paid gameplay remain separate authoritative checks. The Safety Net issue
still requires a real client on stone, standing net and crouched net on a matched
build; source/synthetic observation tests do not establish those outcomes.
