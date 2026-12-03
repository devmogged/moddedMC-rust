# Graphical client acceptance scenarios (#1038)

These files target the test-only 26.3 client protocol in
[CLIENT-HARNESS.md](../../docs/CLIENT-HARNESS.md). The harness starts the isolated
subject server and client, owns their lifetimes and collects the run evidence.
Never use the owner's game directory, launcher, account or global input.

## First acceptance slice

These scenarios target the merged part A protocol and part B runner.
Graphical execution and visual review are still required.
They do not mark any checklist entry or visual parity claim as passed.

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
`timeout_ms` is runner metadata, not a command argument. The command and
scenarios still need execution against the merged runner.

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

## Evidence rules

Run reports must distinguish PASS, FAIL, BLOCKED, NOT_RUN and MANUAL_REVIEW.
The scenario report proves only the listed observations, not the whole mod or
pixel-perfect parity. Inspect screenshots before claiming an appearance check;
retain licensed screenshots locally. Expand each checklist entry with its
specific client evidence only after execution. If a capability is absent,
leave that part pending and coordinate its implementation through #1035.
