# Native biome and surface acceptance (#2095)

Build the exact stock `pack-dev` using the normal engine workspace and its
pinned dependencies, then call the matrix from a clean checkout:

```sh
python3 scripts/qualify_native_biomes.py --server engine/target/debug/pack-dev --run-name native-biomes-check
```

The runner builds the tiny synthetic fixture with its committed lock, packages
only its own library, hashes the server and actual staged archive, and runs
four fresh isolated worlds with the same datapack. It never selects a cached
scenario result or touches a reference mod. On Windows, supply the already
built `pack-dev.exe` and run with Python 3.11+ and PowerShell 7.

* Each qualified generation/recovery boot observes the actual target dimension's seed through the stock seed command.
* Seed 12345: two unloaded regions 64 chunks apart are first observed loaded
  in opposite orders; east chunk before west and the reverse on the adjacent
  boundary. The earlier
  lexical selector wins over the later valid alternative, an invalid candidate
  falls through, and the earlier non-replacing surface rule leaves the gold
  replacement (rather than the later iron rule). Verify the same biome,
  vertical cutoff, surface, bedrock, control dimension, locate and saved edit.
* The first odd-seed world also forceloads a fresh 12-chunk target batch. The
  fixture counts actual overlapping selector invocations in that region. The
  test requires a real overlap, with no sleep/barrier or timing-dependent
  selection result.
* Seed 12346: the same loaded native fixture declines selection, leaving the
  vanilla biome/surface, including after restart.
* Seed 12345 without any mod: merely loading the same datapack does not select
  its marker/alternate biomes or replace the vanilla surface.

The existing `tests/scenarios/host-native-biomes.txt` single-world fixture
remains usable. The matrix adds the separate missing seed/order/no-mod/parallel
witnesses. It checks the generic interface, not original Alex's Caves parity.
