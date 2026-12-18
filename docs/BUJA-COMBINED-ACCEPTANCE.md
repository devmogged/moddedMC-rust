# BUJA six-mod acceptance runbook

This is one isolated Linux **six-package** restart check. It does not certify the
32-package public [BUJA manifest](../packs/buja/pack.toml), the distinct private
33-package fixture, an arbitrary combination, or rendering in the Java client.
Do not pass `--with-pack` for this check; that would expand the selected packages.

## Freeze and verify inputs

Record the checkout commit, host and bot SHA-256 values, trial harness SHA-256,
release JAR SHA-256 values, package hashes, and dependency preflight. Use an
isolated writable Linux workspace and one dedicated server/bot slot. Do not copy
a live user world. Prefer a fresh `--no-cache` run on a new world. The server's
second-boot resource-pack snapshot is still allowed and must be reported as
such, not described as an independent pack rebuild.

The historical pair ran on repo host/bot source `998c71f27c5f8bc82783c465fef440ad27a11175`.
The [Linux release](https://github.com/devmogged/moddedMC-rust/releases/tag/linux-binaries)
bundle for that commit had SHA-256
`e51866cd3470ab9ea30e3add3ca2919d8ff9d4f9bd12882fba720d7ca2fe12fb`.
The server and bot hashes were
`28baeb487753be380598edfd4666654b619eabeeff33019048af9e54fe16584f` and
`bb0eb53e1c083a0745d7fa7356067af5f8fa395225d83009a6f01f9de1045b9f`,
respectively. Source snapshots are per module, not one common checkout:

| Native package | Historical source ref | Historical package SHA-256 |
| --- | --- | --- |
| `alexs-mobs` | `7b591603` | `4419c354b264340c9ec89011a50b0e5b5ac5ff8db6bafc478b81b03200260096` |
| `compasses` | `33beb6a7` | `481543ab024c2fe80019fca680a59e66a89015791765d1f42c0a0f2fc1892fb8` |
| `farmersdelight` | `05991c9e` | `a87daa716eeb922d83449afee066871349da4840fa072436609d14546593df94` |
| `port-chunky` | `ad8dcdd5` | `688e30fec14a34355fd08f9ca1fa38ceecb14ac670c5a8403f2a06ddc23d4d0c` |
| `recruits` | `b5cefe4a1` | `0287d538b17c8147f17a55bdc4d7ee8ca716e556997c24a0352c595e06389297` |
| `saints-dragons` | `546a6d93` | `cc7835b5ade516743e9f0d12c896c15259510137fbee7988df2141f658a192f9` |

The second pair only replaced Farmer's Delight with
`c7547d3e016f25cb09a0e8e2f2dedbfedb29210bbf5e41291fbe04af49f234c0`
(same native library, optional local asset input) and Saint's Dragons with
`2379f6dbf35f9a39e15e2dd4f73d7103673645fd64e66a94f9ac0989f747b6cb`
(source `98588950`, optional local asset input). Keep local archives private;
these hash records are not permission to redistribute them.

For a **new** source combination, do not assume those archives match a newer
host ABI. Freeze the exact preview parents and tree, verify host/bot build
inputs (engine Gitlink and tree, API, host, relevant manifests/lockfiles and
toolchain), then build and hash all required native packages against that tree
or prove reused packages match that host. Seed/simulation distance are
`12345`/4 in the current harness. For example, a release host candidate for the
`510fb5b5` base is the published `8e491381edd9f597f50c67945fb40baaf8b81ee7`
Linux bundle:
`e7a4e73cb27dbbe2d3aba2a997bf417b24c7d47ded875adf72211afc0ad3f046`.
The engine, API, host, packer, lock/manifest, Cargo config and toolchain trees
for those bases match. This is not a test result or a companion/client bundle.

## Launch only after preflight

Create a local JSON **array** with two rows (replace absolute paths with vetted
local paths). The workspace port paths come from the committed manifest:

```json
[
  {"port":"mods/alexs-mobs","jar":"/local/inputs/alexsmobs-1.22.9.jar"},
  {"port":"mods/chunky","jar":"/local/inputs/Chunky-Fabric-1.5.120.jar"}
]
```

Independently verify the Alex release SHA-256
`16bc5bcc19db9029c24f951346ec71098e6f5b0afef96e61894a2e9407aad37c`
against its [module lock](../mods/alexs-mobs/module-lock.json).
For Chunky, verify the operator's retained exact release receipt for
[Fabric 1.5.120](https://modrinth.com/mod/chunky/version/TixXfsPc) before use;
its JAR hash is not established by this runbook. The historical combination
did not supply the Alex JAR. Include it only in the new explicit-source case.
Do not derive the release JAR hash from a native package hash. Keep releases,
asset staging, world logs and generated packs local; share only permitted
hashes, sanitized model paths and results.

From the frozen source root, with a mods-only directory containing the chosen
six verified `.mmc` files and a host directory containing the verified
`pack-dev` and `moddedmc-bot`:

```bash
common=(local-releases.json --verify-actions /local/six-mods --pack-boot
  --with-package compasses --with-package farmersdelight --with-package recruits
  --with-package saints-dragons --bin-dir /local/verified-host --port-number 26257
  --require-resource-pack-fetch --require-clean-served-pack --no-cache)

# Missing packages/dependencies stop here; this listing does not scan live cache paths.
python3 -B scripts/port_batch.py "${common[@]}" --pinned-asset-sources-only --list-scenarios --json
# These are distinct modes, not concurrent runs. First preserve the packaged-only result.
python3 -B scripts/port_batch.py "${common[@]}" --packaged-assets-only
# Then provide explicit pins once the isolated runtime/cache preflight is ready.
python3 -B scripts/port_batch.py "${common[@]}" --pinned-asset-sources-only
```

`--packaged-assets-only` still uses release identities to select packages,
but sends neither explicit original releases nor ambient cache JARs to the
host's asset resolver. `--pinned-asset-sources-only` scans the actual run
directory's ancestor caches and rejects unknown/linked JAR candidates. It
rechecks each selected release's SHA-256 after staging and the ancestor scan,
and records the digests in `asset_preflight.verified_release_sha256` before
launch. This is a prelaunch observation, not proof no one changed the release
files or cache directories later. Use a
stable isolated workspace; do not delete or rename shared caches to force a
pass. The legacy default can discover ambient JARs and is not an input-isolation
control.

## Decision points

1. Require the exact six staged **and loaded** packages both times; compare the
   trusted dependency graph and hashes in `results.json`. Bot joins twice,
   saves three tagged emeralds and retrieves them after restart. Separately
   require each server-offered SHA-1 to equal that boot's single bot-verified
   fetched SHA-1. `--require-clean-served-pack` also validates the actual ZIP by
   SHA-1 and scans both boots for fallback references even without a server
   warning. An absent, ambiguous, invalid, empty, or placeholder-bearing scan
   cannot pass. This is a bounded JSON/served archive check, not evidence that
   the client rendered textures. Snapshot reuse may share one verified ZIP.
2. Record boot 1 and boot 2 individually. Check the split shutdown evidence:
   a save/stopped log entry is not process exit; require a runner-authored
   normal-stop exit-zero receipt after output drain for each boot. Join
   timeout, worker warnings, loading/registration errors and placeholders stay
   red even when the process exits zero. The summary counts exact world-join
   timeout warnings and points to the first raw line without copying its path.
   In the historical engine `3e897675`, a three-second wait covers a serial
   join of the level's tracked threads; the timeout does not name the stuck
   thread. The separately logged generation queue size is not attribution.
3. On a placeholder warning, review the served ZIP matched by the emitted
   SHA-1 via `placeholder_refs` while the importer has it. Its bounded examples
   and the explicit local JSON manifest for `port_boot_assets.py --source-manifest`
   locate candidate model-reference holes, not runtime providers. For the first
   cross-namespace missing reference, `dependency_source` separately reports
   whether the exact member name is listed in that namespace's explicit verified
   pin. It does not read that dependency member or change the missing status. The first
   concrete lead is the Alex models
   `leafcutter_anthill`, `leafcutter_ant_chamber`, and
   `leafcutter_ant_chamber_fungus`, absent from the earlier selected inputs.
   If the source now exists but the warning remains, keep the gate red and
   examine unresolved references/provider order. No matches or missing ZIP is
   inconclusive, not clean.
4. Preserve raw `server.log` and its SHA-256, actual scenario SHA-256, per-boot
   receipts, explicit asset mode, and which pack snapshots were reused. An
   aborted trial yields partial evidence only; do not infer boot 2 or invent
   a process receipt for historical logs.

The [previous six-package trials](https://github.com/devmogged/moddedMC-rust/pull/3782)
proved two exact package loads, bot resource-pack retrieval and emerald survival;
they **did not pass**. The rerun with two local asset-enabled packages still
warned on both boots, and the snapshot restart still logged 55 queued generation
tasks and one world-join timeout. The historical run predates the new process
exit receipt. A clean current headless run would close these combined boot
checks only, not establish full BUJA or gameplay/visual parity.
