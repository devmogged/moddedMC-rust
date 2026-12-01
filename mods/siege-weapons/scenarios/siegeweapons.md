# Siege Weapons gameplay scenarios

These scenarios are the dedicated acceptance set for the native port. Run them on a disposable multiplayer world after the shared build/runtime gate is released.

## Placement and progression

1. In survival, craft a siege table and a catapult. Place the catapult on the top face of a solid block. Verify the kit is consumed exactly once, the actor appears at the clicked block, and the weapon survives a chunk unload/reload.
2. Place a ballista beside the catapult. Verify both actors keep distinct UUIDs and owners, and that a second player can see and mount each weapon.
3. Have two players right-click the same weapon simultaneously. Verify only one becomes its rider; both players can mount separate weapons.
4. Mount a newly placed catapult. Verify it is already drawn, accepts one compatible ammunition item, rejects ballista bolts, and consumes ammunition only after a successful load.
5. Hold jump. Verify the arm returns through its shooting phase, fires once, enters the post-shot state and applies the cooldown before another shot can occur.
6. After the cooldown, release jump while the catapult is drawing again. Verify the arm pauses at its current angle; hold jump again to resume drawing until the loaded transition.
7. Use W/S while mounted. Verify the weapon moves along its facing direction and collides with solid blocks. Use A/D and verify catapult range changes by 0.5 per tick and stays between 0 and 100 without dismounting.
8. Mount a newly placed ballista, load one bolt immediately and fire. Verify one straight bolt is emitted and the machine returns to its unloaded state. After the firing cooldown, hold jump through 99 redraw ticks and verify ammunition is rejected. On redraw tick 100 it becomes loaded; load and fire a second bolt.

## Projectile collision and damage

9. Fire a cobble shot into a solid wall. Verify the projectile stops at the first collision shape, impacts once, applies the 2.5 blast profile and is removed.
10. Fire a cobble shot through two living targets aligned in the same lane. Verify the operator is ignored, the first target receives 65 damage, and a later pierced target receives the halved damage.
11. Fire a cobble cluster at a group of targets. Verify twelve independently moving pellets are emitted with 7.0 accuracy spread, each uses the 25-damage profile, and no pellet is emitted twice.
12. Impact a fire pot beside flammable ground and living targets. Verify its 1.5 explosion profile, radius-two ignition pattern and one projectile removal.
13. Impact an explosive pot in a stone test structure. Verify the 3.5 blast profile damages eligible nearby blocks and entities, while unbreakable blocks remain intact.
14. Fire a ballista bolt through two living targets. Verify damage scales with the impact speed using base damage 20 plus the vanilla critical bonus, no repeat hit against the same UUID and removal after its one permitted pierce.

## Durability, persistence and multiplayer

15. Damage a catapult and ballista with a blast. Verify health decreases by distance-scaled damage and never underflows zero. Use repair kits and verify restoration is 5% of maximum health plus a 0–4 random bonus, capped at maximum health.
16. Destroy a machine with repeated blast impacts. Verify it cannot be repaired after reaching zero health and its saved index entry is retired when its actor is removed.
17. Have two players load and operate separate weapons concurrently. Verify ammunition is charged to the nearest eligible machine only, a machine has one rider, and one player's projectile owner UUID never resolves to the other player's UUID.
18. Save and restart while a weapon is loaded and a projectile is in flight. Verify weapon phase, ammunition, health, aim, projectile position/velocity, age and hit history recover without duplicating a shot or refunding ammunition.
19. Try malformed, oversized, wrong-version and non-finite actor state payloads. Verify invalid actors are discarded and no invalid state is written back to the world index.
20. Fire catapult ammunition into water. Verify catapult projectiles receive water buoyancy, expire after 400 wet ticks and do not explode or ignite on impact. Fire a ballista bolt into water and verify arrow drag and gravity continue independently.
21. Fire a projectile directly into another siege weapon. Verify direct durability damage is applied along the swept projectile path and the weapon is removed when health reaches zero.
22. Unload and reload a chunk containing a catapult, ballista and several projectiles. Verify their block-display assemblies are removed on unload and recreated once on load without duplicate displays.
23. Craft and place a transport cart. Verify one player can ride it, W/S accelerates and brakes, A/D steers by 0.25 degrees per tick, maximum speed is 15 km/h, and the cart coasts to rest with 0.005 roll resistance after dismount.
24. Craft and place a small horse cart. Verify a nearby unmounted horse attaches on first interaction, a second interaction mounts one player, and sneak interaction detaches the horse. Without a horse, player input must not propel the cart. With a horse, verify 0.008 forward acceleration, 0.006 braking, 22 km/h cap, 4-degree steering input capped at ±30 degrees and 3-degree return-to-center.
25. Hold the catapult or ballista trigger, dismount, and wait 19 ticks. Verify the trigger remains latched and loading continues. On tick 20 it clears; remount and verify the next shot is attributed to the last operator.
26. Fire a projectile at the weapon owner and at the firing operator. Verify both are protected from direct and blast damage. Fire at an unrelated player and verify normal damage. Team-based protection still requires the scoreboard friendly-fire setting to be exposed.
27. Place a target in front of a wall and a second behind it within a single bolt's travel distance. Verify the front target is hit, the rear target is untouched, and the bolt embeds in the wall. Restart and verify the embedded bolt remains. Walk into it with an empty inventory slot and verify exactly one ballista bolt is recovered. Repeat with a full inventory and verify the bolt remains until a slot becomes available.
28. Break the block supporting an embedded bolt and verify the bolt resumes movement. Leave another embedded for 1,200 ticks and verify it expires without dropping or duplicating ammunition.
29. Place a damage-immune living target in front of a vulnerable target and a wall. Fire a bolt at the immune target; verify rejected damage reverses its velocity at one tenth speed, neither the rear target nor wall receives the original forward sweep, and the pierce budget is unchanged. Restart immediately after rejection and check the reversed trajectory. At squared speed below 1e-7 after reversal, verify a single bolt item drops and the actor disappears.
30. Aim a ballista at a nonzero pitch/yaw, fire, and save during cooldown and again at the 99th draw tick. Restart each time and check the saved machine and carrier revisions, aim, remaining cooldown/draw count and last operator. Loading before completion must fail; completing the final draw tick must permit one bolt. Repeat for a catapult mid-swing and verify no duplicated shot.
31. On level ground, hold forward on each emplacement until its speed caps at 10 km/h (catapult) or 7 km/h (ballista). Release input and verify 0.005 blocks/tick roll resistance until stopped; repeat in reverse and after dismount. Save during motion and verify speed recovers. Fire while moving against a wall and verify the projectile originates at the collision-clipped post-movement location.
32. Sneak-use an unattached small horse cart and verify a six-row, 54-slot chest opens. Fill slot 0 and slot 53 with different named/component-bearing stacks, then close and reopen. Place a second cart and confirm its contents are independent. Open the first cart with two players and transfer distinct stacks concurrently, checking exact item counts and components across the cart, both player inventories and cursors. Move beyond eight blocks or unload the cart while a menu is open and verify stale clicks are rejected; reload and verify the exact stacks return. Repeat through a graceful restart and a forced-process-stop at the click persistence boundary; record any host checkpoint discrepancy. With a horse attached, sneak-use must detach the horse first without opening the menu. A transport cart must not open an inventory or mount on sneak-use.
33. Destructive cart removal is a blocked acceptance case: the release drops its stored inventory when entity drops are enabled. Until an atomic archive-to-world drop path exists, verify the archive is retained and the removed cart's menu is invalidated; this is a preservation fallback, not gameplay parity.
