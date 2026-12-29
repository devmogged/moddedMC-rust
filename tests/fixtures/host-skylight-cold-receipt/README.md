# Residual native cold skylight diagnostics (#2576)

These are two authored **unrun** opt-in native diagnostic scenes, not a
stock/Java parity run or a claim that the original cold-load discrepancy
still occurs. The historical issue reports seed 1795016550555834739,
center skylight 7 instead of 6 on one cold first cover, and a later
owner report of 8. Use the same seed and existing 17×17 floor/roof
geometry at x1042..1058, z1022..1038 (dirt y299, stone roof y302,
center sample 1050 301 1030). The existing fully-loaded regression
`tests/scenarios/host-skylight-roof.txt` remains unchanged and is the
source for the two cycles, open 15/15 controls and ordered geometry samples.

Both new arms use the existing native `host-sky-light` fixture and the
same remote creative bot at (3000.5, 300, 3000.5), **different from the
old near-roof bot**. This keeps a player connected without intentionally
adding near-roof player-view tickets. They differ only in the force
rectangle and the full arm's additional initial all-ready gate:

- **CORNERS:** force the four chunks touching the roof, and require the
  same four corner positions loaded before preparing the floor.
- **HALO:** require the same four loaded corners, plus the original
  full 6×5 forced chunk covering 1008..1103, 992..1071 and its exact
  30-position loaded guard before preparing the floor.

The pinned d067 force-ticket implementation requests Full neighbors
around ticking chunks; generation is asynchronous. Even the minimal
arm may have a ready halo. No cold state is inferred from a force
rectangle, elapsed wait, bot position, or the absence of a full marker.
Each pre/post window records the actual 30-position full guard if it
succeeds and complementary `execute if/unless loaded` witnesses at
four outer halo positions (1008,302,992; 1008,302,1056; 1088,302,992;
1088,302,1056). At this pin `execute loaded` tests the world's actual
loaded block lookup. These are sequential observations, not an atomic
snapshot or proof of readiness at the center sampling instant.

Each cycle waits for the exact open center 15/15 sample, observes a
pre window, places the roof and obtains the first one-shot center
sample after the fill acknowledgement without retrying for 6. Observe
the post window, then sample the original left/right edge, roof block,
and block above. Uncover once and repeat. Both sky and raw brightness
are recorded in their 0..15 domain, not coerced to the expected 6 or
treated as a stock comparison. The existing SDK fixture directly
reports both optional values at the loaded position.

The retained log checker requires the actual current engine's ordered
unsigned /say broadcast and plain announcement echo pair for every
logical boundary and readiness marker (engine 8619917b's
server/mod.rs broadcast_message and command/commands/say.rs). It
refuses a missing/reversed/mismatched pair or repeated logical marker;
separate captured bot lines may legitimately interleave the two echoes.
It also requires exact ordered boundaries, one normal native boot and
stop, no current case-sensitive native storage failure markers despite a
zero wrapper exit (raw lines preserve the exact trailing-space chunk
prefix; normal client packet-flush warnings are not storage failures),
complete separate pre/post witnesses
without contradictory markers, the full guard in every HALO window,
exact fill/sample grammar and the two open controls. The minimal arm
must positively observe at least one unloaded outer witness in its
**first PRE** window to classify the pair as native observations.
All witnesses ready (even with a missing full guard) is explicitly
non-discriminating, exit 2, and incomplete/contradictory evidence is
invalid, exit 1. Neither outcome is a gameplay failure or a successful
stock parity test. Even a discriminating pair proves only these
observed native readings, not why a value differs or continuous
neighbor readiness at the sample time.

## Future isolated verification only

Use exact matched current private native host, bot and built
`tests/fixtures/host-sky-light` fixture (see the original fixture's
build/stage instructions, `target/fixtures/host_sky_light_fixture.dll`).
Preserve separately verified source/engine/artifact hashes, the effective
seed and full scenario logs. The raw DLL fixture is not a packaged MMC
SHA receipt. Use fresh distinct owned run directories and actually
available ports. The examples use the original Windows native fixture
path; never substitute a frozen old kit, run against a normal world or
acquire a real client/reference here.

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/host-skylight-roof-corners-diagnostic.txt -RunDir run/skylight-corners-diagnostic -Fresh -Keep -FailFast -NoCache -Port 25565 -Seed 1795016550555834739
./scripts/scenario.ps1 -Scenario tests/scenarios/host-skylight-roof-halo-diagnostic.txt -RunDir run/skylight-halo-diagnostic -Fresh -Keep -FailFast -NoCache -Port 25568 -Seed 1795016550555834739
python tests/fixtures/host-skylight-cold-receipt/verify.py run/skylight-corners-diagnostic run/skylight-halo-diagnostic
```

Require actual independent scenario PASS and normal exits, matched
artifacts and complete retained runs. The ports shown are not reserved.
A future matched original/stock transient observation at the same
geometry, seed and comparable readiness remains separate; settled
saved-light comparison alone cannot establish the earlier transient.
No actual native or stock runtime has been run by adding these files,
and issue #2576 remains open.
