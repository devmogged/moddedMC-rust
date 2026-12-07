# Epic Knights 10.18

Rust port of the 26.3 release, using registry identifiers and numeric gameplay
facts from the upstream 26.3 branch at
`3fa61e22ee6b962861b34cdcf443239d01f9f5e6`. Registry identifiers remain
`magistuarmory:...`; the native mod crate is `epic-knights`.

## Local resources

Epic Knights is All Rights Reserved. No upstream code, textures, or original
JSON files are committed. Before packing for local use, prepare the supported
recipes, loot tables and tags from the exact NeoForge 26.3 10.18 jar:

```powershell
python mods/epic-knights/prepare-resources.py "X:\T3 Projects\mcmod-rust\cache\epic-knights-10.18\epic-knights-26.3-neoforge-10.18.jar"
```

The script validates the release SHA-1 and uses Java 25 and an installed
Minecraft 26.3 client to export the release model layers. Set `JAVA_HOME` to
a Java 25 JDK and use `--minecraft-home` if the vanilla client is installed
outside the launcher default. The export prepares models, armor textures,
banner sprites and the effect icon for the companion resource pack. Recipes
and tags are checked against the registered items. Output is ignored by Git. Pack only for authorized local use. The
coordinator owns packaging and live scenario execution.

## Release inventory audit

The SHA-1-checked NeoForge 26.3 release contains 453 recipes: 366 shaped,
47 smithing transforms, 33 dye recipes, four blasting recipes and three
custom recipes. The default-profile importer emits 453 recipes (including
the three native finishers), eight loot tables and 41 item tags (including
local aliases). It also retains the 18 banner pattern definitions and their
18 tags; the engine resolves them through the synchronized banner registry.
The four release damage-type definitions are imported independently of item
profiles. Shield overflow and failed parries use `magistuarmory:additional`
after native block admission. Silver and armor piercing retain their own types.
The 32 merchant offers are registered natively rather than imported.

The release does not ship advancement definitions or armor set bonuses.
Its decorative block registrations are the eleven material-specific pavises
and their shared upper collision block. The native port registers enabled
material variants with 16 rotations, release-sized collision, and saved
single-stack shield recovery when either half breaks. Tin,
silver and bronze ingots are Fabric-only registrations in the release
(`ModItems.java`), not missing NeoForge items. Better Combat capabilities
and weapon attribute metadata are external compatibility data, not native
recipes or additional equipment.

## Coverage and limitations

- Registered weapon and shield variants for all eleven material tiers, special
  melee weapons, armor pieces, bows, crossbows, horse armor, and crafting
  materials. Melee damage, attack speed, reach, durability, repair tags and
  enchantability follow source defaults across all 228 melee weapons.
  Melee modifiers use the release's vanilla base attack damage and speed
  identifiers and shared reach identifier, including during two-handed
  penalties, so stock tooltips can recognize the base attack stats
  (MedievalWeaponItem.java:36,62-76). Weapons with no bonus reach still
  carry the explicit zero-valued reach modifier from the release.
  Netherite weapons retain fire resistance. Both ranged weapons have the
  release durability, enchantability and lack of a repair ingredient.
  Neither ranged weapon burns as furnace fuel (ModItemsProvider.java:185,194).
  The native carriers' inherited cooking fuel component is removed on both
  server stacks and their client projections.
  Wooden melee weapons keep their wooden sword model and release stats but
  use a non-fuel sword carrier; the release does not register them as furnace
  fuel (MedievalWeaponItem.java:46-48; ItemsSupply.java:29).
  Weapon and shield lore follows the release's English trait descriptions,
  order and colors, including the pavise placement hint and two-handed warnings.
  The ranged weapons retain their native draw/velocity profiles without extra
  non-release lore.
  Armor uses per-slot source defense,
  toughness, knockback resistance and durability. Humanoid armor modifiers use
  vanilla slot identifiers (such as `minecraft:armor.helmet`) for each
  attribute, matching the release's native armor construction
  (MedievalArmorItem.java:24-28). Equip sounds follow the
  release's armor materials (including chain, leather and rusted variants).
  All four rusted chainmail pieces use the chain equip sound rather than the
  iron carrier sound (ArmorTypes.java:88; ModItems.java:97-100).
  Their stock-client display names match the release, including Shabby Boots
  (en_us.json:380-383). Vanilla equipment layers use the release's armor textures.
  Gambeson pieces and the flower crown retain their leather models and equip
  sound without inheriting vanilla leather armor's powder-snow protection
  (MedievalArmorItem.java:24-28; ModItems.java:77-80,261).
  Jousting armor also uses its release display names, including Frog-Mouth
  Helm and Jousting Armor (en_us.json:340-343).
  All 70 humanoid armor pieces use the release defaults, including the
  singular gambeson repair tag. The release jar supplies only the plural
  tag, so gambeson has no default repair ingredient unless a datapack
  populates the singular tag. The local importer declares that tag empty.
  Horse armor uses the corresponding vanilla iron and diamond carriers,
  matching the release materials, with the separate chainmail and barding layers.
  Hilts and poles retain their stick models but use a neutral paper carrier
  so they do not inherit vanilla stick cooking fuel; both are plain
  ingredients in the release (ModItems.java:233-234).
  The five iron-ingot-model steel ingredients likewise use paper carriers to
  avoid inheriting the vanilla iron armor-trim material component; they are
  plain items in the release (ModItems.java:227,230-231,235,238).
  Woolen fabric is a plain crafting ingredient (ModItems.java:236). It uses
  an inert paper carrier to avoid exposing string's tripwire placement to
  stock clients, retaining the string item model.
