# Restore a Linux development checkpoint

Use this on a fresh, disposable or already owned Linux x86_64 development VM (including Colab), not on a personal computer running other projects. The existing small-VM workflow (`scripts/vm-setup.sh`, optionally `--build`) is unchanged. Recovery is opt-in and uses one shared build/cohort cache per owner. It neither runs Minecraft tests nor sends changes to GitHub.

## Make the source and status durable first

The coordinator creates an ordinary source checkpoint commit/branch for each **actual staged** app/engine worktree. Commit only reviewed source and test fixtures. The outer app commit must contain the exact engine/pumpkin gitlink; an uncommitted engine tree is not a recoverable checkpoint. Do not commit licensed original archives, derived asset packs, Cargo/Gradle caches, personal configuration, terminal transcripts, access tokens, or test worlds. The authenticated coordinator may publish these source-only branches through the existing authorized GitHub CLI, never by exporting credentials.

Keep a separate small status branch or tracked recovery-plan artifact pointing at the actual checkpoint OIDs. A manifest cannot contain the hash of the commit that contains itself: capture the source checkpoint first, then write the plan in a separate status commit. For example, on the fresh machine, clone the project once (or reuse an existing dedicated clean checkout):

```bash
base=/content/mmc-public-pilot
mkdir -p "$base"
publicgit() {
  GIT_TERMINAL_PROMPT=0 GIT_CONFIG_NOSYSTEM=1 GIT_CONFIG_GLOBAL=/dev/null \
    git -c credential.helper= -c http.extraHeader= "$@"
}
publicgit clone --filter=blob:none --no-checkout https://github.com/devmogged/moddedMC-rust.git "$base/app"
publicgit -C "$base/app" fetch --filter=blob:none origin refs/heads/YOUR_SOURCE_CHECKPOINT
publicgit -C "$base/app" checkout --detach YOUR_EXACT_APP_OID
# Fetch the status ref containing the plan, separate from the source checkpoint.
publicgit -C "$base/app" fetch --filter=blob:none origin refs/heads/YOUR_STATUS_BRANCH
publicgit -C "$base/app" show FETCH_HEAD:recovery/current.json > "$base/current.json"
cd "$base/app"
# Default recovery mode is a read-only, no-network plan check.
bash scripts/vm-setup.sh --recover "$base/current.json" --cache "$base"
# Optional public proof before spending download/build time: both previously
# published immutable checkpoint branch heads must match the manifest exactly.
bash scripts/vm-setup.sh --recover "$base/current.json" --cache "$base" --verify-public
# Explicit prepare: tools, exact originals, required Mojang JARs, stock tool distribution.
bash scripts/vm-setup.sh --recover "$base/current.json" --cache "$base" --prepare --install-system
# Explicit actual scoped Rust build/pack if needed. The earlier inputs are reverified/reused.
bash scripts/vm-setup.sh --recover "$base/current.json" --cache "$base" --build --jobs 6
source "$base/recovery-receipts-v1/vm-env.sh"
```

Replace the checkpoint names/OIDs with the coordinator's actual durable refs. The source checkpoint must contain the recovery helper itself. The optional app_ref and engine_ref are supplied together; use immutable public branch names whose tips are the exact respective OIDs, not a moving main/moddedmc pointer. Reuse one frozen engine ref for multiple app checkpoints with the same engine gitlink. The optional --verify-public performs only two exact public HTTPS ls-remote checks with credential helpers and prompts disabled; no branch, upload or authentication operation. It detects an unpublished or moved engine ref before expensive restoration. Default plan-only mode performs no network checks. The actual .gitmodules and any initialized local engine submodule URL must match the known public owner repository; stale URLs are refused rather than rewritten. Use an existing checkout if present; do not reclone the same repository or reset a dirty checkout. The bootstrap refuses an unexpected app OID, wrong engine gitlink, dirty working tree, wrong submodule commit or missing committed fixture. It initializes only missing exact submodules after explicit prepare/build. Never point it at a checkout used by a running test or another agent. The shared cache lock guards recovery processes; the coordinator still owns scheduling against ordinary other Cargo and test processes. The default job count is at most six, and it performs only the planned packages, never a workspace-wide build.

