# Neutral rig scene — opt-in graphical readiness

Refs #2709 and #2587, for the merged #5081 (baby bone scales), #5083 (local
idle/stride cycles), and #5041 (named nonliving actor visual style).
This is a synthetic test fixture, not a shipped mod or a port of any original
model, renderer, art, or animation. It has **not been launched or graphically
qualified**. Do not close either issue from its creation or a source test.

## Future matched run

Build the fixture from the same checkout as the selected native server and
Companion/testkit (all three merged changes must be present). Use an authorized
isolated 26.3 client and the normal existing harness; no owner game directory,
original asset pack, or other mods. Example using an independently chosen
scratch build and fresh mods directory:

```sh
cargo build --locked --release --manifest-path tests/fixtures/neutral-rig-scene/Cargo.toml --target-dir <scratch-target>
python tests/fixtures/neutral-rig-scene/pack.py <fresh-fixture-library> <fresh-mods-directory>
moddedmc-harness client tests/fixtures/neutral-rig-scene/client-scene.txt --subject <matched-server> --subject-mods <fresh-mods-directory> --bot <matched-bot> --client-launcher scripts/client.ps1 --run-root <fresh-owned-run-root> --port <free-loopback-port> --json
```

Use the host-native library name from that build (e.g. Windows
`neutral_rig_scene.dll` or Linux `libneutral_rig_scene.so`).
Choose a separate unused loopback port and a fresh owned run root; do not reuse a prior run report as a new observation. Record the exact checkout/engine pin, fixture-library and MMC hashes, server,
Companion/testkit artifacts, run report and screenshots; no unrelated mod
package is needed. The packer copies only this native fixture library and
authored JSON descriptors into one MMC. Its sole texture is the existing stock
`minecraft:textures/entity/pig/pig_temperate.png` reference already used by the
repository's vanilla entity-presentation scenario. No image or audio bytes
are fetched, staged or packaged; a missing stock texture blocks visual
acceptance, rather than substituting another asset. The scene is deliberately
outside the normal client scenario suite.

## Scripted observations and what they mean

- Three actual logical pig-carried mobs, identified by fixed UUIDs: profiled
  adult, profiled baby, and an otherwise identical unprofiled baby. First
  observe the carrier/logical identity, actual client baby flag and stationary
  positions; a vanilla lookalike or adult is not a valid baby witness.
- Existing `entity_presentation` observes a **completed normal living frame**.
  Exact base `part_pose.scale_bone` samples are local ModelPart XYZ, XYZ rotation
  and XYZ scale, after preparation: baked Y scale 1, held keyframe 1.5,
  existing network multiplier 0.5, and optional baby factor 2. Adult and
  plain baby therefore have local Y scale 0.75; profiled baby has 1.5.
  Exact `part_pose.idle_constant` Y rotation is 0.25 without cycles (held
  0.125 plus submitted 0.125), 0.75 with the optional constant entity-clock
  cycle (+0.5). This isolates cycle admission/clock availability without
  guessing the asynchronously sampled dynamic phase. A stationary
  `stride_indicator` has zero local roll; the no-cycle control's
  `idle_swing` has zero local pitch.
- The actual base parts and named accent material part, mode and matching
  submitted render type are required; the held keyframe's observed progress
  must be complete. Repeated base samples, resource reload and a cold server
  rejoin retain the expected local values. The living visual state is
  transient, so the fixture command explicitly reapplies the same authored
  pose and network inputs after server restart; no living-pose persistence
  claim is made. No ordinary pig movement or hitbox change is asserted by
  these model-local scales.
- Two harmless logical named Interaction markers have identical asymmetric
  cube rigs, fixed identities and a deliberately nonzero saved rotation.
  The client observes the tracked physical carrier/logical identity and exact
  pick for each real use of the selected marker. The server checks the saved
  phase, including after restart. These are identity/use/phase observations,
  **not** nonliving render-pass, tint, pose or orientation assertions.

## Required additional visual/dynamic review

A scripted report PASS alone does **not** prove these items. Retain the
artifact/report and independently mark each item PASS, FAIL or BLOCKED, with
the actual samples or screenshot names and a concrete observation.

1. **Dynamic idle and stride:** Compare the two profiled baby
   `entity_presentation` results surrounding `neutral_baby` and
   `neutral_baby_idle_later`. Require the same actual UUID/renderer, held
   keyframe, stationary client position and different client ticks. Compare
   finite `part_pose.idle_swing[3]` values (local pitch); a difference greater
   than 0.05 radians across ordinary observed frames discriminates actual
   changing local pose, while the plain control stays zero. The probe does
   not expose entity-age/stride inputs or array-component numeric ranges.
   If two samples coincide, record additional actual separated frames, not
   an assumed phase or a weakened scripted assertion. To witness stride
   separately in the same isolated pen, clear NoAI on the identified adult
   and let the stock carrier follow a normally held carrot if supported;
   record actual client displacement and prepared
   `part_pose.stride_indicator[5]` roll across moving and stationary frames,
   then restore NoAI. Do not use an authored/teleported position or the
   held keyframe's animation progress as proof of walking. If no native
   walking/nonzero prepared stride sample is available, mark that part
   BLOCKED. The scripted stationary control is not a moving-stride proof.
2. **World-space baby geometry and secondary material:** Inspect
   `neutral_adult`, `neutral_baby`, `neutral_plain`,
   `neutral_baby_reload` and `neutral_baby_cold`. Compare the vertical
   scale marker relative to the same rig's body, not absolute framebuffer
   size across different carrier ages/cameras. Its accent child should
   visibly stay attached and not double-grow between base/material draws or
   reloads. The probe's exact part_pose is the prepared **base local**
   transform, not the secondary layer's local scales or world/pixel extents;
   `entity_bounds.scale` is the physical carrier scale, not model geometry.
3. **Nonliving visual style (same fixed camera, stock texture and checker
   wall):** Inspect the actual marker and identical legacy-control geometry
   in `neutral_actor_0_motion_opaque_tinted`. The motion/cutout opaque
   marker has authored tint while the legacy marker has the prior white
   default. Compare stage 0 to `neutral_actor_1_upright_opaque` for orientation
   only (same pose/material/tint; saved rotation deliberately nonzero), then
   stage 1 to `neutral_actor_2_turned_opaque` for the authored held flag
   rotation only. Compare stage 2 to `neutral_actor_3_turned_half_alpha`
   (same pose/orientation/RGB, translucent with lower alpha), then stage 3
   to `neutral_actor_4_turned_low_alpha` and `neutral_actor_4_cold` for
   lower opacity and the retained visual stage. Observe the contrasting
   wall through the still-visible geometry and identify the actual side
   flag/orientation; if the client rotation fallback, texture, or marker
   appearance cannot be distinguished, mark the relevant portion
   FAIL/BLOCKED. Exact material render type, ARGB or nonliving pose are not
   exposed by current testkit: the living-only EntityPresentationProbe
   rejects Interaction, and assert_renderer uses the living Holder. No
   fabricated living-probe or carrier-only assertion is used for these
   visual properties.

Do not infer original animal model, whole-calf proportions, authored pose
parity, special item renderer, arbitrary stride phase, or a full actor
render-pipeline pass. Those remain separate real-client/original-release
acceptance. No graphical or native fixture build was performed for the
readiness spec itself.