- Vanilla carriers provide the baseline shield/armor/weapon behavior and
  visuals. Heavy shields in either hand of a living entity refresh Slowness I
  according to the source weight threshold (MedievalShieldItem.java:102-108);
  equipped jousting pieces refresh Slowness II.
  Each jousting piece independently applies the penalty; the release has no
  full-set bonus. Its warning appears in item lore. Nonplayer living entities
  wearing a jousting piece in its matching slot also receive Slowness II for
  40 ticks without particles (JoustingItem.java:29-34). The loaded-entity
  scan refreshes both penalties every tick, matching the release cadence.
  All 100 shields use native directional blocking, five-tick activation,
  vanilla disable cooldown, material repair tags and release damage limits.
  Damage above the material-adjusted limit is applied separately with the
  release additional damage source. Attacker-dependent durability wear
  is added before native block wear. Netherite shields are fire resistant;
  shields retain their native lack of enchanting-table enchantability.
  Blocking weapons use the same native shield properties. The release
  direct-hit check and uniform integer roll from 0 through 17 determine
  parry success; a roll must exceed the weapon weight. Indirect hits and
  explosions fail the parry. Failed parries and overflow apply separate
  damage. The server rejects weapon blocking when a vanilla or Epic Knights
  shield is held in either hand or player attack strength is below full.
  Native blocking duration follows the release: 500 / weapon weight or
  12000 times shield weight (including material bonus), truncated to ticks.
  Dyeable armor retains its release default color component. Standalone
  decorations have their original IDs, one-item stack limits and blue italic
  attachment-slot hints (ArmorDecorationItem.java:99-104; en_us.json:425-426),
  with standard crafting recipes imported when available.
  Dyeable armor retains its release default color component. The eleven
  ordinary dyeable humanoid armor pieces display the blue italic dyeability
  hint; jousting armor retains only its movement warning
  (DyeableMedievalArmorItem.java:38-41; JoustingItem.java:38-41; en_us.json:424).
  The wearable crown and flower crown display the dyeability hint followed by
  the helmet attachment hint (DyeableWearableArmorDecorationItem.java:61-65;
  ModItems.java:260-261; en_us.json:424-425).
  The companion follows the wearer's pose for attached decorations and
  draws the saved tint with the release's undyed overlay.
  Two-handed weapon penalties update the saved attribute component on player
  inventory weapon stacks when offhand occupancy changes. Guarded slot edits
  preserve unrelated stack components and reject a concurrent offhand swap.
  Native equipment synchronization applies the changed damage/speed and
  exposes them in stock attribute tooltips. The active penalty also adds two
  red warning lines, clearing them on restoration.
  Both held weapon stacks on nonplayer living entities use the same penalty
  transition during the per-tick equipment scan, preserving other
  components and native drop chances.
  Incoming damage hooks implement release armor piercing, silver undead
  bonuses (taking precedence over piercing), halberd dismount and flameblade
  laceration for living causing entities, including mobs. Native mitigation
  accounts for armor, toughness, source-aware enchantments, resistance and
  absorption consumption. Silver and piercing apply their release-specific
  secondary damage sources before the original hit continues.
  Halberd dismount rolls use a uniform integer from 0 through 19 scaled by
  incoming damage relative to the active built-in weapon damage modifier.
  Admitted weapon parries, lance and halberd impacts, monster equipment and
  native ranged sound pitch use the shared world-seeded Java-compatible gameplay
  stream. Other vanilla randomness and restart persistence of the world stream
  remain unsynchronized with Java.
  Active medieval shields and blocking weapons take precedence over attacker
  special effects, as in CommonEvents.java:77-92. Vanilla shields do not.
  Laceration applies the server-side max-health modifier for its calculated
  duration. The companion displays its release icon and localized name.
  Lances use right-click raised/lowered state, mounted forward speed and mass
  for charge damage, impact motion, dismount and attack-period cooldowns.
  A charge applies its boosted hit as `magistuarmory:entity_additional` when
  silver or armor piercing does not already apply the boosted damage.
  A successful charge immediately raises the surviving lance, before a player
  can switch slots; the inventory tick also raises a selected lance during
  cooldown (LanceItem.java:164-168,218-223). Guarded edits preserve impact wear
  and other stack data.
  The server checks the mounted player's view ray each tick for an automatic
  lance collision, using native outline clipping and the normal attack path.
  A direct mounted attack against an eligible target opens a five-tick
  dismount window. Both direct and automatic impacts use the remaining
  fraction of that window as their release dismount chance.
  Cooldowns replace existing timers using each inventory stack's actual
  native cooldown group. The companion advertises per-lance entity click
  actions through the generic player-action catalog. A valid click opens a
  five-tick dismount window, with chance decaying from 100% to 20% on the
  independently traced charge. Targets sharing
  the attacker's root vehicle are excluded. Nonqualifying living-target strikes
  deal zero damage. Successful lance impacts use the release's one-point
  ordinary wear or randomized armor/blocking-dependent wear based on material,
  charge bonus and the held stack's maximum durability, including positive
  saved max-damage overrides (LanceItem.java:158-161). The guarded edit applies
  the exact wear regardless of Unbreaking and preserves creative immunity.
  When impact wear breaks a lance, it drops two sticks plus the release's
  material-specific recovery items once and plays the break sound. The release's automatic
  collision is player-client driven; its ordinary mob attacks have no
  collision-speed producer. The port traces collision on the server and uses the
  companion or native click for timing. The lowered and raised models follow
  the saved state. The longbow uses the release's 36-tick
  quadratic draw curve and 4.3 projectile speed, while the heavy crossbow uses
  a 50-tick charge (modified by Quick Charge), 4.3 arrow speed and 2.15 firework
  speed. Both use native ammunition, durability and enchantment handling.
  The resource pack uses the release's draw stages and loaded arrow and
  firework models. Draw stage timing uses the default profiles. The release has no separate blunt
  stun, generic mounted-target damage multiplier, or special sweep penalty.
