# Remaining host requirements

The current host already provides owned controlled projectile spawn, swept collision, direct/causing entity damage, item stack wear, fluid contact, collider raycast, block destruction and additive chest loot. The native port uses these without ABI changes.

Remaining generic operations:
- Authoritative PvP/friendly-fire permission for attributed projectile hits.
- Timed-use stage progress/elapsed release with original stack identity and atomic inventory/held-stack cartridge transfer.
- Projectile fluid-entry and precise hitbox/impact context, permission-aware block mutation and durable projectile state. Tagged block destruction uses a second collider ray to the reported impact; native TNT priming still needs an operation.
- Loot append pools supporting source uniform counts, and mob equipment/AI/dispenser hooks.
- Client scope/model/sound effects where vanilla carriers are insufficient.

See PORT-STATUS.md for what is wired today. No engine or SDK files were modified.
