# Graphical client acceptance scenarios (#1038)

These files target the test-only 26.3 client protocol in
[CLIENT-HARNESS.md](../../docs/CLIENT-HARNESS.md). The harness starts the isolated
subject server and client, owns their lifetimes and collects the run evidence.
Never use the owner's game directory, launcher, account or global input.

## First acceptance slice

These scenarios target the merged part A protocol and part B runner.
The model probe has integrated positive and negative client evidence below.
The Quark join scenario also has pinned graphical acceptance evidence below.
Current-main graphical acceptance is still required for the first-five slice;
the probe alone does not mark any port checklist entry or visual parity as passed.

| Scenario | Subject mods | Required observation |
| --- | --- | --- |
| `pack/quark-join.txt` | Quark with 4.1-489 release assets | Pack reload and custom charcoal model, plus vanilla coal control |
| `create/shaft-cogwheel.txt` | Create with 6.0.10 release assets | Effective shaft/cogwheel display models and changing render transforms |
| `refinedstorage/grid-transfer.txt` | Refined Storage | Real input to install storage, deposit and withdraw ten diamonds; menu and inventory counts |
| `create/shaft-restart.txt` | Create with 6.0.10 release assets | Same model and moving shaft after server restart/rejoin |
| `alexs-mobs/gazelle-renderer.txt` | Alex's Mobs with permitted 1.22.9 client assets | Companion gazelle renderer and vanilla sheep control |
| `pack/model-probe.txt` | Model probe, good and broken variants separately | Same model assertion succeeds with valid assets and fails with broken assets |

Build subject mods from the tested checkout and stage their permitted assets
per their port documentation. Do not stage the entire modpack: unrelated ports
and resource-pack changes would confound these checks. Keep fixture mods, run
reports, screenshots and reference goldens in ignored directories. The first
five scenarios require the actual client and its observations; the older
headless scenarios remain useful server-side checks only.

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
`good/` and `broken/` mod directories. Both packs use the same DLL, manifest,
block registration and item model; only the block model JSON is corrupted in
the broken variant. The good model uses the base game's emerald texture; no
game assets are copied into either fixture.

Run `pack/model-probe.txt` against each directory with fresh isolated worlds
and client runs. Do not load both variants together. The good run must pass;
the broken run must join and finish pack reload, then report a model assertion
failure. BLOCKED, timeout, launch failure or failure before that assertion
does not establish regression detection. Record the reports and inspect the
good screenshot. Do not change the expected model to the host placeholder.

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

## Evidence rules

Run reports must distinguish PASS, FAIL, BLOCKED, NOT_RUN and MANUAL_REVIEW.
The scenario report proves only the listed observations, not the whole mod or
pixel-perfect parity. Inspect screenshots before claiming an appearance check;
retain licensed screenshots locally. Expand each checklist entry with its
specific client evidence only after execution. If a capability is absent,
leave that part pending and coordinate its implementation through #1035.
