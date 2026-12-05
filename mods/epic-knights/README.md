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

The script validates SHA-1, selects only supported JSON formats, rejects
unregistered item references, and adds vanilla equivalents for common material
tags. Output is ignored by Git. Pack only for authorized local use. The
coordinator owns packaging and live scenario execution.

## Release inventory audit

The SHA-1-checked NeoForge 26.3 release contains 453 recipes: 366 shaped,
47 smithing transforms, 33 dye recipes, four blasting recipes and three
custom recipes. The default-profile importer emits 453 recipes (including
the three native finishers), eight loot tables and 41 item tags (including
local aliases). It also retains the 18 banner pattern definitions and their
18 tags; the engine resolves them through the synchronized banner registry.
The four release damage-type definitions are imported independently of item
profiles. This preserves their registry identities for future separate-hit
combat handling; importing the definitions alone does not implement it.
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
  The native carriers still accept fuel-slot insertion because item defaults
  cannot remove inherited components; their burn time is overridden to zero.
  Wooden melee weapons keep their wooden sword model and release stats but
  use a non-fuel sword carrier; the release does not register them as furnace
  fuel (MedievalWeaponItem.java:46-48; ItemsSupply.java:29).
  Weapon lore records release weight, two-handed level, and reach, and labels
  piercing, silver bonus, block limit, laceration,
  dismount and ranged draw/velocity properties as release values.
  Armor uses per-slot source defense,
  toughness, knockback resistance and durability. Humanoid armor modifiers use
  vanilla slot identifiers (such as `minecraft:armor.helmet`) for each
  attribute, matching the release's native armor construction
  (MedievalArmorItem.java:24-28). Equip sounds follow the
  release's armor materials (including chain, leather and rusted variants).
  All four rusted chainmail pieces use the chain equip sound rather than the
  iron carrier sound (ArmorTypes.java:88; ModItems.java:97-100).
  Their stock-client display names match the release, including Shabby Boots
  (en_us.json:380-383). Stock carrier armor visuals are retained.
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
  matching the materials used by the release.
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
  scan refreshes both penalties once per second, so nonplayer onset and remaining
  duration on removal can differ by up to 19 ticks from the per-tick release.
  All 100 shields use native directional blocking, five-tick activation,
  vanilla disable cooldown and block wear, material repair tags, and their
  release damage limits (including fractional material bonuses). Netherite
  shields are fire resistant. Shields retain the native shield carrier's lack
  of enchanting-table enchantability (MedievalShieldItem.java:46-48,63-71;
  ShieldsSupply.java:26-28). Excess damage remains part of the original hit
  rather than being dealt as a separate release damage source. Native wear
  uses the blocked amount; the release's additional attacker-dependent wear
  and weight-dependent maximum use duration require host support.
  Block-capable melee weapons use native directional blocking, five-tick
  activation and their material-independent release damage caps. They also use
  the shield break sound when the item breaks, as the release shares the shield
  properties with blocking weapons (MedievalWeaponItem.java:46-48;
  MedievalShieldItem.java:63-71). Other melee weapons retain their carrier's
  break sound. The native damage-type filter allows ordinary melee attacks
  (including mace and spear)
  but excludes projectiles and explosions. This approximates the release's
  direct-hit check; unusual or custom direct damage types are not covered.
  The server rejects weapon blocking when a vanilla or Epic Knights shield
  is held in either hand. Client selection of the shield over the weapon
  and shields supplied by unrelated mods are not reproduced.
  Blocking weapons require the native player's fully recovered attack strength
  at partial tick zero and current attack speed (MedievalWeaponItem.java:203-205).
  No separate attack-attempt history is maintained. This follows Pumpkin's
  native timer; its reset behavior still requires live comparison with the
  release. Shields are unaffected. Random parry checks,
  weight-dependent use duration, separate overflow damage and custom wear
  remain pending.
  Dyeable armor retains its release default color component. Standalone
  decorations have their original IDs, one-item stack limits and blue italic
  attachment-slot hints (ArmorDecorationItem.java:99-104; en_us.json:425-426),
  with standard crafting recipes imported when available. Decoration rendering is pending.
  Dyeable armor retains its release default color component. The eleven
  ordinary dyeable humanoid armor pieces display the blue italic dyeability
  hint; jousting armor retains only its movement warning
  (DyeableMedievalArmorItem.java:38-41; JoustingItem.java:38-41; en_us.json:424).
  The wearable crown and flower crown display the dyeability hint followed by
  the helmet attachment hint (DyeableWearableArmorDecorationItem.java:61-65;
  ModItems.java:260-261; en_us.json:424-425).
  Standalone decorations have their original IDs and one-item stack limits,
  with standard crafting recipes imported when available. Decoration rendering
  is pending.
  Two-handed weapon penalties update the saved attribute component on player
  inventory weapon stacks when offhand occupancy changes. Guarded slot edits
  preserve unrelated stack components and reject a concurrent offhand swap.
  Native equipment synchronization applies the changed damage/speed and
  exposes them in stock attribute tooltips. The active penalty also adds two
  red warning lines, clearing them on restoration.
  Both held weapon stacks on nonplayer living entities use the same penalty
  transition during the once-per-second equipment scan, preserving other
  components and native drop chances. Per-tick nonplayer timing and live
  multiplayer verification remain pending.
  Player melee hooks implement release armor piercing, silver undead bonuses
  (which take precedence over piercing), halberd dismount rolls, and flameblade
  laceration with a server-side max-health modifier. Bonus calculations
  approximate source mitigation using armor, toughness, resistance and
  the vanilla Protection enchantment on the target player's worn armor
  (CombatHelper.java:88-134). Protection is summed and capped at 20 points;
  nonplayer equipment, other enchantments, absorption consumption and custom
  damage sources are not reproduced. Halberd dismount rolls use a uniform integer from 0
  through 19 scaled by incoming damage relative to the active weapon damage
  modifier. Special-effect attack scaling uses the release's built-in base
  attack damage, selecting the penalized modifier when the held stack has
  a positive two-handed penalty marker, regardless of saved attribute overrides
  (MedievalWeaponItem.java:84-87,110-122,156-165). The SDK has no access to the
  world's seeded random stream, so the mod uses its own random generator.
  Active medieval shields and blocking weapons take precedence over attacker
  special effects, as in CommonEvents.java:77-92. Vanilla shields do not
  suppress those effects through this rule.
  The player hit hooks do not expose
  nonplayer attackers. Laceration lasts for its calculated duration: the
  released effect inherits MobEffect.shouldApplyEffectTickThisTick (false in
  26.3), so its conditional applyEffectTick method is not invoked. Exact piercing needs a source-aware native mitigation
  calculation (including invulnerability and enchantments), read/write access
  to current absorption, and a melee hook that can replace the original hit
  with the release damage source instead of adding damage before native
  mitigation. Silver additionally needs the ability to apply the source-specific
  mitigated bonus before scaling it and preserve the source's replacement-hit
  semantics (without mitigating the bonus again). The custom client icon
  requires client effect registry synchronization.
  Lances use right-click raised/lowered state, mounted forward speed and mass
  for charge damage, impact motion, dismount and attack-period cooldowns.
  A successful charge immediately raises the surviving lance, before a player
  can switch slots; the inventory tick also raises a selected lance during
  cooldown (LanceItem.java:164-168,218-223). Guarded edits preserve impact wear
  and other stack data.
  A direct player strike substitutes for the source's automatic collision
  packet and five-tick click window (the host has no lance collision or
  attack-click timing hook for this mechanic); a qualifying direct strike
  always attempts dismount. Targets sharing the attacker's root vehicle
  are excluded. Nonqualifying living-target strikes
  deal zero damage. Successful lance impacts use the release's one-point
  ordinary wear or randomized armor/blocking-dependent wear based on material,
  charge bonus and the held stack's maximum durability, including positive
  saved max-damage overrides (LanceItem.java:158-161). Native durability handling retains
  enchantment and creative behavior; the release directly edits damage.
  When impact wear actually breaks a lance, it drops two sticks plus the
  release's material-specific recovery items. Native break handling prevents
  duplicate recovery from the release's repeated pre-wear break callback;
  ordinary wear and creative immunity are preserved. Fully blocked or rejected
  hits and model animation remain pending. Nonplayer melee, exact weapon parry
  and shield overflow remain pending. The longbow now uses the release's 36-tick
  quadratic draw curve and 4.3 projectile speed, while the heavy crossbow uses
  a 50-tick charge (modified by Quick Charge), 4.3 arrow speed and 2.15 firework
  speed. Both use native ammunition, durability and enchantment handling.
  Client draw animation and live verification remain pending. The release has no separate blunt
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
  banner and decorations; using the bag returns contents to the player or
  drops overflow, skipping empty container stacks as in the release
  (MedievalBagItem.java:35-38). The bag displays the release's blue italic opening hint
  (MedievalBagItem.java:43-48; en_us.json:414).
  All 18 release pattern items and their local recipes,
  pattern definitions and tags are prepared; the engine resolves custom tags
  in the same order as client loom buttons and preserves layer holder IDs.
  Pattern items use the vanilla flower-pattern carrier with their own tag.
  Targeted engine tests and live verification remain pending. Pattern items
  display their release English names, including the distinct lion designs,
  and use a stock banner-pattern icon rather than ordinary paper
  (en_us.json:568-585; ModItems.java:207-224). Placed pavises persist the
  shield stack including paint, pattern, enchantment and damage components.
  Placement honors a saved block-state rotation, plays the wood placement
  sound, and registers the lower half's standing-banner support requirement.
  Their transient item displays are rebuilt on chunk load. The local resource
  preparation generates a tilted pavise plate, supports and material textures
  with ordered, dye-tinted heraldry (up to 17 patterns) using stock item models.
  The display carrier is separate from the saved shield. Original textures
  and generated models are local-only; run preparation before packaging.
  Baked UV orientation, transparency and depth ordering need live visual
  verification against the release renderer. Custom armor, handheld shield
  and decoration rendering remain pending.
  Pick-block on either half resolves the saved shield, including its components,
  before native inventory selection; a missing lower block entity yields no item.
  Live verification remains pending.
