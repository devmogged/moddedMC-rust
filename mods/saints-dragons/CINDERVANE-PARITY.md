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
- [x] An accepted landing keeps its original search anchor across target
  changes. Losing an invalid or out-of-range target ends air combat, clears
  the target and hands dry airborne movement to the existing released-flight
  landing goal, subject to higher-priority movement goals.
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

Source: `DragonTakeoff.java`, `DragonAirCombatHelper.java:151-204,234-252`,
`CindervaneAirCombatMovementBehaviour.java:84-109,154-167`,
`AirCombatMovementBehaviour.java:71-83,117-143`,
`CindervaneAnimationHandler.java:194-209`.
Regression: `combat::cinder_air::tests::dive_requires_airborne_target_and_center_height_advantage`,
`launch_expiry_and_post_attack_chase_are_tick_exact`,
`visuals::tests::combat_launch_dive_landing_and_recovery_use_release_clips`,
`audio::tests::cindervane_cues_launch_once_and_only_dry_touchdown`.
Native flight integration and collision parity remain pending runtime validation.

- [x] Air melee uses the movement anchor's center, a 3.5-block 3D
  stand-off and 1.2/0.7 far/near speed multipliers. Chase uses the
  anchor's top, horizontal prediction and age-based vertical bob even
  when sight is obstructed. Dive also predicts vertical motion, clamps
  to a known collision floor plus six blocks and requests a dive only
  when the final destination is more than two blocks below the dragon.
- [ ] Live: verify vertical melee positioning and moving/mounted targets,
  obstructed pursuit, fractional floor clearance and the dive-to-chase
  transition. The local floor probe is bounded to 32 blocks and uses
  the host's collision shapes under the shifted body; the shared route
  executor still owns collision handling. Java caches its flight-space
  observations, whereas this probe is uncached.

Source: `AirCombatMovementBehaviour.java:192-268`,
`CindervaneAirCombatMovementBehaviour.java:126-150`,
`DragonFlightSpace.java:39-72`, `FlightClearance.java:7-31`.
Regression: `melee_approach_is_three_dimensional_and_slows_inside_standoff`,
`chase_predicts_anchor_top_and_dive_clamps_floor_before_selecting_mode`.

Cooldown persistence audit: Cindervane and its base DragonEntity do not call
the combat cooldown NBT serializer in the pinned release. Only Ignivorus
and Raevyx call it; AI pacing is also transient. Cindervane's combat state
therefore stays off disk. Feeding cooldown persistence is a separate mechanic.
See `Cindervane.java:1786-1837`, `DragonEntity.java:2557-2652`,
`DragonCombatHandler.java:31-58` and
`DragonAiCombatPacingComponent.java:19-39`.

## Magma Volley and AI pacing

- [x] Shared major ability lock (Fire Body 100 ticks, Slash Grab 90,
  Magma Volley 140); ordinary bites can still follow Fire Body after the
  cadence expires. The released repeat locks are covered by longer
  per-ability cooldowns. Volley observes the 400-tick AI cooldown minimum
  and configured cooldown from ability end.
- [x] Three bursts at ages 3, 13 and 23, three projectiles each with
  released mouth offsets and velocity. One start sound for original
  assets, with a stock flame/smoke burst per volley as a mouth-cue fallback.
- [ ] Exact attached smoke/circle flipbook and directional custom ember
  particles need client-renderer/animated-locator support; the stock
  burst does not reproduce them.
- [ ] Run `tests/scenarios/p2a-cindervane-attacks.txt`,
  `p2a-cindervane-flight.txt` and `p2a-cindervane-riding.txt` on the
  integrated build; check three bursts (nine shots), startup cue, ally
  protection, surface targeting, and Fire Body/volley major lock overlap.

