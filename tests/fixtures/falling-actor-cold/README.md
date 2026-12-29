# Native registered falling block, actual in-flight cold restore (#2146)

**Opt-in authored-fixture readiness, not a gameplay result.** The original
[#2244](https://github.com/devmogged/moddedMC-rust/pull/2244) implementation and
[#2272](https://github.com/devmogged/moddedMC-rust/pull/2272) consumer already
verified stable support and a saved *pending* fall after support removal.
The exact existing repository-authored host-block-properties library stages
one entityless abi_properties:falling with two logical stage variants and
calls the ordinary block_physics::set_falling. It remains completely
unchanged. This distinct scenario covers the explicit #2146 request to
restart with a block **already in flight**, and a real unsupported Survival
placement, not another pending-tick replay.

## Actual future native gates

- Fresh seed 2146, one forced loaded chunk with a witnessed stone pad at
  y=248, a separate high standing/click support, air beneath the intended
  sources at y=300, and one ordinary stage=1 block on solid support.
  Both boots start frozen. Measured setup/observation time brackets must
  advance zero ticks. A normal Survival player with actual selected
  slot 0, physical position and two genuine registered items performs one
  real stock bot side-face use. Require the actual default stage=0
  block in the unsupported cell and exactly one item remaining. The
  separate stage=1 unsupported block is set by the ordinary console block
  mutation, to exercise nondefault carried-state serialization; it is
  not a second paid player placement. The fixture never summons a falling
  entity or edits its saved data.
- After one actual game tick both unsupported source blocks still exist
  and there is no local falling actor. After another five measured ticks
  require both sources empty, both landing cells still empty, exactly
  two native falling actors, one of each original carried state named
  by actual serialized BlockState.Name and Properties.stage.
  For each stage independently observe exact count one, nonzero native
  UUID, complete finite actual position in its own high column, and
  positive native falling Time at most six. Neither source is replaced
  after this point. The supported control remains in place and no
  local loose item is present. The first-tick observation distinguishes
  immediate conversion from scheduler-based delay; the source currently
  uses the vanilla two-tick scheduling delay (this scenario does not
  measure the exact emergence tick inside the following five-tick
  interval).
- Save and stop normally while those actors actually exist. Rejoin
  the same saved player in a **frozen** second boot. Require the same
  two actual native actors, exact original distinct UUIDs, stage
  predicates, position and Time, still-empty source and landing cells,
  still-supported ordinary block, saved player remaining item and no
  local loose item. Actual game time must equal the previous boot's
  frozen final observation before either actor ticks again. No replacement
  actor, new block, player item repair, authored UUID or manual fall call
  during cold restore.
- After a further measured 120 native ticks, the two corresponding
  bottom cells must contain the original exact stages (0 and 1),
  source cells and cells immediately above the landing states must be
  air, original supported stage=1 must remain, no remaining local
  falling actor or loose item, player still exactly one total registered
  item. The paid arm has maintained exact one-in-inventory plus
  one-landed custody; the command-authored independent arm is not claimed
  paid. The complete run is not an arbitrary storage/crash, other
  dimensions, unsupported block collisions, all falling materials,
  initial/prepared pending save, dust RGB or actual graphical proof.

The opt-in scene uses current public native FallingEntity's own
BlockState codec (Name and Properties map), UUID, Pos and Time, and the
current host's existing falling behavior. The native set_falling SDK
has no dust RGB choice; the original issue's optional custom dust and
real Java 26.3 model/particle appearance remain separately open. No
original Alex's Caves package, source media or asset/JAR is required
or acquired here.

## Future authorized run and exact receipts

Use only an independently qualified, current source-matched **project-owned**
Java 26.3 native host and bot with the real matching application/engine
commits (the known source base for this test is the current app engine
pin 283a0a10320109d9fa1584f3f633b9bdf66fae71). If they or an authorized
offline compiler cache are unavailable, stop; do not substitute an old
binary, acquire original assets, fetch dependencies or rerun a held case.
Use a fresh owned source checkout/temporary paths, isolated loopback only,
no normal player profiles, no network acquisition. The runner's generated
config disables telemetry and Bedrock authentication; before a live use,
also require a supported, explicitly disabled update-checker config or
already-authorized offline execution environment that prevents outbound
requests. Do not assume the runner disables update checks (the current
engine config defaults enable them), modify global config, or change
a required workflow/benchmark.

The existing fixture crate has its own locked manifest. A future separately
authorized proof can build exactly that source from an available offline
cache using the pinned Rust toolchain and its ordinary pack profile:

    cargo build --offline --locked --profile pack --manifest-path tests/fixtures/host-block-properties/Cargo.toml --target-dir <owned-target>

Pack only that already built native library using the included pack.py
into a new owned empty directory. The created archive has just mod.json
and one correct native library, no assets, data or original media. Record
the actual library, .mmc, server executable, bot executable, scenario
and receipt checker SHA256, native build/source identity, and clean source
commit/engine gitlink. Use the existing scenario runner, with one exact
regular archive, absolute explicit executable/bot/scene/mod-directory
paths and a previously absent **repository-relative** run dir. No
inherited archive/cache, no -Fresh on real player data, no vanilla JAR.

    pwsh -NoProfile -File scripts/scenario.ps1 -Scenario <absolute-scene> \
      -RunDir run/<new-owned-case> -Exe <absolute-native> -BotExe <absolute-bot> \
      -ModsDirectory <only-authored-package-dir> -PackagedAssetsOnly -RequiredMmcCount 1 \
      -Seed 2146 -Port <owned-loopback-port> -ViewDistance 3 -SimulationDistance 3 \
      -NoCache -Keep -FailFast

This is a command shape for later authorized offline execution, not
authorization to launch it now. Ensure the process environment and native
config meet the preceding no-outbound condition first; the unchanged
runner's packaged-only preflight refuses a preexisting run directory.
The two raw stored boot receipts must report the exact one package SHA
and actual package identity; independently compare the staged .mmc against
the source archive and retain the complete runner stdout/stderr and owned
scenario.log after successful stop. Use the source-matched checker:

    python3 scripts/check_falling_actor_cold.py <runner-console> <scenario-log> \
      --package-sha256 <independently-measured-package-hash>

The checker requires exact literal directives, actual acknowledgements in
their own ordered raw native boot, exactly one expected native package per
boot, packaged-only completion with raw log hash, the original distinct
UUID/position/time pairs and exact stage count, measured intervals
0,1,5,0,120, two exact seed and total paid item observations and a normal
final stop. It does not attest arbitrary untrusted fabricated logs or
replace source/binary/provenance checks.

Ordinary tests only model synthetic receipt data and reject missing or
changed actual evidence:

    python3 -m unittest discover -s scripts -p 'test_port_falling_actor_cold.py'

No game has been run at preparation. These files do not alter the
production SDK, host, engine pin, existing test scenario, CI or performance
gates. #2146 remains open until its outstanding actual and graphical gates
are satisfied.
