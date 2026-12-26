# Future ordinary villager cross-region POI acceptance (engine #614)

**Opt-in Java 26.3 source-only readiness, not a live or engine-adoption result.**
[Engine #614](https://github.com/devmogged/mmc-engine/pull/614) merged
`83d6717c46223be282746569e47cfcc61f410fa3` implements incremental POI
region saving and indexed POI queries. Its actual native unit tests cover
unchanged compressed records, emptied chunk removal and negative/positive
region queries. The existing app `survival-villager-job` fixture checks a
single nearby composter and profession only. This separate stock scenario
adds future end-to-end job-site memory, block replacement and clean cold
restore coverage across a true region boundary, **not** another raw cache
test or performance benchmark. The app engine pin at preparation,
`876ed03cefe10107e595fd8aafaf137ba7d39b6f`, predates #614.

## Observable gates

- The selected flat stock pen at z=1032 spans block x=-1/0, corresponding
  to chunk x=-1/0 and actual POI regions (-1,2)/(0,2). The first ordinary
  adult village worker is confined to the negative x side by a three-high
  solid perimeter (the positive x=0 workstation is built into its wall).
  The engine's ordinary POI acquisition calls pathfinding with stock
  workstation reach range 1, so the adjacent inside cell is reachable
  without crossing into the workstation's chunk. Both the physical pen
  and actual original villager position are observed; no authored Brain,
  profession, NoAI, target, artificial POI or trade XP. Another ordinary
  farmer, more than the native 48-block acquisition scan away, stays in a
  normal independent pen with composter (5,300,1160). Independent nearby
  Creative players keep the actual areas active; nothing relies on a
  dormant chunk/eviction path. Both chunks of the crossing pen and the
  control chunk are explicitly force-loaded.
- Fresh startup: exact seed, original two distinct tagged UUIDs, both
  unassigned level-1 adults with zero XP, no job or potential-job memory. Set ordinary native
  composter blocks, observe the complete crossing pen perimeter and
  actual loaded area, then advance **600 actual game ticks** at the
  fixed daytime-work setting. Require exactly one actor of each tag, the
  same original UUIDs, actual negative-side boundary actor position and
  native farmer professions. Exact saved-memory-shaped NBT predicates
  require `Brain.memories."minecraft:job_site".value` in Overworld at
  (0,300,1032) for the boundary worker and (5,300,1160) for the ordinary
  control. These are authoritative real entity state, not a command
  assigning a villager profession.
- First clean cold boot starts frozen. Re-observe the same actual UUIDs,
  intact full wall, job-site locations/professions, both native blocks
  and actual negative-side position **before any active tick** (the actual game time must match the prior
  saved observation and the native game-time bracket must advance zero). Remove the original positive-side
  composter via ordinary block replacement, not by erasing its Brain;
  after 400 measured ticks require the same adult worker unemployed and
  both its job and potential job memories absent. Hold the absent site
  for another 160 actual ticks; old-site stone, no stale/reacquired
  memory, and independent original farmer unchanged.
- Mirror the actual pen while frozen. The explicitly witnessed
  same-world setup teleport repositions **only the original now-jobless
  boundary actor** to positive x; it neither supplies a job nor changes
  its attributes/Brain. Observe actual mirrored empty state and absence
  of the original POI block, then create the new negative x=-1 composter
  and check the full mirrored wall. Advance 600 actual ticks. Require
  the same original adult on the positive side, native farmer profession
  and exact Overworld job memory at (-1,300,1032), old site still air,
  distinct ordinary control unchanged.
- Second clean frozen cold boot independently witnesses those same
  identities, actual positive-side position, intact full mirrored wall,
  old site absence and saved exact job memory before any tick (another
  exact zero-clock bracket). Another measured 160 ticks must retain the
  same qualified native jobs. No trade, cold summons, job-memory repair or
  custom host/mock actor. All direct UUID/count and Pos readbacks are
  part of their own named native conditions. A boundary actor must stay
  in its expected physical side and pen; the source wall geometry is
  fully checked before each acquisition and each cold receipt. A single
  observed profession without the exact site/identity is insufficient.

The actual stock POI job behavior at these carefully constrained sites is
the intended acceptance, not internal cache hits, a terrain save byte
comparison, exact villager navigation time, all villages, breeding,
trade behavior, other dimensions, active chunk eviction or Bedrock.
The normal measured engine-pin performance gate stays unchanged.
Nothing here executes or replaces any prior held workload.

## Future execution and retained receipt (requires separate authorization)

Before any live use, require a separately qualified app build containing
#614, exact source-matched native host and bot, and record both commit IDs,
actual binary SHA-256, the scenario/checker hashes and invocation. Only
the existing stock console scenario runner is used, with a clean owned
checkout, new absent repo-relative `-RunDir`, distinct free loopback port,
absolute exact `-Exe` and `-BotExe` and scenario path,
`-Seed 614 -ViewDistance 3 -SimulationDistance 3 -NoCache -Keep -FailFast`.
No real player data, .mmc, raw plugin, original JAR/media, overlays or
inherited resource cache. The zero-mod fixture cannot use the positive
archive-count `-PackagedAssetsOnly` switch. Instead independently
preflight a fresh owned checkout/run/common cache ancestors (metadata
only), set `MODDEDMC_PACKAGED_ASSETS_ONLY=1` for the child process, clear
`MODDEDMC_ASSET_JARS`, and check actual fallback/load diagnostics. No
media bytes accessed. Don't use `-Fresh` on an existing world. The
normal stop saves both native villagers; two subsequent cold starts use
the same world and distinct isolated viewer names.

After an independently authorized actual run succeeds, retain the
complete runner console and actual raw `scenario.log` from that one run,
along with the owned stopped world and source/binary provenance. Verify:

```sh
python3 scripts/check_poi_region_jobs.py "$runner_console" "$scenario_log"
```

The checker uses existing bounded log/runner-literal helpers; requires
three actual readiness-to-normal-stop ranges, each literal directive,
every successful acknowledgement in its own corresponding ordered raw
boot, exact three seed receipts, all named native conditions, exact
tagged actor counts and original UUIDs, finite actual positions inside
their expected side of the pen, and measured tick intervals
600,0,400,160,600,0,160, with no unmeasured tick change between intervals
or the last saved clock and the next cold startup. The zero windows surround actual cold
saved-memory/identity checks. Raw log hashes and source-matched artifacts
remain externally necessary; this is not attestation of arbitrary edited
logs or a direct POI file verifier.

Ordinary synthetic/source tests only:

```sh
python3 -m unittest discover -s scripts -p 'test_port_poi_region_jobs.py'
```

A failure is evidence, not permission to weaken assertions, repeat a
held engine/pin benchmark or substitute another host. This fixture has
not run a game and does not change the production pin, engine, existing
host/bot behavior, ordinary scenarios, performance gate or CI workflow.
