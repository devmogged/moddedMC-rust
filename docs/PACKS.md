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
(`{ mmc = "file.mmc" }`). By default it does not consult an index; the `private`
and `git` sources remain unsupported. Targets other than the build machine go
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

1. Builds each local Rust mod and packages it as a `.mmc`, or copies the requested prebuilt file.
2. Builds the stock server for the target and profile. Use `pack` for local testing and `release` for deploys.
3. Writes the binary, `mods/` and `pack.lock` to `target/packs/<id>/<target>/`. The lock records the mod versions and source hashes, engine commit, builder version and a `[[package]]` entry with the SHA-256 of each built `.mmc`.
4. Caches the output by the hash of the lock and target.

## Changing a pack mid-world

- **Adding a mod.** Drop its `.mmc` into `mods/` and restart. The world keeps working; new content shows up in new and existing chunks as the mod places it.
- **Removing a mod.** Remove its `.mmc`, delete its line from `<world>/moddedmc/mods.txt` (the app does both after a snapshot) and restart. Until then the server refuses to open the world. The planned F4 registries clear the removed content when chunks load.
- **Locked packs.** A server whose folder has a `pack.lock` beside `mods/` refuses to open its world when a `required` package in the lock did not load or its `.mmc` differs from the build, or when the world saved a modded block, item or fluid that no loaded mod provides. It stops before writing anything to the world, and one log line names what is missing. Reinstall the pack build to fix the first case. To drop content on purpose (a mod removed from the pack, or a mod update that removed a block), take a snapshot, then list each name in `<world>/moddedmc/removed-ids.txt`, one per line. Loose `mods/` folders without a `pack.lock` skip these checks.
- Registries are saved per world (`moddedmc/registry.dat`: namespaced id to numeric id), so ids never shift when the mod list changes.
