# Displaced active patrol wait — future exact Recruits acceptance

Opt-in native fixture for the #3780 land PatrolLeader wait correction
(`ccf1e87b`) and the still-open five-port navigation issue #2317. This is
a new discriminator, not another execution of the existing route/turn/cold
scenarios. It is **not** in `run-all`. No live game or graphical test has
been run for this fixture.

The existing Noble setup hires one original actor using 64 actual Survival
emeralds, with a retained villager preimage, assigns the blue passive group,
and starts the owner's authored two-waypoint land route. Record the owner's
and hire's real UUID. Let the actor arrive; then freeze and sprint exactly 40
game ticks to prove an actual nonzero first-waypoint wait. The only subsequent
intentional modification to the actor is one position teleport three blocks
from that same waypoint (squared distance 9, strictly between the original
arrival threshold 5 and corrected re-approach threshold 25). No edited timer,
route, identity, target, inventory or navigation state.

The frozen readbacks must show the *same* original actor, owned blue passive
route ID, index and remaining wait immediately after displacement, then
remaining minus four seconds after 80 actual game ticks while the actor
remains there rather than re-approaching the old waypoint. Finally another
480 ticks must take that same actor to the authored second waypoint with
index 1 and a positive remaining wait. The separate tagged stone item has a
positive pickup delay longer than the measured 600 ticks, provides independent
native Age readbacks and cannot serve as an upkeep/food input.
Each frozen sprint must produce the actual bot-observed native sprint-report
system message after the ticker has joined the world work, before these
frozen state reads. That report is not a tick count: native item Age must reach 40, 120 and
600, and independent world clocks must advance 40, 0, 80 and 480 exactly.

The pinned native NBT display folds ByteArrays after 128 bytes; the verifier
requires that actual folded prefix and *separate* actual indexed signed-byte
readbacks on the frozen actor, not a fabricated full payload. It expects the
standard fresh hired actor's v27 spawn-bonus suffix wrapping v11 (the exact
source codec of this draft). The fixed offsets read route flags/index,
remaining seconds and its retained ID. The owner/banner identity, class,
Wander/passive state, first 43 saved original-villager bytes/length and
route ID must remain identical. This is a narrow fixture-specific readback,
not a generic save codec or a guarantee for all possible saved layouts.
Different wrappers, missing state, old-waypoint reacquisition, unchanged
timer, missing/changed actor, and mismatched game clock are failures, not
exceptions to allow. The existing authored route command and physical
arrival readbacks establish the two actual waypoints. No army, mounted,
upkeep, tactical/target or cold-restart behavior is being qualified here.

## Future controlled execution (not executed)

Only after an independently authorized exact source/engine/host/bot/package
qualification with the existing supported isolated offline/no-outbound
environment (including telemetry and updater controls), use the ordinary
runner. It must get a fresh owned path under `run/`, distinct loopback port, this
exact seed, one matching `recruits.mmc`, no original asset/JAR retrieval or
fallback, and the packaged-only flag. If the required runtime/input/config
is unavailable, stop; do not substitute an old artifact, retry a held scene,
or weaken the predicates. The current source-maintenance draft's old
preview is not a runtime receipt for this fixture.

Example invocation in that future approved environment (choose actual
verified inputs and a new run path):

```powershell
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/fixtures/recruits-displaced-patrol-wait/scenario.txt -Exe <exact-host> -BotExe <exact-bot> -ModsDirectory <exact-package-dir> -RunDir run/<fresh-owned-name> -Port <isolated-port> -Seed 1799152104185914547 -RequiredMmcCount 1 -PackagedAssetsOnly -NoCache -FailFast -Keep
```

Retain its stdout transcript, full raw scenario log and independently
measured input/staged package digest (as well as the actual bound
host/bot/engine/source provenance). A successful runner alone is
insufficient:

```text
python3 scripts/check_recruits_displaced_wait.py <transcript> <scenario.log> --package-sha256 <independently-measured-sha256>
```

The checker matches the exact authored/expanded directives and ordered
actual raw acknowledgements, one normal packaged boot, its independently
provided package digest and complete raw log digest. Synthetic unit
controls exercise the checker, not the game. Neither this fixture nor a
source/unit pass closes #2317 or qualifies actual runtime, assets, GUI,
navigation through all terrain or the whole Recruits port.
