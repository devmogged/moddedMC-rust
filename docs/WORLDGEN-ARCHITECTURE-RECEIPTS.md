# Cross-architecture saved terrain receipt (Refs #2677)

Untouched-chunk elision must not assume generation is byte-identical across
architectures. The historical
[engine run 47647045441](https://github.com/devmogged/mmc-engine/actions/runs/47647045441)
at `18b95b2e88d9981d59648b638ab1cefd562935bc` passed 2,262 tests (one
skipped) apiece on Linux x86_64 and ARM64, including the pinned generation
stage/biome hash controls. That is not a current full saved-world pair:
generation sources have changed, and several historical dump comparisons
allow nonzero block differences. It also does not qualify untouched-chunk
elision.

The optional checker below adds a receipt prerequisite only. It has synthetic
tests and does not read Anvil saves or produce canonical chunk hashes.
Keep separately authorized real observations, stopped saves and exact artifacts
in one trusted private directory. Whole `.mca` SHA-256 is useful for each
side's custody, not cross-architecture terrain equivalence: region timestamps,
sector allocations, compression and palette representation can differ.

```sh
python scripts/architecture_receipt.py /approved/local/pair/receipt.json
```

This format is deliberately restricted to two no-resume, cleanly stopped,
fresh Overworld runs of the same native Minecraft 26.3 source, built for
`x86_64-unknown-linux-gnu` and `aarch64-unknown-linux-gnu`. It checks the
ELF64 little-endian header of each local regular server artifact while hashing
the **same file descriptor**: executable/PIE header type (ET_EXEC or ET_DYN),
version 1, header size 64, and machine 62 or 183 respectively. These fields and
SHA-256 identify the supplied file bytes and declared target; they do not
validate an executable's contents, prove the physical host architecture,
rule out emulation or attest that either binary ran.

## Receipt schema

- Top level: `schema: 1`, `selection`, `x86_64`, `aarch64`.
- `selection`: signed 64-bit integer `seed`,
  `dimension: "minecraft:overworld"`, and `chunks`: one to 256 distinct
  `[x,z]` signed integer chunk coordinates in lexicographic ascending order,
  within ±1,874,999.
- Each side: exact `target` as above, separately observed
  `observed_host_architecture` (matching the side), `game_version: "26.3"`, `build`,
  `observed_selection` (same fields as and equal to the plan),
  `fresh_world: true`, `resumed: false`, `selected_saved_before: 0`, `clean_stop: true`,
  `full_chunks` (actual inspected Full coordinates, exactly the selected
  list), and `files`.
- Both `build` objects must match: full lowercase 40-hex
  `app_commit`, `engine_commit`, `rustc_commit`; actual printable
  `rustc_version`, `profile`; sorted distinct enabled `features` and
  ordered common `rustflags` lists (bounded printable strings);
  `target_cpu: "generic"`. Record the actual equivalent generic-target
  settings; target CPU/feature/triple overrides in the common flags list are
  refused. Do not omit compiler settings to force metadata equality.
- Each side's exact file entries are
  `{"path":"x86_64/server","bytes":123,"sha256":"<64 lowercase hex>"}`.
  The independently retained `app_lock`, `engine_lock`, `build_recipe`
  (same normalized build/configuration recipe apart from the declared target)
  and `generation_inputs` (actual effective seed-independent settings,
  datapack/mod inventory and exact file-hash manifest, including absent/disabled
  inputs) must match in contents across sides. Both sides separately retain
  `server`, `build_log` (actual target/toolchain/build observations),
  `runtime_log` (actual host, seed, generation and stop receipts),
  `coverage` (actual pre/post Full chunk inspection), and `canonical_terrain`
  (the JSON digest report described below).
- No symlink/reparse redirects, duplicate path or physical-file roles, missing
  files or fallback paths. The checker shares the bounded local byte-integrity
  validation from the fixed-radius receipt script. This is a trusted stopped
  directory check, not a hostile filesystem/concurrent writer sandbox.

## Canonical terrain reports

An independent dense reader on each stopped save must establish the actual
selected complete Full chunks before producing reports. For this initial
format the comparison scope is **only** dense Overworld block states and
quart biomes, not light, block entities, entity NBT, structures, ticks, other
dimensions, or the whole save. Normalize against the same pinned registry
(default and explicit properties to the same complete map). Use no sparse
observations or guessed air/missing quarts as positive evidence. The canonical
digest contract for future independent producers is:

- Block digest: SHA-256 of the UTF-8 compact JSON array of 98,304
  normalized block-state entries for the chunk, y=-64..319 outermost,
  z=0..15 then x=0..15 fastest. Each entry is
  `["minecraft:registry_name",[["property","value"],...]]`, with complete
  property pairs sorted by key and no duplicates.
- Biome digest: SHA-256 of the UTF-8 compact JSON array of the chunk's
  1,536 full quart biome names, y=-16..79 outermost, z=0..3 then x=0..3
  fastest. Use fully namespaced registry keys.
- Compact JSON uses ASCII escaping (`ensure_ascii=True`), separators
  `(",",":")`, no extra whitespace or trailing newline. This avoids
  architecture-dependent integer endian or Anvil layout bytes. The checker
  does not implement this dense producer or verify these preimages.

For each side retain the digest report as JSON:

```json
{
  "schema": 1,
  "format": "overworld-dense-block-biome-26.3-v1",
  "selection": {"seed": 12345, "dimension": "minecraft:overworld", "chunks": [[-1,0]]},
  "chunks": [
    {"chunk": [-1,0], "status": "Full", "blocks_sha256": "<64 lowercase hex>", "biomes_sha256": "<64 lowercase hex>"}
  ]
}
```

The report is bounded to 128 KiB; its full size and SHA-256 are checked against
the receipt before parsing. Selection and exact sorted chunk coverage are
validated on both sides, not just a total count. Duplicate JSON keys, unknown
formats and missing/malformed/non-Full rows are refused. Compare the submitted
per-chunk block and biome **digest fields**, not the report files' formatting
or raw region file digests. The output retains both verified report-file
identities in the receipt, compared count and separate block/biome differences.
Exit 0 means submitted digests match, exit 1 means submitted digests differ,
and exit 2 means incomplete/refused (also when a closed stdout consumer prevents
receipt delivery). It explicitly reports observations and
terrain parity as not independently verified. Build/runtime/coverage logs and
the generation input manifest are byte-bound but not semantically attested.
Prepare these independently; do not fabricate or substitute reports.

Actual same-source ARM64 and x86_64 execution, a strict producer using the
identified stopped saves, full generation comparison beyond this narrow
block/biome scope, and validation of untouched-chunk elision remain unqualified.
No runner or benchmark is launched by this checker.
