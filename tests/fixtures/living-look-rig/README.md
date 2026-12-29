# Living look and hand anchors — opt-in #2489 acceptance scene

This is a **new independent, authored synthetic fixture**, not a released
mob model, a real-client result, or a replacement for the held named
Interaction actor scene. It has never been run with a client or native
server. It requires the exact #5202 [26.4.1 living look transform source](https://github.com/devmogged/moddedMC-rust/commit/7d77f4a5a2352c4f68307897b6e2873c33edc6de) (or its
subsequently accepted descendant) in the matched Companion build. Do not
use the earlier Companion preview or claim graphical acceptance from the
static tests.

The two passive pig carriers have fixed different logical IDs/UUIDs, vanilla
goals replaced for stationary testing, and the same geometric rig, two
authored 64×32 PNG tiles generated from Python standard library, loop/finite
keyframes and accent material. The opt-in rig declares the two physical
hand anchors and a bounded look joint. The plain model differs only by
omitting those two declarations, not by different baked geometry or stock
equipment. No original mod assets, external image, audio, released
rattlesnake package, other named actor, or nonliving renderer is involved.

## Independently observed inputs and pose receipts

A future matched normal 26.4.1 run uses the existing stock console item
replace and testkit only. The synthetic module registers only the passive
named carriers and operator-level literal test commands. Look commands
request a fixed point relative to the actor's feet through native
`mob_ai::look_at`; they never directly write a client Frame, animation
angles, body yaw, head yaw or equipment, and have no other gameplay logic.
The current pinned engine's LookControl has a two-tick timer, and the
stationary BodyRotationControl can follow a stable head direction while
the normal carrier stays put. Existing `tick N` in the client harness
advances the owned frozen server by the verified count.

Each marked witness brackets one completed actual prepared custom model
frame with the current `entity_bounds` probe for the same real UUID,
runtime ID, physical carrier, stationary XYZ, and actual raw client
`body_yaw`/`head_yaw`. A native console `data get ... Rotation[1]` records
the actual server pitch, not a synthetic value reported by the fixture.
The independently sampled stable client head/body basis is **not a direct
same-frame extraction trace**. The test uses sufficiently separated angles
and a conservative two-degree pose tolerance to discriminate the bounded
source contract without claiming exact sub-tick interpolation.

- Baseline: ordinary stationary body/head and pitch near zero.
- Positive glance: two actual ticks of the native look request, then
  frozen observations of positive body-relative yaw and positive pitch.
- Steady direction: repeat the same neutral look for 30 verified native
  ticks, then require actual **nonzero positive body and head yaw with near
  zero relative yaw**. A model driven by absolute world head yaw instead
  of body-relative yaw would still turn here and must fail.
- Opposite glance: two further actual native ticks toward the other side,
  then require actual raw head yaw still positive but relative yaw negative,
  and actual negative pitch. This discriminates relative sign from an
  absolute head rotation, not only motion/nonzero geometry.
- The existing completed normal `entity_presentation` result reports
  `part_pose.look_joint` (local baked ModelPart XYZ, XYZ rotation radians,
  XYZ scale) from the prepared base model. The opt-in prepared X/Y must
  follow the measured signed input with symmetric ±12 degree limit; the
  plain prepared control must remain zero. Base parts and the actual named
  emissive accent render type are checked. The material probe reports parts
  in each pass, not its independent exact world-space corner positions.
- Observe prepared idle and authored walk-clip loop samples past declared
  duration, and a finished ordinary finite clip. The visual walk command
  selects a synthetic keyframe name, **not** an assertion that the actor
  physically walked. Real gait equivalence remains separate.

The checker refuses missing or reordered exact report steps, wrong
identity, stale/different input basis, untranslated local pose or wrong
sign, a failed native command, absent prepared geometry, non-increasing
client observation ticks across all look/clip witnesses, repeated/flat loop samples, uncompleted finite clip, and invalid evidence. If the
target carrier's real native/client interpolation cannot produce the
required independent orientation phases on the matched build, mark the
qualification BLOCKED with the exact observations; do not replace the
source angles, weaken the phase thresholds, or synthesize a PASS. It is
a trusted owned-run receipt checker, not authentication of arbitrary
third-party JSON.

