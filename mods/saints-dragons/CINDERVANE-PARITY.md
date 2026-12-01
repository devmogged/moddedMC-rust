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
