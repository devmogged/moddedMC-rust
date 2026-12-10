---
name: optimise
description: Make moddedMC-rust faster, lighter or cheaper on the wire, with proof. Use for any performance, RAM, network, storage, boot or capacity work, and before opening a PR labelled perf.
---

# Optimise with proof

The owner wants wins the size of the earlier ones:
- Pump v2 storage: 9.65% of Anvil.
- Parallel entity islands: redstone clocks 1x → 100x capacity, mob farm 1x → 50x+.
- Item flood worst tick: 1,234 ms → 36 ms.
- Rendered-block index: Toxic Caves 8.3 → 18.9 TPS.
- Gzip pack: -49% bytes.

Each of those started with a measurement that showed where the cost was. A PR that shaves allocations across 100 call sites without a profile showing they are hot is not that kind of work. Don't open it.

## What counts as an optimisation

The same world gives the same result, in less time, memory, disk or bandwidth. Players and mods see nothing different: same packets in content and timing, same gameplay, same visuals, same order and randomness.

**Lowering a setting is not an optimisation:**
- a slower refresh or resend rate;
- throttled visuals, or updating every N ticks instead of every tick;
- culled particles or sounds;
- a shorter lease or radius;
- skipped work that the player can notice.

If such a trade-off is worth offering, put it behind the `performance` engine preset (or the mod's config), keep `vanilla` the default, and report its numbers separately. Before you change any interval, find what depends on it, such as client leases, cooldowns or interpolation, and check the change against that.

## Where the big wins still are

Read `docs/perf/STATUS.md` first; it has the targets and current numbers. As of 12-10:
- **RAM:** 671 MB steady with 32 mods, against a target of 200-400 MB. Attribute it with a per-subsystem heap probe before cutting.
- **Network:** chunk and light packets are about 95% of exploring traffic. That is where a 10x is. A few bytes off a JSON payload is not.
- **Capacity:**
  - Create factories, trains and contraptions have no measured capacity boundary yet. Run `tests/bench/p1-create-*.txt` with mods.
  - Item flood is 12x, against a 100x target.
- **Boot:** BUJA fresh boot is about 25 s, against a target of tens of ms.
- **Worldgen:** 5x Java, last.

## Method

1. **Count before you guess.** Break the total down by kind:
   - bytes by packet id and custom-payload channel (perf.ps1 reports both);
   - RSS by subsystem;
   - tick time by native callback per mod.

   Earlier finds that started this way: 90,000 display entities, 268,789 block states with only 27,413 distinct property maps, and 6.87M positions copied per tick for 63 displays.
2. **Profile the hot path.** Use `perf record -g` with `perf report`, or `cargo flamegraph`, on the `pack` binary during a bench. Fix the top entries, not whatever is easy to grep for.
3. **Change the structure.** Indexes instead of scans, data that isn't sent or stored at all, work that runs in parallel. Micro-tuning comes last.
4. **Measure A/B on the same machine.** Interleave base and head, at least 3 pairs, and take medians.
5. **Prove output identity** with hashes, scenario checks or the differential harness. Passing tests alone don't prove it.

## Linux VM recipe

```bash
# Server jar for the reference and for pumpkin-data (same steps as .github/workflows/perf-gate.yml).
# Fetch cache/mc-26.3/server.jar from piston-meta, then:
export PUMPKIN_MINECRAFT_SERVER_JAR=$PWD/cache/mc-26.3/server.jar
# PowerShell 7 runs the scripts on Linux: install it with apt, snap or the release tarball.

cargo build --manifest-path engine/Cargo.toml --profile pack -p pack-dev -p moddedmc-bot
cp engine/target/pack/{pack-dev,moddedmc-bot} /tmp/head/  # then build the base commit into /tmp/base/
for m in create createaddition; do pwsh scripts/pack-mod.ps1 -Crate $m -OutDir /tmp/mods; done

pwsh scripts/perf.ps1 -Scenario tests/bench/p1-create-factory-304.txt -Port 26161 \
  -Server /tmp/base/pack-dev -ServerCommit <base> -BotExe /tmp/base/moddedmc-bot \
  -ModsDirectory /tmp/mods -Companion   # prints the path of its summary.json
# Repeat for head on port 26163, alternating, 3+ pairs. Then:
node scripts/perf-gate.mjs --base b1.json b2.json b3.json --head h1.json h2.json h3.json --report-only
```

- **Benches:**
  - `tests/bench/`: lag machines, `perf-explore`, `perf-idle`, `perf-boot`, and Create factories, trains and windmills.
  - New scenarios come from `scripts/new-perf-scenario.ps1`.
- **The CI perf gate is not your proof.** It only benchmarks the server without mods, and only when a file in `tests/bench/optimised-paths.txt` changed. A mod or host PR "passes" it without being measured. When your PR lands, add its hot files to that list so the gate protects them.
- **Client-visible changes:**
  - Real-client checks use the harness (`docs/CLIENT-HARNESS.md`).
  - If your VM can't run a client, leave visuals alone and say so.

## PR requirements

The PR description must include:
- a table of every changed metric (TPS, mean, p99, RSS, wire bytes per channel), each with base → head medians, the pair count and both commit SHAs;
- the exact commands you ran;
- what proves the output is unchanged.

Don't quote computed figures ("55% fewer bytes") as results; measure them on the wire. If you couldn't measure something, say so and don't call it a win. Update `docs/perf/STATUS.md` when a headline number moves.

## Mistakes already made (12-10 review)

- **#3001** raised a presentation refresh from 20 to 45 ticks against a 60-tick client lease, so one late packet now hides the model. That's a lower setting, not a win.
- **#3026** freed RAM by reopening the pack zip and re-reading its whole index on every asset request.
  - Measured on the full 97,275-file pack: 644 ms per request, against 0.6 ms with an index parsed once.
  - The companion fetches assets one at a time, so a first join could take hours.
  - Saving RAM by making a path 1,000x slower is a regression.
- **About 24 PRs, 12k diff lines, no measurements:** mostly cuts to allocations and FFI calls on code no profile had shown to be hot.
