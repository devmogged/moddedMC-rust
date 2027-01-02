# Sculk Boomer: registered resistance

The [1.22.9 block constructor](https://github.com/AlexModGuy/AlexsMobs/blob/4733c6f994a3aaa266168045c3dba7d69018d471/src/main/java/com/github/alexthe666/alexsmobs/block/BlockSculkBoomer.java#L28-L33) sets hardness 3, blast resistance 12, and the Sculk Catalyst sound; it does not require a special tool. Copying the catalyst material preserved the hardness but registered its resistance of 3 instead. The existing block-physics interface can declare the correct values; no engine change is needed.

On the db18e26a Linux host (engine e6802932), the [scenario](../../../tests/scenarios/alexs-mobs-sculk-boomer-resistance.txt) read three placed blocks through the host's own resistance interface:

| Package | Sculk Boomer | Vanilla Sculk Catalyst | Vanilla obsidian |
| --- | ---: | ---: | ---: |
| Before (6b8db322) | 3 | 3 | 1200 |
| After (29094de7) | 12 | 3 | 1200 |

On the corrected package, a power-2 in-game TNT entity at each block left the closed Boomer and obsidian in place, and removed the catalyst. This is a gameplay check, not a precise way to infer resistance: the earlier package did not reliably break the Boomer under that control either. The registered-value comparison above is the regression.

To reproduce, build the fixture with `cargo build --locked --manifest-path tests/fixtures/host-blast-resistance/Cargo.toml`. Copy only its platform library (`libhost_blast_resistance_fixture.so` or `host_blast_resistance_fixture.dll`) into `target/fixtures/resistance/`, pack Alex's Mobs normally, then run the linked scenario. The probe is a separate read-only test command, not part of the playable mod. The existing fixture still passes across a restart, and the existing redstone machinery scenario passed all eight checks. All 55 Alex's Mobs Rust tests passed.