- The eight source loot tables are appended to their matching vanilla chests
  through native nested evaluation (same seeded random stream, weighted
  alternatives and variable rolls). The local resource preparation above
  remains required; no original loot JSON is committed. Coordinator must
  verify active datapacks and runtime loot.
  Disabled loot items become empty weighted entries during preparation, so
  disabling barding does not increase the chance of chainmail horse armor.
- The release's 18 novice shepherd pattern offers and 14 common wandering
  trader decoration offers are appended through native merchant pools, with
  release emerald prices, use limits, experience and reputation discount.
  Native offer sampling and existing saved offers are preserved; live merchant
  verification remains pending.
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
  Disabled items are removed from the weighted pools before sampling, as in
  the release's registry lookup. Disabled items are also omitted from new
  shepherd and wandering trader offers.
  One matching pool is selected uniformly per spawn. Restart to apply edits.
  Live verification remains pending.
- The native mod data directory's `general.txt` is created with the release
  defaults on first startup. It accepts the original general option names as
  key=value lines: monster equipment enablement, hard-only restriction, default
  chance, replacement of native equipment, surcoat eligibility, and switches
  disabling attack reach, lance collision, armor piercing, laceration,
  two-handed penalties, and weapon blocking. Changes require a restart.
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
  gameplay. Unspecified or invalid values preserve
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

Live verification is delegated to the coordinator via
`tests/scenarios/w1-epic-knights.txt` and
`tests/scenarios/w1-epic-knights-smithing.txt`.
