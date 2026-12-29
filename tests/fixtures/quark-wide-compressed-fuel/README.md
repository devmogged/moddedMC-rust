# Quark wide compressed-block fuel readiness

This is an authored, **unrun** source-matched native scenario for the held
wide-fuel configuration draft. It does not replace the existing ordinary
compressed-property tests or claim a furnace, GUI, or restart pass.

The ordinary furnace receives one marked charcoal block and one raw iron via
the real Survival bot menu. The blast furnace receives one marked blaze
lantern and one raw copper through the same ordinary quick-move path. Their
configured totals are 72000 and 150000; the latter's native fast path must
report 75000. The zero-duration stick block must remain with the player,
including its exact mark, while the third furnace has the input and no fuel.
The first two outputs remain in the furnaces at shutdown. Both still-wide
remaining counters must match exactly across an independently completed
frozen fence and a cold, start-frozen pack-dev launch.

After those readouts, a new paid raw iron input must finish without another
fuel item. Taking the two iron and one copper output through the actual menus
must leave the output slots empty; the zero-duration control remains unpaid.
This is a native bookkeeping/custody check, not graphical/original-client
parity or a wall-clock duration benchmark.

## Future verification (only on an authorized isolated matched runtime)

Use a fresh private run folder and unused port; match the exact current draft
commit, its engine gitlink, built pack-dev and moddedmc-bot, and its exact
Quark package. Do not use stale previews, unrelated launcher profiles, public
tunnels, external media acquisition, or weaken platform admission gates.
A supported disabled-updater/no-outbound test environment must already exist.
The existing runner's packaged-only source path is required.

From the repo root, with the matched private builds already available:

```powershell
./scripts/scenario.ps1 -Scenario tests/scenarios/quark-wide-compressed-fuel.txt -RunDir run/quark-wide-fuel-proof -Fresh -Keep -FailFast -NoCache -PackagedAssetsOnly -RequiredMmcCount 1 -Port 25565 -Seed 12345
python tests/fixtures/quark-wide-compressed-fuel/verify.py run/quark-wide-fuel-proof
```

Use an actually unused port (including its resource-pack listener), not the
example port if occupied. Require the actual scenario PASS, both normal
process exits, the immutable matched host/bot/package SHA-256 identity, the
retained scenario.log and staged config. The separate checker requires exact
copied configuration bytes, ordered same-package boot and completed-frozen
receipts, all control markers, and one exact unsuffixed >65535 NBT Int
readout for each furnace in each frozen window. It refuses mismatched,
ambiguous, short or missing counters. A checker success alone is not runtime
evidence or a substitute for the actual isolated harness PASS.

The Python unit tests use **synthetic** log lines and only validate the
receipt logic/source setup. They never launch the server or access media.