The manifest is strict JSON, format 1. This example is a **template** for one source checkpoint (replace every placeholder with measured actual data; a missing digest is never accepted):

```json
{
  "format": 1,
  "source": {
    "app": "EXACT_40_HEX_APP_COMMIT",
    "engine": "EXACT_40_HEX_ENGINE_PUMPKIN_GITLINK",
    "app_ref": "refs/heads/YOUR_IMMUTABLE_APP_CHECKPOINT",
    "engine_ref": "refs/heads/YOUR_IMMUTABLE_ENGINE_CHECKPOINT"
  },
  "stock": true,
  "originals": [
    {
      "version": "lC8HHXOF",
      "project": "U6GY0xp0",
      "filename": "alexscaves-2.0.2.jar",
      "sha256": "131e205ce3eed384d701b336d8a0d4a671108ed56b6eff6014f0e407db2997f0",
      "port": "alexscaves"
    }
  ],
  "packages": [
    {
      "crate": "alexscaves",
      "asset": {"kind": "alexscaves", "version": "lC8HHXOF"}
    }
  ],
  "tasks": [
    {
      "id": "furnace-native",
      "kind": "native",
      "scenario": "tests/scenarios/alexscaves-nuclear-furnace-automation.txt",
      "packages": ["alexscaves"]
    }
  ]
}
```

The example records the exact Caves original and existing source asset-staging recipe, not that any new checkpoint or test passed. Copy the actual successful pack options from the coordinator's previous run. Optional package settings are `book_version`, `features`, `include_structure_templates`, `include_registry_mappings`, `replace_sound_definitions`, `replace_item_definitions`, and `server_asset_copies` (their names/semantics map directly to existing `pack-mod.ps1` options). An asset can be a verified original version (`{"kind":"original","version":"..."}`), the actual existing Caves staging recipe, or an explicitly retained file under the owned cache (`{"kind":"retained","path":"relative/file.zip","sha256":"..."}`). A retained input must be restored separately if the cache was lost; do not reconstruct unknown bytes or substitute a newer release. The helper never executes commands from a manifest or accepts arbitrary download URLs.

Originals use actual Modrinth exact version IDs and locked SHA-256. Optional `port` independently checks the committed module lock. Existing `port_intake`/`port_updates` resolve the exact original's official metadata, size/SHA-512 and CDN identity; the recovery helper also insists on the plan's independently measured SHA-256. The helper always asks for local/connected **previously authorized reference archives only**, with archive fetching disabled, even in online toolchain preparation. A lost original is a precise input blocker; do not fetch whole external archives that may include protected music or fabricate replacements. More than one version of a dependency project (e.g. the two exact Core builds) can be listed by their individual IDs. Each verified metadata row is returned in the phase receipt; copy its exact `metadata` object into the next durable plan to avoid another publisher metadata request on a new VM. Never use `--project` latest releases or an inferred hash. Caves uses its existing authorized asset staging script, with the pinned earlier retained official 1.20.1 Mojang client SHA-1 verified; that old client reference must already be present in the authorized cache too. Neither the missing original mod nor old client archive is automatically downloaded for art. No assets are published.

## What is restored and reused

