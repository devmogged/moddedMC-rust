# Remaining host requirements

The current host provides owned controlled projectile spawn, swept collision, direct/causing entity damage, item stack wear, fluid contact, collider raycast, block destruction, additive chest loot, native mob equipment and gun goals.

Gun mob spawn rolls use the scoped vanilla spawn hook and native spawn RNG. Type-wide goals are retained so saved or subsequently equipped mobs can fire; per-spawn goals alone would not survive reload. Ordinary equipment drop chances are preserved. No additional ABI operations are required for these mechanics.

Remaining generic operations:
- Full-inventory atomic cartridge transfer with the borrowed held gun's state. PR #1193 supplies elapsed use and original hand validation, but the ordinary item-use callback only writes back the two held stacks; the journaled item-use exchange requires an archive participant.
- Pillager charging and holding poses and skeleton gun arm poses need client presentation for the gun items. The goal uses a per-mob local RNG for combat timing and spread; exact native mob RNG stream parity would require a native combat-time random interface.
- Precise multipart previous hitbox/impact context, permission-aware block mutation and durable projectile state. Previous positions and nearby entity bounds now cover ordinary previous-frame hitbox fallback. PR #1205 supplies fluid height and shape clipping, now used for initial bounding-box water contact and swept water and lava entry. Tagged block destruction and native TNT priming use a second collider ray to the reported impact.
- Seed-reproducible world RNG for dispenser spread is still unavailable; the port uses its existing projectile RNG. Cartridge dispensing, ownerless controlled spawn and atomic selected-slot debit use the projectile-world interface.
- Client scope/model effects where vanilla carriers are insufficient; timed reload and firing cues use original event identifiers with stock aliases or an operator-supplied audio pack. Cocking animation and client-local fly-by and water-hit effects still need client support.

See PORT-STATUS.md for what is wired today.

Enchantment admission for the bundled 1.5.4 tags is registered through the
appended `moddedmc:enchantments` v1 operation from PR #1243. The host also
resolves vanilla item tags. Remaining parity limits: runtime changes to the
independent `musketmod:enchantable/*` tags do not update the registered
additions, and vanilla supported-only datapack additions are not automatically
promoted to primary admission as in the upstream gun mixin.