- Imported standard shaped, blasting and smithing transform recipes are available
  as local datapack resources. Tag ingredients use the object format accepted by
  Pumpkin's dynamic recipe loader. The importer supplies the conventional
  cobblestones tag for stone weapon and shield recipes
  (recipe/stone_ahlspiess.json:9). Darkening and gilding templates display
  Pumpkin's dynamic recipe loader. The iron nugget conventional tag includes
  vanilla iron nuggets so the Messer Sword recipe is retained
  (recipe/messer_sword.json:8). Darkening and gilding templates display
  their armor and ingredient instructions using stock lore, without the
  unrelated netherite upgrade tooltip; the smithing template icon and custom
  recipe IDs are retained. The release's template descriptions are defined in
  `ModItems.java:239-252` and `en_us.json:845-854`.
  Dye recipes accept one target and multiple dyes, preserving saved components.
  The local importer also generates a native-module-scoped heraldry recipe:
  a crafting finisher transfers the banner base color and layers onto eligible
  paintable shields, chest equipment and body-slot equipment while retaining
  other saved components. Plain banners can be replaced; patterned equipment
  must be stripped first. General configuration can restrict surcoats to
  the mod's own armor, and
  surcoat/caparison names use English suffixes on stock clients.
  The stock recipe-book entry uses the always-registered medieval bag as a
  placeholder; the finisher replaces it with the actual decorated item. Live crafting
  and rendering still need coordinator verification. Decoration attachment
  stores source slot-compatible entries, opaque tint and same-kind replacement
  in namespaced custom data without discarding existing armor components.
  Attachment checks the stack's effective equippable component for an armor
  slot and uses the item's default slot to match the decoration. A decoration
  with a saved armor-slot override also counts as wearable during recipe
  matching, so two wearable decorations cannot be combined.
  Vanilla turtle helmets accept head-slot decorations, including wearable
  decorations, through the native recipe and finisher
  (ArmorComponents.java:11-22; ArmorDecorationRecipe.java:54-76;
  ArmorDecorationItem.java:86-90; WearableArmorDecorationItem.java:46-51).
  Elytra likewise accept chest-slot decorations, retaining their damage and
  flight equipment components (ArmorComponents.java:11-22;
  ArmorDecorationItem.java:86-90).
  Carved pumpkins accept head-slot decorations and support their removal
  (ArmorComponents.java:11-22; ArmorDecorationItem.java:86-90).
  All seven wearable vanilla skulls and heads also accept head-slot decorations
  and support removal under the same slot rule.
  Dyeable standalone decorations expose their release default tints, and the
  first attachment adds a stock-client-visible decorated name without stacking
  the prefix on subsequent attachments. Crafting a decorated item alone
  returns a one-use medieval bag containing the original equipment, recovered
  banner and decorations; using the bag empties the used hand before returning
  contents in saved slot order or dropping overflow, skipping empty container
  stacks as in the release
  (MedievalBagItem.java:35-38). The bag displays the release's blue italic opening hint
  (MedievalBagItem.java:43-48; en_us.json:414).
  All 18 release pattern items and their local recipes,
  pattern definitions and tags are prepared; the engine resolves custom tags
  in the same order as client loom buttons and preserves layer holder IDs.
  The client pack includes the released sprites and localized pattern names.
  Pattern items use the vanilla flower-pattern carrier with their own tag.
  Targeted engine tests and live verification remain pending. Pattern items
  display their release English names, including the distinct lion designs,
  and use a stock banner-pattern icon rather than ordinary paper
  (en_us.json:568-585; ModItems.java:207-224). Placed pavises persist the
  shield stack including paint, pattern, enchantment and damage components.
  Placement uses the native replaceability of the lower cell, requires ordinary
  air or water in the upper cell, and checks the initial lower collision before
  applying the saved block-state rotation to both halves (PaviseItem.java:77-153,
  177-197). It plays the wood placement sound and registers the lower half's
  standing-banner support requirement.
  Their transient item displays are rebuilt on chunk load. The local resource
  preparation generates a tilted pavise plate, supports and material textures
  with ordered, dye-tinted heraldry (up to 17 patterns) using stock item models.
  The display carrier is separate from the saved shield. Original textures
  and generated models are local-only; run preparation before packaging.
  Baked UV orientation, transparency and depth ordering need live visual
  verification against the release renderer. Handheld shields have a separate
  companion renderer for the released resting and blocking models.
  Pick-block on either half resolves the saved shield, including its components,
  before native inventory selection; a missing lower block entity yields no item.
  Live verification remains pending.
