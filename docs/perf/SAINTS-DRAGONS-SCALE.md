# Saints Dragons noncombat scale benchmark plan (#2512)

**Status: inert and unqualified.** This is a readiness design, not a runnable
benchmark or a measured result. There is deliberately no
`tests/bench/lag-dragons.txt`, dispatch entry, workflow change or executable
flight scenario. The missing source-authoritative full-window actor state
observer is an explicit blocker.

The [machine-readable plan](saints-dragon-scale-plan.json) specifies separate
0, 1, 10, 50 and 100 actor cases for idle and autonomous flying. This covers
only noncombat work; no fighting, targeting or damage workload is proposed.

## What the existing receipts actually measure

The latest retained history at the time of this audit is
[perf-history line 16](https://github.com/devmogged/moddedMC-rust/blob/b24caf8c79e84b8e290cb9ec67339a45acc37e0a/history.jsonl#L16),
[run 51816629378](https://github.com/devmogged/moddedMC-rust/actions/runs/51816629378),
[Blacksmith job 160193808086](https://github.com/devmogged/moddedMC-rust/actions/runs/51816629378/job/160193808086)
on December 25, 2026. The matched host/bot records use AMD EPYC, 16 logical
processors, seed 20261126, view/simulation distance 10, main
`4090b0d5` and ten-perf-merges-earlier reference `ae4e4e3b`. The
history records exact native archive, server and bot digests.

| Pack-loaded idle/boot metric | Earlier reference | Measured main |
| --- | ---: | ---: |
| Fresh process to ready | 44.62 ms | 41.62 ms |
| Restart process to ready | 21.35 ms | 22.50 ms |
| Idle mean tick | 1.016 ms | 0.809 ms |
| Idle p99 tick | 1.837 ms | 1.536 ms |
| Steady process RSS | 145.95 MiB | 123.93 MiB |
| All wire bytes per watching player | 388.01 KiB/min | 274.60 KiB/min |

These are single-pack **idle player** comparisons, not idle dragons. The
actual suite runs `perf-boot` and `suite/idle-player` only for each individual
mod. The latter has no explicit dragon spawn/count/state probes. The two
actual player join coordinates were different (89.5,137,-12.5 versus
94.5,129,-24.5), and the retained record saw 625 versus 529 loaded chunks.
Both records include missing-resource placeholders; the earlier reference
also logged a missing structure start. Do not subtract these results as
isolated per-dragon cost or use them as current-main numbers. The separate
December 15 i7-12700H ledger rows were also single-pack idle-player tests
with desktop load and one trial, not controlled actor-scale evidence.
The retained December 25 evidence artifact has logs and samples, not a
new actor workload; no asset archive retrieval is needed to read this table.

## Proposed comparable cases

Use the exact same authorized package policy, independently pinned native
server, engine, bot, harness and fixture digests, seed, client flags,
compression, view and simulation distances, host allocation and observer.
The coordinate and actor grid in the JSON are proposed geometry, not a
qualified arena: verify actual loaded chunks, clear space, support, distinct
actor identities, and observer position/rotation before measuring. Use
physically comparable geometry and the complete mode-zero case as the
baseline for each mode, with at least three interleaved matched pairs.
Do not run if the required identity or state witness is unavailable.

The already merged [noncombat formation fixture](../../tests/scenarios/saints-dragons-owner-formation-look.txt)
from #5052 identifies one locally registered adult Cindervane
(`saintsdragons:cindervane`, ravager carrier). It binds actual creative
taming and the same saved actor identity to the real follow goal and flight
route in a selected debug brain. `taming.rs` keeps the tamed mode (follow or
stay); `flight.rs::active` is transient. A future workload must verify each
actual adult/tamed actor and active AI, not freeze it with `NoAI`; use live
grounded stay for idle, and actual autonomous owner-follow flight with no
landing or combat target for flying. Never assume a tagged carrier or a
fixed count of summon commands is the actual live registered population. The adult Cindervane also uses attached
presentation displays. Keep logical dragon count separate from any observed
tracker/display population; count all actual display and presentation traffic,
not an inferred number of displays per dragon or filtered actor-only subset.

## State qualification is still missing

The native presentation uses clips selected partly by velocity, grounding,
transitions and landing. It does not expose the exact transient autonomous
flight flag of every Cindervane. Altitude, a renderer's flight pose, a saved
tame order and a single selected debug response cannot establish that all
actors flew throughout a timed window. Sampling a selected source brain before
and after a window may establish endpoints only. At 100 actors the sequential
selection itself is an additional, nontrivial workload.

Require a separately source-reviewed bounded **read-only** state observer
keyed to the actual server UUIDs and current runtime actor identities, with
no debug overlay or other measurement traffic and no gameplay mutation.
For a continuous-state claim it must witness the exact logical actor set,
live/adult/tamed status, active AI, requested order, actual transient flight
state and absence of combat targets every measured game tick. Require
follow-owner running and nonlanding for flight. Any missing tick, missing or
new UUID, unsupported sampler state, or wrong requested state leaves the
row unqualified. The same sampling policy and its overhead must be visible
on both matched sides and the zero baseline. A bounded sampled result may
be reported solely as sampled, with exact coverage; it cannot silently
qualify this full-window claim. No existing product code or benchmark
implements this observer. Do not enable it or substitute debug traffic in
the timed window as part of this preparation.

## Required future receipts

- The opt-in packaged-only benchmark wrapper must retain the actual verified
  complete raw scenario log SHA-256, every boot's exact predeclared .mmc
  names and hashes and unchanged final staged set. It must not discover or
  hash inherited release JAR paths, and must preserve unqualified evidence.
  This is a pinned-host local fallback receipt, not media/license inspection.
- Preserve actual measured game time, wall seconds, tick window statistics,
  RSS/peak RSS samples, CPU, and raw wire bytes by packet ID and custom
  channel. `scripts/perf.ps1` already retains these data in summary.json;
  `perf-suite.ps1` currently publishes only aggregate traffic and the last
  summary window for this idle workload. Require zero
  `moddedmc:debug_overlay` frames during timed traffic. Bind the fixed real
  observer and complete decoded visible chunk set before timing; count late
  packets rather than filtering them out of the measure.
- Match actual fresh/restart boot and loaded registration elapsed
  (`moddedmc: loaded N mods in ...`) with the generated pack's local byte
  count/digest and host `moddedmc: resource pack timing` fields:
  preparation, build, archive, total, reuse and snapshot. The ordinary
  existing pack idle history does not provide these isolated byte/stage
  measurements. Distinguish a stock/placeholder package measurement from
  a full released-package result; no original media acquisition or playback
  belongs in this readiness plan.
- Preserve the per-mode zero case and exact interleaved same-configuration
  trials before calculating an incremental per-actor estimate. Report raw
  values and the difference from zero at each N, rather than treating the
  whole process's RSS or total network traffic as N dragons' cost.

See the JSON plan for the receipt field groups. The absence of a full-window
state observer remains a blocker; this does not close #2512.