Source: `DragonAiCombatPacingComponent.java:41-103`,
`CindervaneGroundCombatBehaviour.java:339-369`,
`CindervaneAirCombatMovementBehaviour.java:172-186,244-266`,
`CindervaneFireballVolleyAbility.java:22-35,52-115`,
`CindervaneFireballMouthRenderer.java:28-80`.
Regression: `abilities::tests::volley_bursts_and_shared_major_lock_have_release_boundaries`,
`magma_volley_uses_release_mouth_offsets_and_downward_velocity`.

## Bite and Slash Grab output

- [x] Bite emits once in its two-tick active section; Double Bite emits at
  ages 4 and 11 during startup and retains all four recovery ticks in AI and
  rider modes. A repeated callback cannot emit another hit.
- [x] AI bites resolve the current hostile target at each output without
  an extra range veto. Only a target successfully damaged by the first
  bite has its hurt cooldown reset on the second. Both modes apply the
  released look-directed push even if damage is rejected.
- [x] Rider sweep uses actual body dimensions; Slash Grab strike search,
  grab search and fallback hold use the pitched look direction. Melee
  damage and grabs exclude village defenders.
- [ ] Live: check both bite outputs and recovery, a target retreating or
  changing during Double Bite, first-hit immunity, and pitched rider
  sweeps/grabs with a protected village defender nearby. Verify that the
  native attack result and motion match the release. Ground contact is
  still used as the available proxy for the flight-dependent bite variant.

Source: `CindervaneBiteAbility.java:33-43,63-131`,
`CindervaneDoubleBiteAbility.java:23-39,64-98`,
`DragonMeleeGeometry.java:34-55,91-118`,
`CindervaneSlashGrabAbility.java:164-221,287-307`,
`DragonEntity.java:2425-2448`.
Regression: `abilities::tests::bite_outputs_are_once_only_and_double_bite_has_recovery`,
`abilities::tests::slash_search_and_fallback_follow_pitch`.

## AI decision timing and prey

- [x] Ground decisions wait for the six-tick deadline and shared cadence;
  a blocked cadence does not consume another decision interval. Air
  decisions also wait for cadence. A committed attack cannot be replaced.
- [x] Ground turns only within 6.25 blocks with line of sight, then uses
  the updated yaw for selection. An unsuccessful distant decision commits
  to chase for six ticks.
- [x] Ground hunting selects only Bite within 4.5 blocks; air hunting
  selects Bite too. The combat handler rejects new non-bite abilities
  against prey, including Fire Body and Volley. Retaliation overrides hunting.
  The current hunt-active flag plus prey type approximates the source's
  per-target passive hunt marker without modifying shared hunt state.
- [x] Intrinsic cooldown starts on actual ability completion or interruption,
  independently of AI pacing. Primary attacks impose ten ticks of global
  recovery before AI or rider ability starts; Fire Body ends with its
  forty-tick intrinsic cooldown and no global recovery. A forced early end
  no longer waits for the unused portion of the original attack duration.
- [x] Switching to a bite-only target interrupts active Slash Grab or Volley
  but preserves committed Bite/Double Bite and the existing Fire Body overlay.
  Fire Body still ends on ordinary unsafe/disengagement/goal-stop rules.
  The target classification remains the hunt proxy described above.
- [x] Ground and air choice history resets at behavior entry and on leaving
  the shared surface route, independently of cooldowns and last-attack
  telemetry. Valid retargeting preserves the active air behavior. Rider
  attacks and opportunistic surface volleys do not affect choice history.
  Returning from a surface pass also resets the stance age without renewing
  its intrinsic duration or cooldown.
- [x] Ground stance activation precedes chase commitment. Loss of sight
  refreshes the 18-tick commitment without spending a tick; only visible
  distant pursuit consumes it. Ground target motion history is sampled
  during committed attacks as well.
- [x] Ground goal shutdown ends Fire Body but leaves the primary ability
  to finish through the entity's ambient callback; air shutdown ends both.
  Primary outputs are guarded against a duplicate callback in the same tick.
  Fire Body counts behavior updates, including committed attacks and takeoff,
  but not accepted landing or surface pass phases without a ranged callback.
  The intrinsic expiry remains independent of the behavior counter.