- The eight source loot tables are appended to their matching vanilla chests
  through native nested evaluation (same seeded random stream, weighted
  alternatives and variable rolls). The local resource preparation above
  remains required. The original loot JSON stays local.
  Disabled loot items become empty weighted entries during preparation, so
  disabling barding does not increase the chance of chainmail horse armor.
- The release's 18 novice shepherd pattern offers and 14 common wandering
  trader decoration offers are appended through native merchant pools, with
  release emerald prices, use limits, experience and reputation discount.
  Native offer sampling and existing saved offers are preserved. The
  deterministic merchant scenario exposes both pools, verifies representative
  release prices and limits alongside a vanilla control, and checks saved
  offers after a server restart.
- New zombies and skeletons in the Overworld, piglin brutes, zombified
  piglins and wither skeletons receive the release's default equipment pools
  on Hard difficulty. Each slot rolls separately, with half chance for
  shields; duplicate entries retain their weighting and missed rolls preserve
  native gear. The reason-aware vanilla spawn callback skips saved mobs
  and dimension transfers, and supplies the world RNG for every draw.
  The generated `mobs_equipment.txt` accepts custom pools. Each line is
  `mob[,mob] dimension[,dimension] chance | head | chest | legs | feet | main | off`.
  Use full vanilla mob IDs, `*` for all dimensions or the default chance,
  and space-separated item IDs in each slot. Unqualified items refer to
  Epic Knights. Duplicate entries increase weight; empty slots are allowed.
  The global default chance uses release single precision before conversion
  to a roll bound. Explicit pool chances use double precision.
  Disabled and unregistered items are removed from the weighted pools before
  sampling, as in the release's registry lookup. Disabled items are omitted from new
  shepherd and wandering trader offers.
  One matching pool is selected uniformly per spawn. Restart to apply edits.
  Pool matching accepts both vanilla resource-name spellings from the host
  (`zombie` and `minecraft:zombie`), without matching foreign namespaces.
  The [deterministic spawn scenario](../../tests/client/epic-knights-mob-equipment.txt)
  checks the Hard-only gate and gear persistence; its fresh-package run remains
  pending.
