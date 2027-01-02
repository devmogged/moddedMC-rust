# Void Worm Beak outline: Alex's Mobs 1.22.9

[Release BlockVoidWormBeak](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f/src/main/java/com/github/alexthe666/alexsmobs/block/BlockVoidWormBeak.java) (`4733c6f`, blob `ae1ea066e821fd71b8d199a5d73c3d793d9b9303`) sets no movement collision and selects its outline by facing axis, not by power. In sixteenths of a block:

| Axis | Outline min | Outline max | Collision boxes |
| --- | --- | --- | --- |
| X or Z | (0, 4, 0) | (16, 12, 16) | none |
| Y | (0, 0, 4) | (16, 16, 12) | none |

Rust uses the staged-state `content.set_state_shapes` SDK operation on every facing/power pair, preserving the existing state order and the damage tick path. The [independent helper](../../../tests/fixtures/alexs-mobs-beak-geometry/src/lib.rs) reads the actual server outline and collision and traces through the center, low and side lanes. Stone and air distinguish a working ray probe from an unavailable or empty world. It registers no game blocks or new gameplay.

Run from the repository root with a verified compatible server and bot. Build the fixture from its independent lock:

```sh
cargo build --locked --offline --manifest-path tests/fixtures/alexs-mobs-beak-geometry/Cargo.toml --target-dir target/beak-probe
pwsh -NoProfile -File tests/fixtures/alexs-mobs-beak-geometry/pack.ps1 -Library target/beak-probe/debug/libalexs_mobs_beak_geometry.so -OutDir target/beak-probe/mods
```

Use the applicable native library filename on other platforms. Stage exactly that helper and an Alex's Mobs package in the verified mods directory for [the server scenario](../../../tests/scenarios/alexs-mobs-void-worm-beak-geometry.txt), with `-RequiredMmcCount 2`. Use a disposable Java loopback world. The first exact baseline on `f2674ec8` and the released compatible `b44b8b55`/`2c3cf3e7` reported **0/12** Beak states and **2/2** controls: all twelve states had no collision but inherited the structure-void outline, from `5/16` to `11/16` on every axis. The preliminary template checksum refusal took place before a server launched; no prior gameplay attempt is hidden. Baseline raw log SHA-256: `f39ee4107c61a80ab45857b84807887c1f25970553ce11b2d402f83c41c1952c`.

This verifies server geometry only. Rendered visuals, damage cadence, redstone propagation and the upstream north-facing default are separate work; notably changing state order may affect existing native state ids. This source receipt does not claim that the importer already discovers an unindexed inherited `getShape` override automatically.
