# Opt-in real-client Safety Net landing evidence (#4503)

**Not a passed graphical test.** This adapts the earlier #3779 test-only scene
(`farmersdelight-safety-net-landing.txt` at `6cf027ac`) to the merged #5050
observer. The older #4773 real client 52/52 result observed a standing Safety
Net rebound, but its crouching test used a Create Seat, not a Safety Net.
Neither that receipt nor earlier headless health tests establish this
three-way result.

## Required future build and isolation

The current app pin at authoring is `876ed03c`, before engine #606
(`366c7a357e997233ef7dbe464addd9022b23267e`, final negative landing move
included in ordinary completed fall distance). Do not run this as a normal
discovered client scenario against that old pin or substitute an old draft
preview. It is explicitly outside `tests/client` until a matching forward
engine/app composition is qualified.

Before a separately authorized Windows graphical run, verify the actual app
engine gitlink equals the checked-out engine and is a descendant of the #606
merge (for example, `git -C engine/pumpkin merge-base --is-ancestor
366c7a357e997233ef7dbe464addd9022b23267e HEAD`, with success required;
missing history or a non-descendant is BLOCKED). Verify the same app revision
includes the merged #5050 testkit (`303dedbbbd6df90381e93dbedb028733768751f6`).
Record the exact full app/engine SHAs and independently verified SHA-256 receipts
for the matching host, bot, harness, standard Farmer's Delight .mmc, Companion
and testkit artifacts. For a prebuilt client bundle use the existing independently
pinned bundle/Companion/testkit inputs. No external addon, original-media
retrieval, private mod overlay or engine pin change is required by this fixture.

Use a fresh isolated repository/run/game profile under the authorized
`X:\Dots Work` only, the existing graphical harness's machine-wide client
slot, independently free game/pack ports, and normal verified packaged
resource delivery. Keep the retained report and raw client/server logs for
the exact run. Do not touch a personal profile or start a public server.
Once that exact build is actually available and authorized, the existing
ordinary harness invocation is:

```text
moddedmc-harness client tests/fixtures/farmersdelight-safety-net-landing/scenario.txt --subject <matching-pack-dev> --bot <matching-bot> --subject-mods <isolated-exact-pack-dir> --client-launcher <matching-isolated-launcher> --run-root <new-owned-run-root> --port <unused-game-port>
python scripts/check_fd_safety_net_landing.py <actual-run>/report.json
```

Both the harness and the independent receipt checker must pass, after the
above artifact/source verification. A bare PASS from the fixture without the
raw report, or an incomplete trajectory/setup, is not enough.

## Actual acceptance, not inferred physics

The same full-health Survival client uses a bottom stone slab (surface
151.5), a dry standing Safety Net (151.5625), and a separate dry Safety Net
while holding Sneak (151.5625). Actual server position and Survival witnesses
require exactly six blocks above **each** surface before stepping; independent
server Health queries surround all three drops, with ordinary and crouched
damage required to agree and be nonlethal. Standing net must preserve 20 HP.
Normal damage is the measured same-height ordinary control, not a fixed value
assumed from arm motion or a local input packet. The engine's current execute
command does not provide the older draft's score-store subcommand; the receipt
checker therefore compares the actual unscaled raw Health values exactly,
rather than potentially uninitialized scoreboard scores.

Each #5050 observer starts on a distinct grounded preceding pad. The frozen
scenario advances the server through an explicit 72-tick window while the
real client waits 70 actual client ticks. It retains `landing_trace` before
consuming it via `assert_landing`. Both raw terminal reports must be identical.
The independent bounded checker requires actual consecutive finite client
samples (beginning of the existing tick hook), actual start height within
0.12 blocks of the server's exact six-block release and all three observed
start heights within that tolerance, a descent and near-floor contact,
28 observed post-contact ticks, and a held Sneak/actual sneaking status match
through the fall. Actual crouch pose must be observed on the grounded
preceding pad and at the contact sample in the Sneak-held trial. The raw
grounded flag is retained, never inferred from a near-floor position. The
ordinary and crouched landings must settle with a real grounded sample,
rise no more than 0.04 blocks and have no measured upward velocity above
0.04 blocks/tick. Standing net requires measured rise 0.4–6 blocks and
positive actual vertical velocity; its contact need not be flagged grounded
on the bounce tick. Separate raw server health replies must yield full 20
before each fall, the same lower nonzero health after slab and crouched net,
and exactly 20 after standing.

The report checker binds every source step/line and PASS status, independently
reads the actual fenced server numeric command outputs, and recomputes the
raw trace's peak/contact summary rather than trusting the summary alone.
Test-only synthetic negatives intentionally corrupt status/order/position,
health, raw tick continuity, actual held key/pose, grounded witness, or
velocity. The ordinary Rust harness parser unit also parses this exact
opt-in source. These are not an actual graphical run, native collision
internal trace, proof of all movement parity, or a trusted binary provenance
receipt. #4503 and its parent port acceptance remain open pending real
matching GUI evidence.