- Rust 1.100.0 including Clippy and rustfmt; actual pinned official Temurin Java 25.0.5+8 and PowerShell 7.6.6 executable tool archives checked SHA-256; exact installed tools content-checked on reuse; official nonmusical Mojang 26.3 server software JAR checked against version metadata. Only missing system packages may be installed, with explicit `--install-system`; no upgrades or extra repositories.
- Stock preparation uses the existing official signed Ubuntu Noble Openbox 3.6.1-12build5 package and its specific known dependency set in an isolated tool root; it captures the actual dependency versions and SHA-256s. Include that exact `openbox_debs` array (from the Openbox phase evidence) in a later plan for deterministic replay. A first actual resolve uses signed apt metadata, not invented dependency version pins. The pinned existing Java Gradle 9.9.1 wrapper distribution is prepared without running a graphical game. The actual stock run still populates/verifies the necessary runtime dependencies and real EGL/Xvfb/Openbox/OpenAL Wave path. Do not set `MMC_CLIENT_OFFLINE=1` merely because the wrapper distribution exists; the existing launcher requires its separately provisioned offline JDK/cache and verified dependencies. Generate a fresh private audio file/config and owned display per actual run, not shared global audio state.
- The kernel uses the existing exact GitHub `vm-binaries.sh` verified release path where matching source build inputs exist. It verifies the more conservative input tree identity as well. Otherwise one scoped `cargo +1.100.0 build --locked --profile pack --manifest-path engine/Cargo.toml -p pack-dev -p moddedmc-bot -p moddedmc-harness` runs with the same shared target. A published server/Bot pair means only the missing harness builds. Subsequent identical kernel input receipts use the actual hashed executables. Current package receipts require the app tree, exact crate/pack options, exact input hashes, compiler and packer identities. Scope `pack-mod.ps1 -Locked` only to those packages; use Cargo's shared target. A new source tree conservatively gets a new receipt even when Cargo can reuse unchanged dependencies. No duplicate standalone server builds for the mod-only packages.
- Actual Linux .mmc archives and kernel ELF executables are checked. Per-task mod cohorts are materialized from the exact package receipts (hardlinks in the owned cache where available, no unnecessary large copies); a damaged/missing artifact is rebuilt, never treated as a hit. Cache directories/receipts publish atomically. Interrupted phase status is marked interrupted on the next run, and previous ready phases stay explicitly unchecked until the new invocation verifies their actual artifacts. The bootstrap's lock remains with owned running children. It never wipes the source checkout, previous valid kit or test run.
- `--offline` requires already verified cached toolchain, dependency metadata/artifacts and Cargo registry inputs; it does not imply graphical test success. A fresh ephemeral Colab backend loses local artifacts: source/status checkpoints remain durable on GitHub, but actual caches are not magically persistent. If the original reference library was not separately retained and authorized, the original-input phase remains blocked even if tools and current checked-in output are independently buildable. To reuse the existing authorized cache, supply that exact owned path (no auto-mount, upload or synchronization). For already verified tool downloads, the expected local seed names are `cache/downloads/<sha256>.tar.gz`; original artifacts are under `cache/originals/<sha512>/<filename>` with small metadata receipts. A coordinator may hardlink exact existing verified archives into those locations; no need to transfer gigabytes to GitHub. Never upload raw Cargo/Gradle state, originals, staged art, binaries containing those assets, test worlds or private logs to a public source/status branch.

## Continue tests from the actual status

The helper prints the atomic local `recovery-receipts-v1/status-<plan-key>.json` and writes a small environment file with the verified public tool paths only. This status has exact phase outcomes, actual archive/kit byte lengths and SHA-256s, original metadata, exact source OIDs/tree, and planned fixture hashes. The build mode returns the verified kernel directory and the exact mod directory for each planned qualification task. **Ready means validated artifact, not Native or stock play.** A missing/partial phase is not successful. The bootstrap will never invent an exit status, a check count, or a test pass.

The owning qualification runner should update the separate durable task status branch after actual completion. Record the task ID, exact app/engine/fixture hashes, kernel/Bot/harness and each participating .mmc digest, Native or stock classification, measured exit code/check result and completion time. Include concise actual diagnostics and, for genuine stock, render/audio/rejoin/cold evidence as applicable. Retain prior successful results as historical evidence if a new backend produces different artifact digests; rerun the current artifacts before calling them verified. Do not upload raw game/client/user logs or personalized profiles. Any test marked interrupted, planned, not run, or lacking actual complete output is not green.

Use existing `scripts/scenario.ps1` and `moddedmc-harness client` on the verified directories. Separate run roots, actual free port pairs (including adjacent resource HTTP port) and stock display/audio ownership. No duplicate browser claims, no competing heavyweight link during stock play. The source/status branches contain enough exact data to recover without repasting patches or guessing which tests passed.

Cheap source/unit validation (no network or builds):

```bash
python -m unittest discover -s scripts -p test_vm_recovery.py
node --test scripts/vm-setup.test.mjs scripts/vm-binaries.test.mjs
```

The actual prepare/build path still needs a real Linux run before claiming this new recovery path qualified.