- The native mod data directory's `general.txt` is created with the release
  defaults on first startup. It accepts the original general option names as
  key=value lines: monster equipment enablement, hard-only restriction, default
  chance, replacement of native equipment, surcoat eligibility, and switches
  disabling attack reach, lance collision, armor piercing, laceration,
  two-handed penalties, and weapon blocking. Optional native-port switches
  default to false: `disableRandomizedParrying` (always parry direct non-explosion
  hits), `disableShieldOverflow` (no shield overflow), `disableSilverDamage`, and
  `disableHalberdDismount`. Changes require a restart.
- The same directory contains `profiles.txt`, with optional
  `catalog_id.field=value` overrides. Melee and shield IDs are shared
  across materials (for example `pike` or `pavese`);
  the original Java weapon and shield keys also work (for example
  `stiletto`, `giantLance`, `pavise` and `heavyCrossbow`).
  Armor profiles accept
  release family names (including `rustedCrusader` and `maximilianHelmet`)
  and exact piece IDs (for example `knight_chestplate`). Exact piece
  overrides take precedence over family statistics.
  Melee fields: `baseAttackDamage`, `baseAttackSpeed`, `bonusAttackReach`,
  `sizeFactor`, `weight`, `armorPiercing`, `twoHanded`, `maxBlockDamage`,
  `canBlock`, `isFlamebladed`, `isHalberd`.
  Shield fields: `baseDurability`, `materialFactor`, `weight`,
  `maxBlockDamage`, `repairable`.
  Armor fields: `toughness`, `knockbackResistance`, `enchantmentValue`,
  and slot-specific durability/defense (e.g. `chestplateDefense`).
  Ranged fields: `durability`, `pullTime`, `projectileSpeed` affect native
  gameplay. The companion uses the synchronized draw time for model stages
  and crossbow charging prediction, including Quick Charge. Unspecified or invalid values preserve
  defaults. Item profiles also accept `enabled=false` to omit
  registration after a restart: `pike.enabled=false` disables every material
  variant, and `iron_pike.enabled=true` overrides that family for one item.
  Armor type keys (such as `chainmail`) apply to the matching pieces, with
  exact item overrides taking precedence. Ingredients, horse armor, standalone
  decorations and banner pattern items accept exact IDs. The medieval bag remains
  available because the crafting finishers depend on it. Prepare the full local
  resources with `prepare-resources.py <jar>` before packaging. On startup the
  host filters the mod's packaged recipe and item-tag references and preserves
  disabled loot entries as equally weighted empty entries. A restart applies
  changed enable flags without rebuilding a full package. Resources already
  omitted by a pack-time profile still require repackaging to restore them.

## Acceptance checklist

1. Combat and equipment. Run `w1-epic-knights`, `epic-knights-shield-resolution`,
   `epic-knights-living-heavy-shield` and `epic-knights-jousting-decoration`
   from `tests/scenarios/`. With two players, swap the offhand while watching the
   attack modifiers on the held two-handed weapon. Land a flameblade hit and
   check the max-health reduction, localized effect and laceration icon.
