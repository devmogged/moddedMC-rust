# Packs

A pack is a list of mods plus settings. The pack builder turns it into a stock server binary for each target and a set of drop-in mod files. The app edits packs and calls the builder, but the builder is also a plain CLI so agents and CI can use it.

## pack.toml

```toml
[pack]
id = "buja"
name = "Buja"
version = "3"                     # bump on any change; worlds record which pack version wrote them

[mods]
# id = exact version and source, or a path for local work.
saints-dragons = { version = "0.1.0", source = "mods" }
wayshrine = { path = "../../mods/wayshrine" }

[targets]
laptop = "x86_64-pc-windows-gnu"
```

Server settings such as view distance are not part of a pack yet. Set them in each server's own config.

The [BUJA manifest](../packs/buja/pack.toml) lists native ports with drop-in
entry points. Create: Central Kitchen needs both Create and Farmer's Delight.
For survival acceptance, run `scripts/pack-mod.ps1 -Crate <id>`
for each listed crate with the same `-OutDir`, and pass `-Dependencies create`
for Create add-ons without declared dependencies. Build Saint's Dragons with `scripts/pack-saints-dragons.ps1`
and the pinned, approved assets. Stage any private builds and their assets in
an ignored local directory. Pass the resulting directory to the
[survival runner](SURVIVAL-PLAYTHROUGH.md).

## What the builder does

```powershell
cargo run -p moddedmc-pack -- build packs/example/pack.toml [--target pi] [--profile release]
```

The builder accepts `path` mods (Rust `cdylib` crates) and prebuilt files
(`{ mmc = "file.mmc" }`). By default it does not consult an index or staged Git
sources; private registries remain unsupported. Targets other than the build machine go
through `cargo zigbuild`, which needs `zig` on PATH and the target installed
(`rustup target add aarch64-unknown-linux-gnu`). Every target gets
`pack-<id>[.exe]`, even a pack that only uses the stock server.

Saint’s Dragons `0.1.0` in the public catalog contains `windows-x86_64.dll` only. The sample therefore declares a single Windows target. To build that target on Linux, install `cargo-zigbuild`, Zig, and the Rust `x86_64-pc-windows-gnu` target. A Windows-and-Pi build needs a `windows-x86_64.dll` **and** a `linux-aarch64.so` in every selected public package; choosing another target does not add a missing library.

An explicit staged public index supports exact `{ version = "0.1.0", source = "mods" }`
entries when running the builder on Linux. It can still validate and build
other requested target platforms using the existing cross-build tools. Put the
approved devmogged/mods `index.toml` and its listed
`<id>-<version>.mmc` files in a local directory. Supply the index SHA-256 from
an independently trusted receipt; hashing a newly obtained, unverified index
does not establish trust.

```sh
# Set TRUSTED_INDEX_SHA256 to the digest from your trusted receipt.
cargo run -p moddedmc-pack -- build path/to/pack.toml --target laptop \
  --public-index-dir path/to/staged-release --public-index-sha256 "$TRUSTED_INDEX_SHA256"
```

These options do nothing if the pack has no public-index entries. They do not
download anything. Before changing outputs this route checks the
pinned index, canonical public release URL, each package's size and SHA-256,
manifest identity and ABI, and library membership for all requested targets.
List all dependencies in the same pack, including those required by a local
provider of a public mod. This dependency chain must be acyclic. For a local
Rust provider, use the Cargo package name (the SDK’s default exported mod ID),
not a pack-specific alias. Native export validation still happens at load time.
The builder does not fetch missing dependencies or infer a version from a range.

For a trusted Rust crate in a Git repository, use an explicit local staged clone
and name its exact full commit object, not a branch, tag, or abbreviated SHA:

```toml
[mods]
example-mod = { git = "https://example.org/team/example-mod.git", rev = "0123456789abcdef0123456789abcdef01234567" }
```

Put an ordinary, already obtained clone at `<staged-git-dir>/example-mod` with
the matching credential-free HTTPS `origin` and the selected commit available
locally. The checkout need not be at that commit. Supply:

```sh
cargo run -p moddedmc-pack -- build path/to/pack.toml --git-source-dir path/to/staged-git-dir
```

Only explicit `git` entries use this option. No clone, fetch, tag resolution or
checkout is performed by the packer. It independently re-hashes the raw selected commit, each tree and each blob against its Git object ID, then copies ordinary tracked blobs at the
pinned commit into private scratch space before changing pack outputs, including
hidden Cargo configuration. Symlinks, submodules, ambiguous paths, and sources
beyond 4,096 files per mod, 8,192 tree entries, 64 tree levels, 4 MiB of tree metadata per mod, 32 MiB per file or 128 MiB total are refused. This route
requires a root `cdylib` Cargo package with an explicit matching mod name/version,
a committed `Cargo.lock`, and the requested Cargo profile. Cargo builds with
`--locked`. As with local path mods, the selected crate and its build scripts and
dependencies execute on the build machine; use only trusted code. This is not a
network or execution sandbox, and Cargo may resolve its locked dependencies by
its normal means. The matching origin is a local clone configuration receipt, not a fresh remote authentication. The lock binds the Git origin, full commit and all staged
tracked file bytes/modes. Online Git fetching and non-HTTPS/private authentication
are intentionally not provided.

1. Builds each local Rust mod and packages it as a `.mmc`, or copies the requested prebuilt file.
2. Builds the stock server for the target and profile. Use `pack` for local testing and `release` for deploys.
3. Writes the binary, `mods/` and `pack.lock` to `target/packs/<id>/<target>/`. The lock records the mod versions and source hashes, engine commit, builder version and a `[[package]]` entry with the SHA-256 of each built `.mmc`.
4. Caches the output by the hash of the lock and target.

## Converting a world

Back up the world and run `pack-dev --convert-world anvil`, `pump` or `linear`
from the server directory with the same pack installed. Conversion checks the
world’s mod list and any pack lock before replacing regions. It reuses the saved
registry without writing new IDs, carrier assignments or mod records. If an
updated pack needs new IDs, start the server normally with that pack and stop
it cleanly before converting. The `--force-upgrade` startup option runs after
the same content checks as a normal server start.

## Changing a pack mid-world

- **Adding a mod.** Drop its `.mmc` into `mods/` and restart. The world keeps working; new content shows up in new and existing chunks as the mod places it.
- **Removing a mod.** Remove its `.mmc`, delete its line from `<world>/moddedmc/mods.txt` (the app does both after a snapshot) and restart. Until then the server refuses to open the world. The planned F4 registries clear the removed content when chunks load.
- **Locked packs.** A server whose folder has a `pack.lock` beside `mods/` refuses to open its world when a `required` package in the lock did not load or its `.mmc` differs from the build, or when the world saved a modded block, item or fluid that no loaded mod provides. It stops before writing anything to the world, and one log line names what is missing. Reinstall the pack build to fix the first case. To drop content on purpose (a mod removed from the pack, or a mod update that removed a block), take a snapshot, then list each name in `<world>/moddedmc/removed-ids.txt`, one per line. Loose `mods/` folders without a `pack.lock` skip these checks.
- Registries are saved per world (`moddedmc/registry.dat`: namespaced id to numeric id), so ids never shift when the mod list changes.