## Physical hand and overlay visual acceptance remains manual

The normal native console equips a stock apple and blue orchid into the
two actual living slots on each identified carrier. Exact server NBT
checks establish those physical slots, then main-only, off-only and
empty cases, restore both and reload resources. The expected screenshots
are the rigged same-camera positive/negative look scenes and
`hands_both_mark_off`, `hands_both_mark_on`, `hands_main_only`,
`hands_off_only`, `hands_empty`, `hands_both_reload` and
`hands_plain_control`. Review the actual rendered pixels against the
declared marker bones and background. Require both distinguishable
physical items on their authored separate bones, inherited look/pose,
no duplicate carrier-layer item, correct single-item absence/empty
controls, no leaked prior slot on resource reload or plain same-geometry
control, and the separately visible checker overlay. Document each
actual screenshot and concrete PASS/FAIL/BLOCKED observation. Retain the
actual full report, pixels and client log.

Current testkit `attachment_models` reports only authored static overlay
attachment declarations; it does **not** observe the resolved living
ItemStackRenderState or submitted item geometry, nor the overlay pixel
contribution. No fake item-render count, slot context, pixel, tint,
direct world-space item pose, left-handed, all-posture or GUI assertion
is used here. The prepared model and physical server NBT receipts do not
by themselves establish those visual facts. Even a passing numerical
checker explicitly reports item submission and pixels **unobserved**.
The independent current #5202 JUnit checks both dominant-arm contexts,
old frame defaults, and the inherited local matrix.

## Future authorized run only

Use an independently qualified current source-matched project-owned
host, bot, harness, Minecraft Java 26.4.1 Companion and testkit. The manifest and lock
use the ordinary checked-in local SDK dependency. Build only this source
in a fresh owned target directory from the available offline pinned
toolchain/cache, then pack the resulting regular library to a new absent
mods directory:

```text
cargo build --offline --locked --release --manifest-path tests/fixtures/living-look-rig/Cargo.toml --target-dir <fresh-owned-target>
python tests/fixtures/living-look-rig/pack.py <matching-library> <new-owned-mods-directory>
```

The packer emits exactly one MMC, manifest/native library, two authored
PNG bytes and two model descriptors. No game asset is looked up. Before
any future launch verify exact hashes of the fixture library/MMC, source
commit and engine gitlink, native host/bot/harness and actual
Companion/testkit artifact inputs. Require the actual isolated
`MODDEDMC_PACKAGED_ASSETS_ONLY=1` host setting, one staged archive and
no JAR fallback, no outbound updater/telemetry/proxy/auth or unrelated
asset retrieval. Use only an already prepared authorized offline
graphical client/bundle and loopback. If any exact prerequisite is absent,
do not build/download or launch as a substitute. Never use a personal
client/launcher/world directory or an earlier held scene's report.
The host on its own does not guarantee packaged-only or updater-off
configuration; check the actual process/environment before launch.

The **future authorized** normal harness command shape is:

```text
moddedmc-harness client tests/fixtures/living-look-rig/client-scene.txt --subject <matched-pack-exe> --subject-mods <one-new-owned-mods-directory> --bot <matched-bot> --client-launcher scripts/client.ps1 --run-root <fresh-short-owned-run-root> --port <free-loopback-port> --json
python tests/fixtures/living-look-rig/verify_report.py <actual-report.json>
```

Retain the exact source-owned scenario, complete report and screenshot/
logs and inspect the actual staged package/served asset identity. No
test runner, required workflow, product code, previous fixture, engine
pin or performance gate changes. The only automated tests for this
fixture are inert synthetic report/parser and packaging controls in
`scripts/test_port_living_look_rig.py`. They do not compile the native
fixture or execute the graphical scenario. #2489 and #5202 remain open
until actual matched client acceptance resolves the outstanding gates.