2. Mounted lance and ranged weapons. Run `epic-knights-lance-state` and the
   [real-client lance scenario](../../tests/client/epic-knights-lance-presentation.txt). With two
   mounted players, charge at an eligible target after a click and check the
   dismount window, knockback and exact wear, including with Unbreaking. Check
   the raised model after impact and recovery drops on break. Draw the longbow
   and heavy crossbow and check the default pull stages and loaded projectile.
3. Crafting and heraldry. Run `w1-epic-knights-smithing`. Use a custom pattern
   in the loom, place the banner and apply it to compatible gear. Attach and
   remove decorations on native and vanilla armor, then open the recovery bag
   with a full inventory (`epic-knights-recovery-bag` exercises the released
   insertion order, overflow, damage preservation and offhand use).
   Compare dyed armor and barding with the release.
4. Trades, loot and spawns. With the full local pack loaded, collect matching
   vanilla chest loot, check the new shepherd and wandering trader offers,
   then sample custom mob equipment on Hard. Restart and check that saved
   offers and gear survive.
5. Client rendering. Run [the shield and equipment presentation scenario](../../tests/client/epic-knights-equipment-presentation.txt).
   Compare a heraldic shield in both hands at rest and while blocking, followed
   by a parrying weapon, an armed armor stand or mob, a decorated helmet and
   chestpiece, and a horse with mixed banner patterns. Check against 10.18 in
   first and third person.
6. Placed pavises. Verify both pick-block halves return the exact heraldic stack.
   Reload the chunk and compare the display, then break either half and count
   one recovery stack. Check support removal and the rotation of each half.

The local client pack supplies all 100 handheld shield definitions, 70
humanoid armor models, 29 decoration definitions, surcoat and caparison
overlays, and the laceration icon. The companion reads the synchronized
equipment's saved banner colors, ordered patterns and decoration tags.

### Round 3 verification

- Strict Clippy passed for `epic-knights` and `moddedmc-api`. All 108 mod and
  168 SDK tests passed, along with the companion tests and 10 importer tests
  with the local 26.3 release jar.
- The Windows diagnostic server passed `w1-epic-knights`,
  `epic-knights-jousting-decoration`, `epic-knights-living-heavy-shield`,
  `epic-knights-lance-state`, `epic-knights-shield-resolution`, and
  `epic-knights-pavise-lifecycle`. The pavise check preserved the saved
  rotation, banner layers, and damage across restart and recovered the stack
  by breaking the lower half. The shield scenario checked 9, 18, and 71 points
  of accumulated wear and 12 remaining health after the overflow hit.
  `epic-knights-chest-loot` generated chainmail horse armor alongside the
  vanilla dungeon loot and verified that the generated chest survived restart.
  `w1-epic-knights-smithing` consumed the three gilding inputs and returned
  ceremonial boots. `epic-knights-combat-effects` checked the attack penalty
  and its removal with two players connected. It also verified that a
  flamebladed sword hit reduced a husk's maximum health from 20 to 14.
  The mod archive SHA-256 was
  `95f751363bc7ae1602ad794cd1cf4c74694709a8200bb5979c9aff654ce06dc3`.
- The native Java 26.3 client captured the resting and blocking shield in
  both hands, a ranseur parry, and worn heraldry and decorations. The render
  diagnostics passed. The follow-up run with a clean disconnect passed in
  full, including an explicit equip-settle interval before parrying. The
  caparison now uses its own baked horse model and animation as in 10.18;
  the updated native capture matches the released caparison silhouette and
  heraldry placement, with the armor stand unchanged. The companion build
  passed all 137 tests, including the local release model import.
  The corresponding release capture used the same 40-tick equip settling
  interval and matched the ranseur pose and caparison. The release diagnostics
  reported six pre-existing missing sprite/texture references unrelated to
  those captures; native diagnostics and shutdown passed (39/39 steps).
- The native lance presentation passed 18/18 steps, including the held model
  context, lowered and raised captures, the persisted raise flag after use,
  render diagnostics and clean shutdown.
- The diagnostic server passed `epic-knights-merchant-offers`, including
  shepherd patterns, the three tested wandering trader decoration prices,
  vanilla control offers and offer persistence after restart.
- Exact-engine verification and the remaining gameplay acceptance checks are
  still open.
