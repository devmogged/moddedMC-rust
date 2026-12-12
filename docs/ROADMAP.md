# Roadmap

The goal is to play the [BUJA pack](BUJA.md) on Minecraft Java 26.3 with the original mods’ behavior, one Fabric companion and a Rust server that fits on a home connection.

[Live progress](https://devmogged.github.io/moddedMC-rust/#progress) · [Next tasks](BACKLOG.md#next) · [Architecture](ARCHITECTURE.md) · [Measured performance](perf/STATUS.md)

## Priorities

1. **Survival parity.** Compare world generation, datapacks, mobs, loot, crafting, villagers and redstone with vanilla 26.3. Run the [same scenarios on both servers](HARNESS.md).
2. **Mod compatibility.** Port each mod’s newest release as a [drop-in mod](PORTS.md). Let concrete mechanics drive engine hooks. Verify the whole pack together as well as individual ports.
3. **Joining and hosting.** Deliver models, controls and screens through the [companion](COMPANION.md). Cache unchanged assets across joins. Manage local and remote servers, snapshots and pregeneration from the [desktop app](DEVICES.md).
4. **World storage.** Preserve decoded world data on Anvil import and export. Deduplicate incremental backups. Regenerate untouched chunks only after verifying identical generation on x86 and ARM.

## Targets

These are goals for the first release. See the [benchmark records](perf/BASELINE.md) for actual results.

| Workload | Target |
| --- | --- |
| BUJA-sized pack, 10 players, Raspberry Pi 5 with 8 GB | 20 TPS, p99 tick time under 25 ms, server RSS under 1 GB |
| Same chunks on disk | At most 20% of Anvil size |
| Large pack with companion | 2–3 GB client RAM |
| 2 Mbps uplink after initial asset download | Walk without streaming stalls |

Keep vanilla behavior by default. Put gameplay-changing limits behind opt-in performance settings and mod-specific limits in the mod’s configuration. Check behavior alongside same-machine measurements of tick time, memory, disk and traffic.
