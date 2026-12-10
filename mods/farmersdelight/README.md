# Farmer's Delight native port

A partial Rust port of Farmer's Delight 1.21.1-1.3.4 from
https://github.com/vectorwing/FarmersDelight/tree/1.21,
revision `dd8b9b0` (MIT). All included models, textures, recipes and loot
tables come from that version's source repository. The original license is
included as `LICENSE.md`.

The hanging tomato model uses default face shading on 26.3 so the original
green foliage and red fruit are visible on the port's block carrier.

## Implemented

- All six crop crates: carrot, potato, beetroot, cabbage, tomato and onion.
  `ModBlocks.java` registers these as ordinary blocks with
  `Block.Properties.ofFullCopy(Blocks.OAK_PLANKS).strength(2, 3).sound(WOOD)`.
  The matching `ModItems.java` entries are ordinary `BlockItem` instances.
- Rice bag, a plain block with `Block.Properties.ofFullCopy(Blocks.WHITE_WOOL)`.
- Cooking Pot progress writes use the managed inventory transaction guard,
  including ticks that do not advance the displayed progress arrow. Serving
  containers can be supplied while a recipe is running; the regression cases
  `tests/client/farmersdelight-pot-live-container.txt` and
  `tests/client/farmersdelight-pot-live-container-phases.txt` check transfer,
  serving counts and inventory conservation without reopening the pot.
- Straw, canvas, tree bark, rice panicles and raw rice.
- Raw cabbage, tomato and onion can be eaten with their original hunger,
  saturation and consumption timing.
- Fried Egg with the original furnace, smoker and campfire recipes, including
  their recipe unlocks. It restores 4 hunger and 3.2 saturation.
- Egg Sandwich made with bread and two Fried Eggs. It restores 8 hunger
  and adds 12.8 saturation before the normal saturation cap.
- Honey Cookies and Sweet Berry Cookies craft in batches of eight and eat in
  0.8 seconds. The honey recipe returns the glass bottle.
- Melon Juice uses the released recipe. Drinking it takes 1.6 seconds,
  heals one heart at full hunger, and returns an empty bottle in Survival.
- Nether Salad uses crimson fungus, warped fungus and a bowl. It stacks to 16,
  restores 5 hunger and 4 saturation, and returns the bowl when eaten.
  Each serving has a 30% chance of applying Nausea for 12 seconds.
- One milk bucket and four glass bottles craft four Milk Bottles and return the
  bucket. Each 1.6-second drink removes one randomly selected active effect and
  returns an empty bottle in Survival.
- Pie Crust uses three wheat and either bucketed or bottled milk, returning
  the milk container. Eating it restores 2 hunger and 0.8 saturation.
- The cake recipe accepts a mixture of milk buckets and bottled milk. Each
  spent ingredient returns its own bucket or glass bottle.
- Rice and straw bales follow the clicked face. Both reduce landing damage
  to one fifth, matching the source. Canvas rugs use the released flat model
  and craft two rugs from one canvas.
- Novice and apprentice farmers can buy the four cultivated crops. Wandering
  traders can sell cabbage seeds, tomato seeds, rice or onions. These are the
  released default offers in the native merchants' sampled pools.
- Plant onions and cabbage seeds in farmland, rice in source water over soil,
  and tomato seeds in farmland. The crops use scheduled random ticks and raw
  light, with rice forming a second block and budding tomatoes becoming a
  fruiting vine. Picking a ripe vine drops tomatoes and resets its age.
- Craft rope from straw, hang it below a block, and extend the column downward
  by using more rope on it. Fruiting tomatoes can climb three sections of rope.
  Sneak-use bone meal to advance a ripe vine into the rope above. Harvest
  hanging fruit by right-clicking the vine. Player breaks return the configured
  rope. With permanence enabled, a non-player replacement also restores rope
  if its resulting state has not changed since the replacement.
- The released recipes for packing and unpacking the cabbage, tomato and
  onion crates and rice bag, and for turning rice panicles into rice.
- Flint, iron, diamond, golden and netherite knives with the source tier's
  attack, tool, durability and repair components. Their crafting, smithing and
  recycling recipes come from the released datapack. Breaking a ripe rice
  panicle with a knife yields one rice and one straw. Breaking it by hand
  yields the rice panicle.
- Original block models, textures, loot tables and axe mineability tags.
- Thirteen original vanilla-format recipes: three vanilla-crop crates and
  their unpacking recipes; canvas, book, painting and scaffolding from canvas;
  lead from straw, packed mud from straw and mud, and paper from tree bark.

The carrot/potato/beetroot crate recipes consume nine corresponding vanilla
crops and unpack to nine. `enableVanillaCropCrates` defaults to true in
`Configuration.java`; its NeoForge-only recipe condition was removed because
the vanilla 26.3 datapack reader does not implement NeoForge conditions. The
configuration toggle is not yet ported.

## Cutting board

The board loads the release's 72 cutting and 33 salvaging recipes through the
merged datapack resource API. It matches tool tags, consumes one ingredient per
cut, applies native durability wear and rolls each output independently using
the tool's Fortune level. The inventory and carved flag use the release's NBT
keys. Hoppers use the same inventory through the native item input and output
callbacks.

