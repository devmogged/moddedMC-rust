# Remaining host requirements

The current host provides owned controlled projectile spawn, swept collision, direct/causing entity damage, item stack wear, fluid contact, collider raycast, block destruction, additive chest loot, native mob equipment and gun goals.

Gun mob spawn rolls use the scoped vanilla spawn hook and native spawn RNG. Type-wide goals are retained so saved or subsequently equipped mobs can fire; per-spawn goals alone would not survive reload. Ordinary equipment drop chances are preserved. Native-reason spawns include scripted Recruits patrols, which now run the same equipment hook.

Host integration:
- Full-inventory cartridge debit is now implemented using the journaled item-use exchange and a persisted cumulative cartridge-consumption counter as its archive participant. No additional host operation is needed for reload.
- Pillager charging and holding poses and skeleton gun arm poses need client presentation for the gun items. Gun goals use the native combat RNG for timing, strafing and spread.
- The host provides previous-frame multipart hitboxes and persists controlled projectile flight. Player launch journals the staged hand edit with the complete projectile batch. Tagged effects query native projectile permissions for spawn protection, the world border and mob griefing. The margin-aware native sweep selects exact current boxes and returns native multipart regions. The native owner predicate covers vehicle-group clearance. PR #1205 supplies fluid height and shape clipping, used for initial bounding-box water contact and swept water and lava entry. Tagged block destruction and native TNT priming now use the exact native contact cell. The mod dispatches native block callbacks after fluid arbitration, then emits the confirmed projectile-land event.
- Dispenser dispersion uses the world's native Gaussian and uniform float draws through the block-world interface. Cartridge dispensing, ownerless controlled spawn and atomic selected-slot debit use the projectile-world interface.
- Client scope/model effects where vanilla carriers are insufficient; timed reload, firing, fly-by and water-hit cues use original event identifiers with stock aliases or an operator-supplied audio pack. Native fly-by packets target eligible players and water-hit packets use the confirmed fluid surface. Cocking animation, client-local impact particles and block-material impact audio still need client/host support.

See PORT-STATUS.md for what is wired today.

The five guns use the live `musketmod:enchantable/*` item tags for vanilla
enchantments. Both admission predicates follow the current datapack, and
enchantments that support a gun also accept it at the enchanting table, as in
the NeoForge 1.5.4 gun mixin.