- [x] Targeting excludes village defenders; surface bombardment measures
  the actual target position rather than the adjusted water surface.
- [ ] Exact passive hunt target identity requires shared hunt/target-source
  ownership: `hunt::active` includes drop-site activity, and the shared
  hunt tick adopts existing prey-type targets regardless of source. Runtime
  checks must confirm decision timing, early dismount, flight loss, prey
  transitions, overlay-only cancellation and interruption recovery.

Source: `CindervaneGroundCombatBehaviour.java:75-216,264-279,322-420,424-435,487-496`,
`CindervaneAirCombatMovementBehaviour.java:56-167,172-196,227-267,343-346`,
`AirCombatMovementBehaviour.java:105-113`,
`DragonTargetingHelper.java:71-95`, `DragonEntity.java:755-768`,
`DragonAbility.java:54-92,144-150`,
`DragonCombatHandler.java:83-115,289-303,314-341,369-431`,
`CindervaneFireBodyAbility.java:46-54`.
Regression: `abilities::tests::prey_bite_observes_intrinsic_cooldown_and_committed_attack`,
`interrupted_attacks_start_intrinsic_cooldown_and_global_recovery_at_end`,
`prey_transition_preserves_double_bite_and_overlay_but_interrupts_non_bites`,
`decision_history_resets_without_erasing_attack_telemetry_or_cooldowns`,
`ground_goal_stop_preserves_primary_but_air_stop_ends_it`,
`ai_fire_respects_medium_duration_and_committed_attack`,
`combat::tests::ground_chase_only_counts_down_on_visible_distant_chase`,
`combat::cinder_air::tests::air_decisions_restart_on_entry_and_surface_exit_but_not_retarget`.

## Water surface combat

- [x] Keep reposition, approach, strike and egress state across ticks. Use
  the released 12-block pass length, 6-block approach height and 0.75-block
  surface clearance. Plan a bite after 20 ticks, then retry after 80 ticks.
- [x] Abort passes on a 120-tick phase timeout, target drift over eight
  blocks, deep submersion, failed movement route or blocked corridor checked
  every ten ticks. Unknown surface permits only safe repositioning.
- [x] A pass commits to one successful Bite within three blocks and keeps
  moving during ability playback. Reposition permits the opportunistic
  downward volley, with a 160-tick initial wait and 100-tick retry.
  Pass-through steering uses the explicit 1.5-block arrival tolerance.
- [x] A new target UUID (entity ID fallback when unavailable) discards the
  surface phase, destination, pass, bite flag and validation deadlines even
  before visibility returns. Its first bite is due after 20 ticks; outer
  attack pacing stays intact. Entering or exiting surface combat during a
  committed ability is dispatched through the air course.
- [ ] Live: observe approach, strike and pull-away against a visible swimmer,
  then obstruct the path, submerge the target and move it out of the planned
  corridor. Retarget during approach, strike and egress (including an unseen
  replacement), and switch between dry and wet targets during a primary
  attack. Verify the bite, ranged opportunity and continued movement
  against the reference. Native collision checks, eye-height fallback, and
  route arrival remain unverified on the integrated host.

Source: `DragonSurfaceAttackFlight.java:45-169`,
`CindervaneStatProfile.java:78-87`,
`AirCombatMovementBehaviour.java:105-113`,
`CindervaneAirCombatMovementBehaviour.java:172-196`.
Regression: `combat::cinder_air::tests::surface_pass_keeps_entry_strike_and_exit_with_one_bite`,
`surface_pass_expires_on_phase_timeout_or_target_movement`,
`surface_retarget_discards_pass_before_visibility_without_resetting_air_pacing`,
`busy_flight_runs_surface_entry_exit_and_accepted_landing`.