The optional Silent Gear recipe needs its dependency and older NeoForge recipe
format. NeoForge item abilities still need runtime integration. A dispenser
facing a cutting board now uses the same cutting plan as a player: rejected
tools stay in their slot, and a successful cut replaces the selected tool and
the board inventory together before publishing the results. The headless and
real-client `farmersdelight-dispenser-board.txt` scenarios passed on the 26.3
server: rejected tools remained intact, successful cuts consumed one ingredient
and applied one durability point, restart preserved both inventories, and a
final-use knife broke. The client observed the cut sound, five item particles
and the minced beef output. Ordinary dispenser behavior away from the board
was also verified. The manual cutting path uses `farmersdelight-cutting-board.txt`.

## Common configuration

Create `config/farmersdelight/common.json` in the server directory before
starting the server. The categories and option names follow the released
1.3.4 common configuration. Missing options use the released defaults shown
below. Restart the server after changing the file.

```json
{
  "settings": {
    "enableRopeReeling": true,
    "enableFarmerFDTrades": true,
    "enableWanderingTraderFDTrades": true
  },
  "farming": {
    "richSoilBoostChance": 0.2,
    "enableTomatoVineClimbingTaggedRopes": true,
    "defaultTomatoVineRope": "farmersdelight:rope"
  },
  "crafting": {
    "enableVanillaCropCrates": true,
    "cuttingBoardFortuneBonus": 0.1
  },
  "overrides": {
    "enableCuttingBoardDispenserBehavior": true,
    "enablePumpkinPieSneakToPlace": false,
    "enableVanillaSoupExtraEffects": true,
    "enableRabbitStewBuff": true,
    "stack_size": {
      "enableStackableSoupItems": true,
      "soupItemList": ["minecraft:mushroom_stew", "minecraft:beetroot_soup", "minecraft:rabbit_stew"]
    }
  },
  "world": {
    "generateFDChestLoot": true,
    "generateVillageCompostHeaps": true,
    "generateFDCropsOnVillageFarms": true
  },
  "debug": {"enableTomatoRopePermanence": true}
}
```

Disabling reeling leaves sneak-use available for bell activation. Disabling
tagged-rope climbing restricts growth to the native Farmer's Delight rope.
The configured returned block is resolved from its default block state;
the native rope instead recomputes its connections. An unknown block falls
back to the native rope. Disabling permanence prevents non-player
replacements from restoring the rope, but player breaks still return it.
Disabling dispenser cutting restores the ordinary dispenser dispatch
including against a board, without disabling manual cutting.
The two trade switches independently disable newly generated Farmer's Delight
farmer and wandering trader offers; existing saved offers are preserved.
Rich soil boost chance accepts 0 (disabled) through 1 (every eligible soil
random tick), with 0.2 as the default. Normal crop growth and mushroom
colonization are independent of the boost. Out-of-range values are rejected.
Turning off vanilla crop crate recipes disables packing carrots, potatoes
and beetroots. Existing crates can still be unpacked. Fortune adds the
configured probability per level to each cutting-board output roll. It
accepts 0 through 1. The pumpkin pie switch requires sneaking to place a
vanilla pumpkin pie. The world switches independently control loot in newly
opened chests, compost heaps in new villages, and crop replacements in new
village farms.

The soup settings independently control Nourishment from vanilla soups, the
rabbit stew nutrition and effect buff, and stacking to 16 for the supplied
vanilla item IDs. The rabbit stew buff supplies its own Nourishment.

## Status effect overlays

The Java companion draws the release's Nourishment hunger icons and Comfort
heart sheen. To disable either, add its setting to
`config/farmersdelight-client.properties` in the client's game directory and
restart the client.

```properties
enableNourishmentHungerOverlay=false
enableComfortHealthOverlay=false
```

## Source-verified food values (reference only)

`food_values.json` records **74** FoodProperties constants and three vanilla
soup overrides from the exact official `FoodValues.java` source. The original
MIT Java fixture is preserved under `tests/fixtures/FoodValues.java` and can
be independently checked with:

```powershell
py -3 mods/farmersdelight/tools/extract_food_values.py --check
```

`src/food_values.rs` exposes a typed, once-parsed lookup with tests covering
cabbage/tomato/onion, nourishment and Hunger effects, chance/duration, fast
food, always-edible food and bowl remainders. The manifest retains literal
Java saturation and chance values. The `KELP_ROLL` record constructor
specifies absolute saturation and a custom eating duration. The port uses
item defaults to translate the reference values into 26.3 food components.

## Remaining behavior

Rope connections, reeling and the 24-block upward scan for native bell activation
are implemented and accepted on the 26.3 server and real client. Connection and
reeling scenarios verified the resulting states across restart; screenshots
showed connected arms, the bell tie and the retained rope segments. The bell
scenario recorded a distinct vanilla bell sound before and after reconnect.
Wild crop acquisition, straw harvesting from vanilla plants, knife
carving and knockback, bark extraction, cooking, prepared foods, decorations
and most loot are still missing.
The original 1.3.4 NeoForge server confirmed mature onions, cabbages,
rice and rooted tomatoes, including the rice panicle's light threshold.
Run `tests/scenarios/farmersdelight-crop-growth.txt` to exercise the port's
planting, growth, harvesting and persistence on the 26.3 server. Run
`tests/scenarios/farmersdelight-tomato-ropes.txt` for vertical rope
placement, bone meal, hanging fruit, and restart persistence. See
`tests/scenarios/farmersdelight-knives-straw.txt` for knife crafting, durability,
rice harvest and rope crafting, and `docs/ws/buja.md` for the earlier milestones.
