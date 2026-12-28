# Future stock moving-view actor re-pair receipt (engine #618)

**Source-only readiness; not run or qualified.** This opt-in fixture lives
outside ordinary `tests/scenarios` discovery. The app pin at preparation,
`876ed03cefe10107e595fd8aafaf137ba7d39b6f`, predates [engine #618](https://github.com/devmogged/mmc-engine/pull/618)
(`ee8c9cf92a0804b59af3c7b865dae46fe186cbb6`). Only use it after the actual
app gitlink is separately qualified and contains that merge. It is not
authorization for a live test, a new pin, a benchmark change, or replay of
any held engine/benchmark/chunk-eviction scope.

The offline checker also recognizes the explicitly verified current engine
`d06740ebd2739f98afb125ea2f076abf1cb89037` (descendant of #618), whose packet
registry metadata version is `778`. Its selected packet and actor IDs are
validated exactly, and its 26.4.1 LOGIN omits the old hashed-seed and debug
fields. The historical `777` registry and LOGIN checks remain unchanged. The
registry metadata version selects the decoder; it is not inferred from capture
bytes or a claim about a negotiated handshake. This is source-only synthetic
compatibility, not a new fixture run or a current runtime qualification.

## Observable checks

The original native static observer and visible-chunk-border scenarios
measure ages and terrain independently. They do not show old-only
watchers actually receiving actor removal and subsequently the same actor
being paired again when the watched set changes. Here:

- Two far-separated, explicitly force-loaded actor chunks have a solid pad,
  one distinct tagged paper/stick stack and one experience orb apiece,
  with four known unique UUIDs. They fall normally and must have their exact
  native identities, actual position, payload/count, ground state and zero
  Motion. No artificial sleep flag, gravity override or replacement actor.
  NBT access can wake resting entities, so the initial read is followed by
  120 measured native ticks; subsequent movement checks use loaded cells,
  actual spectator positions and ordinary type/tag/radius selectors **without**
  NBT reads until both captures have ended. Only spectators view the actors.
  This is a resting, sleep-eligible setup; the internal tracker-sleep flag
  and optimization branch are not directly exposed by the stock bot.
- With native login view and simulation distance 3, the two actor centers
  and the intermediate parking center (all seven or more chunks apart)
  have distinct decoded terrain markers. Each actual viewer in each phase
  must receive its current terrain and observe exactly one of each actor
  type in the near cluster and zero of both types elsewhere.
- Both viewers begin parked, move to west, then A moves east and back
  while B stays west, B moves east while A stays west, then both swap
  positions before another measured sprint. The stationary observer is
  never allowed spurious removal/re-addition of its paired actors. The
  old/new watch subsets change without evicting the force-loaded actor
  chunks. Leaving a retained old-only chunk requires actual removal
  packets, independently of the entry behavior via the chunk-send path.
- Normal stop saves the four originals. A cold start uses two fresh,
  uniquely named spectators, never summons or repairs the actor data,
  verifies the same native saved UUIDs/payloads and again settles/rests.
  Its baseline has one viewer per cluster, then both swap, then A returns
  while B stays west. The restored UUIDs are the same; process-local entity
  IDs need only agree between the observers within each boot.
- Each distinct player has one final stock packet-capture fence. All nine
  phase pairs (18 distinct viewer markers) must be actual plain Java
  NBT-string system-chat packets, not server command acknowledgements
  alone. The offline checker validates the selected exact packet/entity registry
  metadata (777 or 778), complete raw frame boundaries, login distances, current center,
  old chunk forget, exact ADD_ENTITY/REMOVE_ENTITIES deltas at each
  marker, fixed UUID/type/position, and same-boot identity across both
  clients. No respawn, missing phase, duplicate/remapped actor or
  unnecessary fixed-view churn is allowed. It separately verifies every
  literal scenario step, measured clocks and acknowledged raw console
  responses in the proper completed native boot. The earlier generic
  native-brewing checker supplies the shared read-only bounded/raw-log
  parsing helpers; no brewing scenario is executed here.

These checks do not exercise movement prediction, Bedrock, player chunk
eviction, all visibility/tracking distances, arbitrary entities, graphical
rendering, or internal caching/sleep/performance metrics. Nor do they
guarantee that entry came solely through the sleeper optimization.

## Future execution contract (requires separate authorization)

Use a clean, separately qualified app checkout whose actual engine gitlink
contains #618. Record the app and engine commit IDs, same-source stock host
and bot binary SHA-256 values, the scenario and checker hashes, exact
registry files from that engine and the invocation. No mods, raw plugins,
original JAR/media, overlays or inherited caches. In this zero-mod scenario
the ordinary `-PackagedAssetsOnly` switch requires a positive archive count
and is not applicable; instead explicitly disable local release-asset
fallback with child-process `MODDEDMC_PACKAGED_ASSETS_ONLY=1`, clear
`MODDEDMC_ASSET_JARS`, preflight the owned fresh checkout/run and common
cache paths for metadata-only absence of JARs, and preserve the complete
native fallback/load diagnostics. Do not fetch or read original media.
This is not a #5058 positive-archive receipt.

Launch the existing runner from a new owned capture directory (actual
process working directory, not just a directory name in a PowerShell
prompt). Use absolute runner, scenario, `-Exe` and `-BotExe` paths,
a new absent repo-relative `-RunDir`, explicit free loopback port,
`-Seed 618 -ViewDistance 3 -SimulationDistance 3 -NoCache -FailFast -Keep`.
Set `MODDEDMC_BOT_CAPTURE=1` and `MODDEDMC_BOT_HARNESS=1` for that isolated
process. Never use `-Fresh` on an existing world. Confirm all four
`bot-NAME.packets` paths are absent before launch. The current bot writer
stores each unique connection's retained inbound frames in its inherited
process working directory; a later fence on that connection overwrites
the file, which is why only one final fence is issued per distinct name.
Retain the complete runner console, `scenario.log`, four captures, exact
world and invocation. All four must belong to this one scenario. Independently
check the empty actual mod stage and no fallback; the checker records
hashes and consistency but cannot authenticate a manually substituted
trace or prove the actual binaries' provenance by itself.

Only after the live scope is separately allowed, independently qualified
and its ordinary actual scenario succeeds:

```sh
python3 scripts/check_tracker_moving_view.py "$owned_capture_directory" \
  engine/pumpkin/assets/packets.json engine/pumpkin/assets/entities.json \
  "$retained_runner_console" "$retained_scenario_log"
```

Offline synthetic-only controls (ordinary Scripts discovery also runs them):

```sh
python3 -m unittest discover -s scripts -p 'test_port_tracker_moving_view.py'
```

A failure is evidence to preserve, not permission to weaken assertions or
repeat a held workload. No actual game, engine, SDK, production host,
existing scenario, CI workflow, performance gate or app pin is changed
by this readiness fixture.
