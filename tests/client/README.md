# Graphical client acceptance scenarios (#1038)

These files target the test-only 26.3 client protocol in
[CLIENT-HARNESS.md](../../docs/CLIENT-HARNESS.md). The harness starts the isolated
subject server and client, owns their lifetimes and collects the run evidence.
Never use the owner's game directory, launcher, account or global input.

## First acceptance slice

These scenarios target the merged part A protocol and part B runner.
The delivered subset covers pack delivery, Create machinery and restart,
Toolbox inventory interaction and the deliberate model regression. Full-port
custom mob rendering remains open under #1038. The isolated rattlesnake
presentation fixture (#1511) proves the rendering capability, not the full
Alex's Mobs port or reference visual parity.

| Scenario | Subject mods | Required observation |
| --- | --- | --- |
| `pack/quark-join.txt` | Quark with 4.1-489 release assets | Pack reload and custom charcoal model, plus vanilla coal control |
| `create/shaft-cogwheel.txt` | Create with 6.0.10 release assets | Effective shaft/cogwheel display models and changing render transforms |
| `create/toolbox-inventory.txt` | Create with 6.0.10 release assets | Actual menu deposit/withdrawal of five ingots and exact inventory conservation |
| `create/shaft-restart.txt` | Create with 6.0.10 release assets | Same model and moving shaft after server restart/rejoin |
| `pack/model-probe.txt` | Model probe, good and broken variants separately | Same model assertion succeeds with valid assets and fails with broken assets |
| `placement-presentation.txt` | `abi_outline` host-filtered outline fixture | Viewer-local ghost fade, direction cue, camera projection, retarget, HUD suppression, clear and stale lease expiry |
| `host-native-worldgen-heightmap.txt` | `abi_worldgen` fixture | Water surface above its solid ocean floor, biome selection at the resolved height, terrain-ready screenshot and zero render errors |

Build subject mods from the tested checkout and stage their permitted assets
per their port documentation. Do not stage the entire modpack: unrelated ports
and resource-pack changes would confound these checks. Keep fixture mods, run
reports, screenshots and reference goldens in ignored directories. The real-client
scenarios require the actual client and its observations; the older
headless scenarios remain useful server-side checks only.

The Toolbox scenario merged in #1969 after a 52/52 real-client PASS, including
the inspected five-ingot compartment screenshot. The released radial UI and
restart coverage are separate checks.

The host custom-statistics scenario uses the synthetic criterion fixture to
cross the exact advancement threshold, restart the server, verify the saved
player counters and inspect the General Statistics screen. It needs no
third-party assets.

The remaining first-slice Alex's Mobs drafts are
preserved in [the pending scenario branch](https://github.com/devmogged/moddedMC-rust/tree/feat/client-first-scenarios-pending-1038/tests/client).
They must be validated independently before delivery. #207 tracks the full
Alex's Mobs registration failure.

The [Nether Salad scenario](farmersdelight/nether-salad.txt) verifies survival
crafting, consumption, exact hunger/saturation and bowl conservation. Its
113/113 passing run and remaining observations are recorded in
[CLIENT-CHECKS.md](../../docs/CLIENT-CHECKS.md).

The subject-only command confirmed by part B is:

```powershell
moddedmc-harness client tests/client/pack/quark-join.txt --subject <pack-dev.exe> --subject-mods <quark-only-directory> --json
```

Use the same command with each scenario and its own subject mod directory.
The runner uses the offline name `TestClient`. `client-step` advances the
server concurrently with the requested client operation; `assert_result`
checks the last wire observation (successive assertions retain that result).
`timeout_ms` is runner metadata, not a command argument. The remaining port
scenarios still need acceptance against freshly built artifacts.

## Model regression fixture (Windows x64)

The test crate under `fixtures/model-probe` is independent of production mod
packs. Build it through the worker's existing build gate and target directory.
For example, after setting `CARGO_TARGET_DIR` to the existing worker target:

```powershell
& <build-gate-path> cargo build --manifest-path tests/client/fixtures/model-probe/Cargo.toml --locked --offline
powershell -NoProfile -File tests/client/fixtures/model-probe/pack.ps1 -Library (Join-Path $env:CARGO_TARGET_DIR 'debug/client_model_probe.dll')
```

The packer prints a new `cache/client-fixtures/model-probe-...` directory with
`good/`, `broken/` and `missing-parent/` mod directories. All packs use the
same DLL, manifest, block registration and item model. The broken variant
contains invalid block model JSON; the missing-parent variant contains valid
JSON referring to a nonexistent parent. The good model uses the base game's
emerald texture; no game assets are copied into the fixtures.

Run `pack/model-probe.txt` against each directory with fresh isolated worlds
and client runs. Do not load both variants together. The good run must pass;
the broken run must join and finish pack reload, then report a model assertion
failure. BLOCKED, timeout, launch failure or failure before that assertion
does not establish regression detection. Record the reports and inspect the
good screenshot. Do not change the expected model to the host placeholder.

For #1377, run `pack/render-diagnostics.txt` against `good/` and
`missing-parent/` separately. The good run must pass; the missing-parent run
must join, reload its required pack and capture a frame before failing at
`assert_no_render_errors` with `Missing block model` for
`minecraft:block/moddedmc_testkit_absent_parent`. An earlier model assertion or
launch failure does not establish this regression.

Integrated regression evidence (W8, 2026-12-03, scenario at `de178bdc8`):
the cached server engine tree `037a669c7716` (main `d730c4fe5`), server SHA-256
`6DF9E0167C0340D74521D6C493CA42947EFCBD304C678112354572FAC39EBF8D`,
and runner SHA-256
`2B8004DFE442D71E54612846A336AF7942614E6AA631558665536C0A3668F752`
produced the following independent results using the real offline Fabric 26.3
client. This pins the tested artifacts; it does not certify a later engine tree.

- Good pack SHA-256 `37EB56799CB43DDBA1C65B6E824C6557EEB65DA01360164CF73D79461453D396`:
  all steps PASS, required pack reloaded, exact probe model with six emerald
  quads and no render errors. Inspected 1280x720 screenshot shows a green cube
  on a lit stone platform, no HUD, terrain ready. Screenshot SHA-256
  `4CF464B49C882AD2307104CFD503BD2E5A04CA42A9CBB1E537D8F427F89B955D`.
- Broken pack SHA-256 `F14D51154EEB2A8FADD7420E52904F720F2F7DB6FC5CBD0097BC849D0AB972BD`:
  start, join, required reload, camera and tick wait PASS; line 15 fails with
  `ASSERTION: Expected baked model client_model_probe:block/probe; observed [moddedmc:block/placeholder]`.
  All later steps are NOT_RUN. This is the intended negative control.

Reports and logs are retained in the W8 worktree under
`cache/client-runs/w8-integrated-control-037a/` and
`cache/client-runs/w8-integrated-broken-037a/`.

Refreshed W8 control pair, 2026-12-04, scenario at `316b616e2`:
server SHA-256 `A2476671B18D9E9474B0482F16D833BE1DDAE7789BCE97B640B1ACA0E7999FCE`,
runner `EDBE56B95F67E6AD8018A19F645EC7E6915EB91D2FF142F0E7780F3542F7C240`.
Good package `4E49165E9A7F9401A0442E7BE150146689281D57365736660E1737815105DED0`
passed 16/16 steps, including six emerald-textured quads, no missing model,
and zero render errors. The inspected terrain-ready 1280x720 screenshot
shows a green cube on a continuous stone floor with HUD hidden.
Broken package `5105B7BDB73FA6BA1A8283D5F61E3DB5F3998C1E8E34329086CDD08CC877C464`
passed join, required pack reload and camera, then failed the expected model
assertion at line 15 with `[moddedmc:block/placeholder]`; later steps were
NOT_RUN. Reports: `cache/client-runs/w8-current-main-model-good-20261204-v3/`
and `cache/client-runs/w8-current-main-model-broken-20261204-v3/`.
This proves the intended regression detection on these pinned binaries.

## Quark join regression evidence

On the same pinned server and runner, `pack/quark-join.txt` passed every step
using Quark 4.1-489 release assets and mod pack SHA-256
`E4E1B60ECD2E798DA8B16F2735B3734E1624E4E4B282E028BCD41674AE4DC8AB`.
The required pack finished reloading; the charcoal and vanilla coal blocks
resolved to their respective exact models and sprites, each with six quads.
The inspected 1280x720 terrain-ready screenshot shows the two distinct dark
textured cubes on stone, without missing textures or HUD. Its SHA-256 is
`676ECF696932A375D0E30CFE74B02892E526D7349E9127BC011B75BF4C3D36EE`.
The render-error assertion returned an empty error list, verifying the fix
for #1137. Reports are retained under `cache/client-runs/w8-integrated-quark-037a/`.
This is evidence for the pinned artifacts, not a run against subsequent main.

A later retained report also passed 18/18 steps, including pack reload, both
exact models and sprites, six quads each, and no render errors. The inspected
terrain-ready screenshot shows both distinct textured cubes on continuous stone.
Report: `cache/client-runs/w8-current-main-quark-join-20261204/` (run
`run-000001a23eb94dde-2256530c2df54ce1b71849648ee251c0`). Its report does not
record artifact hashes, so the earlier pinned run remains the provenance baseline.

Rebased-head verification (2026-12-04, `453884659`): 18/18 steps PASS,
with hashes recorded before launch. Server
`BA231A31A6399502A214A9B8580D9B39FC574C549CC6AAF5D6356B55D43EC788`,
runner `2DF76169E1965E97557D7E51927C2A117300228639F8E4B487E2D8EEB93FF2ED`,
Quark package `0B798E0F5F8B0E9D5638CBEEC1162592C626093A5B43041BF0D39BE800422720`,
release jar `BD7E38BC3EA20B9643B93868BFD1B0DAC7673974E7F698395A6183A9C8AF651B`.
The report SHA-256 is
`92D88C77B8BD3DB6AB7C9066EED5CD40DC85ADC0585183F194C115A449E54690`.
The inspected framebuffer shows two distinct dark textured cubes, continuous
stone floor and no HUD. Report: `cache/client-runs/w8-current-main-quark-join-pinned-20261204-v4/`;
its sibling `-inputs.json` records source, scenario and input identities.
The retained binaries were used because the fresh pack build gate was busy;
the relevant engine, API, testkit, companion and Quark source paths are
unchanged from `d133d0353`, the previously built source base.

## Create rotation acceptance

The merged #1173 rendering fix (`975ade45e`) was exercised with its final
server SHA-256 `0B4D51ABFC3C054CE88954B52A863DDE7BB429462EA748108A05610B062E2887`,
runner `8E7919B6519201D4B0D8D2E8161FEEA005E77ABFA385BE8DF0D8D185A9DEEFB0`,
and Create package `412E41601FAB2C5C7AD469239177F4BDAFBF79ED76C14D8129E86FF6E7D3D59F`.
The companion/testkit source is identical to the merged fix, and the locally
built companion SHA-256 is `A995B8E1826A3AB150287BE47199890E3E2A33D38B3F698E156378F2AFB3F49E`.
`create/shaft-cogwheel.txt` passed 22/22 steps, including the exact display
models, changing rendered quaternions for both shaft and cogwheel, and zero
render errors. Inspected both screenshots: purple motor, gray shaft, brown
cogwheel, continuous stone floor without the earlier white artifact; the
shared full-cube selection outline is still the known #1370 limitation.
120-frame sample: p50 16.67 ms, p95 17.27 ms, p99 455.07 ms (not a performance
acceptance claim). Report `cache/client-runs/w8-create-rotation-0b4d-report.json`.

`create/shaft-restart.txt` passed 25/25 steps with the same pinned artifacts.
The required pack reloaded after reconnect, the shaft's exact model resolved
before and after the graceful server restart, and the rendered quaternion
changed over each observation window. Both inspected frames show the textured
shaft and motor and an unbroken floor, with the known #1370 selection outline.
The final render-error list was empty. Report:
`cache/client-runs/w8-create-restart-0b4d-v2-report.json`.

## Refined Storage inventory acceptance pending

`refinedstorage/grid-transfer.txt` passed 24 steps before the inventory debit
assertion failed on server tree `4b37bb0e192b`, RS MMC SHA-256
`441514DD8C94636C2D6EE0078408146D2C8677791D3CFFF616F761D235D090B6`.
The screenshot shows the actual action-bar rejection, `Drive is full, missing
or changed`, with the held storage disk intact; server drive NBT did not show
installed disks. Tracked in #1433; report `cache/client-runs/w8-rs-4b37-v2-report.json`.
Do not relax the debit assertion or mark this check accepted.

## Toolbox and desert renderer acceptance pending

The first `create/toolbox-inventory.txt` run passed 22 steps, failed the exact
deposit assertion, and left 23 steps NOT_RUN. The actual Toolbox screen had five
iron ingots in hotbar slot 63; both clicks left that stack intact, the cursor
empty and compartment slot 0 empty. The generated server config disabled
player-data saving. See #1517 for the persistence prerequisite and retest.
Report: `cache/client-runs/w8-current-main-toolbox-20261204-v1/`.

The staged Alex's Mobs package failed registration (code 1), disabling its
content before `alexs-mobs/desert-renderers.txt` could reload the required pack.
17 steps passed before the pack timeout; no rendering assertion or screenshot
was reached. This is not evidence of a renderer defect or acceptance. See #207
for the request for a verified package; report:
`cache/client-runs/w8-current-main-desert-renderers-20261204-v1/`.

Both runs used server SHA-256
`A2476671B18D9E9474B0482F16D833BE1DDAE7789BCE97B640B1ACA0E7999FCE`,
runner `EDBE56B95F67E6AD8018A19F645EC7E6915EB91D2FF142F0E7780F3542F7C240`,
with Create package `6CFA045F36D1D8D4A72BEE90ED25283F3C7481C9F7C8A3819867B4D656D1B45B`
or Alex's Mobs package `68860205CE32895126729818E01D140B05AFEB3505912D88DB186190213AF40B`,
respectively.

## Evidence rules

Run reports must distinguish PASS, FAIL, BLOCKED, NOT_RUN and MANUAL_REVIEW.
The scenario report proves only the listed observations, not the whole mod or
pixel-perfect parity. Inspect screenshots before claiming an appearance check;
retain licensed screenshots locally. Expand each checklist entry with its
specific client evidence only after execution. If a capability is absent,
leave that part pending and coordinate its implementation through #1035.
