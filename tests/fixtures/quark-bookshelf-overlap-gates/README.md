# Quark bookshelf native presence-policy readiness

**Authored, unrun, and intentionally isolated.** This supplements the held
bookshelf ignore-overlap product. It changes no Rust product or existing
stock-client name scene. The tests address the port's existing *discovered
manifest* policy only, not behavior of an actual Woodworks installation,
global Zeta settings, live module reconfiguration or old-world migration.

The project's existing `quark-thatch-overlap` fixture (d7f13a64,
4464acac) and `quark-supplementaries-overlap` are synthetic empty
registry modules exported with the tested discovered name. The new
`../quark-bookshelf-overlap-sentinel` follows that explicit test-only
pattern with manifest/exported ID `woodworks`. It is **not Woodworks**.
It has no item, block, tag, side effect, assets or external dependency.
Never publish or place the sentinel in a normal modpack or saved user
world. The current native host (native.rs 917a12a3 lines149–154) records
discovered manifest IDs before load, then checks manifest/exported ID
agreement. The existing scenario runner checks actual package count/load,
exact regular archives and SHA-256 each boot. The new source-only packer
follows the existing qualify_native_biomes.py two-member, exact hash and
exclusive-create pattern; no library has been built or packaged here.

| Separate fresh arm | Synthetic presence | Bookshelf config | Ten vanilla-wood variant items |
| --- | --- | --- | --- |
| no-overlap | absent | enabled; no explicit override | available |
| overlap | present | enabled; no explicit override | absent |
| override | present | enabled; ignoreAntiOverlap true, changeNames false | available |
| disabled | present | enabled false; ignoreAntiOverlap true | absent |

Every arm stages azalea-wood.json enabled true. Current stone_palette.rs
b388e05c lines1064–1105 uses the raw bookshelf module enablement for
Quark woodset registration, not the vanilla-variant overlap veto.
Thus the independently tested Azalea Bookshelf remains available in
the first three arms and is absent in the last one. Other woodset
registrations remain out of scope. The ordinary vanilla bookshelf is
always an independent known logical item control; no inference about
its rendered name is made. Existing real-client name/model scenarios
`tests/client/quark/bookshelf-names.txt` (402a5fdc) and
`bookshelf-no-rename.txt` (d8bb45ac) are retained, not run here.

Each boot probes the exact two existing recipe display IDs explicitly
excluded by the native vanilla gate: oak_bookshelf and
lectern_with_variant_bookshelves (resource blobs d4abf82a and 4441f6e6).
RecipeGiveExecutor 69a7014f counts the actual matching display ID;
the d06740eb EnUs command result strings are used verbatim. No claim
about all variant recipes, recipe payment, natural advancements or
graphical recipe book. The scenario registers/probes every one of the
ten logical vanilla-wood variant IDs, plus the Azalea and ordinary
vanilla controls. One deliberate fixture grant per available item is
checked by read-only maximum-zero clear and conditioned inventory
identity/count; unavailable IDs must report the exact named unknown
response. No named clear query is attempted against an unknown item.
The pre-cold save flush, normal stop, second boot and recheck use the
same stable config and do not regrant available items. Terminal log
guards reject current storage diagnostics, panic/registration/carrier
failures and bot errors. The actual matched runtime is required for
any startup/cold/registry assertion; raw synthetic tests prove none.

## Future isolated build and run instructions

Only from a fresh owned checkout of the exact qualified candidate and
the pinned engine, with existing compatible offline toolchain, private
matching host/bot/Quark package and supported no-outbound/disabled-updater
environment. The test-only crate mirrors the existing path-only API
fixture at version1.0.0/ABI1; ordinary hosted tests exercise the inert
packer/checker, not an actual native sentinel build. There is no external
mod or media to acquire.

Build specifically this tiny fixture in a fresh owned output directory:

```powershell
cargo build --locked --offline --release --manifest-path tests/fixtures/quark-bookshelf-overlap-sentinel/Cargo.toml --target-dir run/quark-bookshelf-sentinel-build
```

On Windows the result is
`run/quark-bookshelf-sentinel-build/release/quark_bookshelf_overlap_fixture.dll`;
on Linux it is
`run/quark-bookshelf-sentinel-build/release/libquark_bookshelf_overlap_fixture.so`.
Independently hash the exact local fixture library (e.g. Get-FileHash or
sha256sum) and retain that build/source identity. In a regular owned
`target/fixtures` directory, require the following specific output to
be absent. Supply the correct exact local path and the independent
digest (placeholders below are not real receipts):

```powershell
python tests/fixtures/quark-bookshelf-overlap-sentinel/pack.py <exact-built-library> target/fixtures/quark-bookshelf-overlap.mmc --library-sha256 <recorded-library-sha256>
```

The packer validates the current ABI, exact regular library filename,
provided digest, manifest, archive member name and native bytes. Its
exclusive create never replaces any existing output. Retain the emitted
package SHA-256 separately from the scenario logs. If a file already
exists or a build/pack fails, retain it for inspection and use another
fresh owned location rather than overwrite.

Use four distinct absent run paths and actually free game/pack ports
(example ports, not reservations):

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-bookshelf-overlap-no-overlap.txt -RunDir run/quark-shelves-no-overlap-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-bookshelf-overlap-overlap.txt -RunDir run/quark-shelves-overlap-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 2 -Port 25568 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-bookshelf-overlap-override.txt -RunDir run/quark-shelves-override-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 2 -Port 25571 -Seed 12345
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-bookshelf-overlap-disabled.txt -RunDir run/quark-shelves-disabled-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 2 -Port 25574 -Seed 12345
python tests/fixtures/quark-bookshelf-overlap-gates/verify.py run/quark-shelves-no-overlap-proof run/quark-shelves-overlap-proof run/quark-shelves-override-proof run/quark-shelves-disabled-proof --sentinel-sha256 <recorded-synthetic-package-sha256>
```

Require four independent actual scenario PASS results, all eight
successful normal boots/stops, full retained raw logs, exact configs and
matching independently identified current host/bot/library/pack. The
supplementary checker binds both per-boot hashes to retained regular
quark.mmc and the specific sentinel in the three presence arms, accepts
only the ordinary nonreparse host-created .cache directory as an extra
direct mods entry (no traversal), enforces distinct run directories and
same Quark hash across all arms, and independently checks the ordered
resource-admission/grant/count/registration and save/stop receipts.
It relies on the actual runner for the full conditioned NBT identity
observations and successful scenario exits.

Synthetic tests use invented logs and inert byte strings, not an actual
compiled library or gameplay. This authored readiness evidence is not
real foreign-mod compatibility, live registry, paid/refused crafting,
name/GUI, cold state, custody or full bookshelf module parity. Keep the
draft held for the corresponding matched actual validation.
