# Cindervane combat and flight acceptance (0.9.88)

Reference: pinned `cache/saintsdragons-0.9.88+fabric-1.20.1.jar` and
`cache/saints-dragons-src/common/src/main/java/com/leon/saintsdragons/`.
The following are source and fixture evidence; runtime acceptance is pending
on the integrated build.

## Fire Body

- [x] AI and rider activation share the released aura and ally protection.
- [x] Start cue (1.2 volume, 45 ticks) and one entity-bound looping sound per
  activation. End the loop on ability expiry, water, suppression, dismount
  or other stance cancellation. The host handles emitter removal.
- [ ] Compare AI and rider activation, overlap with attacks, water entry,
  suppression, expiry and release with the reference. Observe and listen
  from two clients including one that joins during activation. No duplicate
  loops or sound left after cancellation or death.
- [ ] Exact smooth gain ramp (4 ticks up, 10 ticks down), dynamic silence and
  original activation renderer: the current entity-audio interface supports
  start/stop, not per-tick gain or the release's bespoke renderer.

Source: `Cindervane.java:1464-1469`,
`CindervaneFireBodyLoopSound.java:12-59`,
`CindervaneFireBodySoundController.java:17-43`.
Regression: `audio::tests::fire_body_loop_starts_and_stops_once_per_activation`,
`abilities::tests::ai_fire_respects_medium_duration_and_committed_attack`.

## Combat flight transitions

- [x] Takeoff phase lasts 23 ticks with a 0.12 upward motion floor and
  headroom check. It blocks attack selection during launch.
- [x] Dive selection requires an airborne movement anchor and the released
  height/range bounds; dive uses the glide clip.
- [x] Accepted landing owns movement and blocks new abilities; invalidated
  landing returns to pursuit. Existing dry touchdown recovery lasts 34 ticks
  and is registered once for Cindervane.
- [x] Committed ability exit resumes pursuit with the 8-tick chase delay.
  Loss of the flight medium cancels the airborne ability and clears the route.
- [x] Launch cue fires at the start of combat takeoff, not again on liftoff;
  dry touchdown cue fires once. Explicit flight clips replace motion-only
  inference for these combat phases.
- [ ] Live: raise an airborne target over a dry dragon, check launch and
  overhead obstruction, dive toward a lower airborne target, then let that
  target land. Confirm approach, touchdown, 34-tick recovery and resumption.
  Repeat with target loss, water entry, a blocked landing, and a target taking
  off again during descent. Check sound and clips from two clients.

Source: `DragonTakeoff.java`, `DragonAirCombatHelper.java:234-252`,
`CindervaneAirCombatMovementBehaviour.java:84-109,154-167`,
`AirCombatMovementBehaviour.java:71-83,117-143`,
`CindervaneAnimationHandler.java:194-209`.
Regression: `combat::cinder_air::tests::dive_requires_airborne_target_and_center_height_advantage`,
`launch_expiry_and_post_attack_chase_are_tick_exact`,
`visuals::tests::combat_launch_dive_landing_and_recovery_use_release_clips`,
`audio::tests::cindervane_cues_launch_once_and_only_dry_touchdown`.
Native flight integration and collision parity remain pending runtime validation.
