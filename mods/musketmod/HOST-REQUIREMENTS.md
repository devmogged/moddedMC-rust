# Remaining host requirements

The current host already provides owned controlled projectile spawn, swept collision, direct/causing entity damage, item stack wear, fluid contact, collider raycast, block destruction and additive chest loot. The native port uses these without ABI changes.

Remaining generic operations:
- Full-inventory atomic cartridge transfer with the borrowed held gun's state. PR #1193 supplies elapsed use and original hand validation, but the ordinary item-use callback only writes back the two held stacks; the journaled item-use exchange requires an archive participant.
- Precise multipart previous hitbox/impact context, permission-aware block mutation and durable projectile state. Previous positions and nearby entity bounds now cover ordinary previous-frame hitbox fallback. PR #1205 supplies fluid height and shape clipping, now used for initial bounding-box water contact and swept water and lava entry. Tagged block destruction uses a second collider ray to the reported impact; native TNT priming still needs an operation.
- Vanilla mob equipment: hook default equipment population for pillagers and AbstractSkeleton variants (including command, egg and other spawn paths that populate equipment); expose native difficulty, mob RNG and a loot evaluation using the actual entity and origin with selector context, then replace the native main-hand stack. `Mobs::on_spawned` accepts only staged mod mobs and only natural/chunk-generation spawns. `roll_entity` evaluates a synthetic entity with a damage context rather than the source selector context.
- Vanilla gun goals: allow additive goals on existing vanilla types, with native goal lifecycle, target validity, line of sight, movement/strafe, look and aggression, hand equipment and timed use/release. Goal registration currently accepts registered mod types only. The gun stack needs native load/unload and durability mutation with real projectile ownership; mobs reload without inventory cartridges. Source pillager pose also needs native charging/holding presentation.
- Cartridge dispensing: register behavior for a specific native item, with dispenser position/facing, world RNG and atomic selected-slot consumption on successful firing. The controlled projectile spawn currently rejects missing owners; dispenser shots need ownerless controlled projectiles and damage attribution without fabricating a living owner. The existing projectile impact path applies the mob multiplier and native team admission to non-player owners, but native mob firing is not wired yet.
- Client scope/model effects where vanilla carriers are insufficient; timed reload and firing cues use original event identifiers with stock aliases or an operator-supplied audio pack. Cocking animation and client-local fly-by and water-hit effects still need client support.

See PORT-STATUS.md for what is wired today. No engine or SDK files were modified.

Enchantment admission for the bundled 1.5.4 tags is registered through the
appended `moddedmc:enchantments` v1 operation from PR #1243. The host also
resolves vanilla item tags. Remaining parity limits: runtime changes to the
independent `musketmod:enchantable/*` tags do not update the registered
additions, and vanilla supported-only datapack additions are not automatically
promoted to primary admission as in the upstream gun mixin.
