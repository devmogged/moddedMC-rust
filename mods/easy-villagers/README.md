# Easy Villagers — native Rust server module

Pinned source behavior: **Easy Villagers 1.1.49+26.3** on Minecraft Java
**26.3** (upstream commit `f96d9ad`, Modrinth version `OrdSOsKe`). This is an independent implementation and includes no upstream
copyrighted art or Java source. The eight station blocks use stock Minecraft
barrel models with companion-rendered residents. The captured-villager item
uses a paper carrier and renders as a miniature villager in the companion.

## Survival controls

Sneak-right-click a loaded living villager to capture its validated full NBT
in a non-stackable Villager item. The capsule goes into the main hand if it
is empty or into the first free inventory slot. A full inventory prevents
capture when the hand is occupied. The host journals the capsule and entity
removal together. Mounted
villagers and villagers carrying passengers are rejected before any snapshot
or inventory mutation. The host also rejects sleeping vanilla villagers.
Hold the item and right-click the top of a solid block to release at a
collision-safe adjacent location. The mod checks loaded UUID collisions and
the host restore path checks again before consuming the item. Stored identity,
profession, XP, offers and gossip stay in the NBT payload.
A powered dispenser also releases a valid capsule into the adjacent facing
cell, with matching yaw and zero pitch. A blocked or unloaded destination,
malformed capsule or duplicate live UUID leaves the capsule in the dispenser.
Captured custom names appear on the capsule. Renaming or clearing the name
in an anvil changes the villager's name on release or station insertion
(`VillagerData.java:86-90,105-112`). Older unnamed capsules retain their
original captured custom name until they are re-encoded.

Right-click a station while holding an accepted item to insert it. Right-click
empty-handed to collect **one output stack**. Sneak-right-click empty-handed
to retrieve its contained villager(s), unused inputs, seed and workstation.
Breeders return the second installed parent before the first
(`BreederBlock.java:80-103`).
For both trader variants, the resident is retrieved first and then the
workstation, even when trade items remain stored (`TraderBlockBase.java:68-93`).
Breaking a station releases its stored contents. Four input and four output
slots are persisted together with timers and captured villagers in the
block entity. Hopper inputs and outputs follow the source's separate resource
handlers: Auto Trader, Breeder, Incubator and Converter accept their input
items, Farmer and Iron Farm expose outputs only, and Inventory Viewer exposes
only its eight inventory slots. Hoppers take one item at a time.
Exact player-slot and block-entity comparisons commit manual transfers together.
If the entire withdrawal cannot fit in the player's inventory, it stays in the
station. An Inventory Viewer drops its resident capsule at the station when
the player's inventory is full. Creative commodity deposits retain the held
item. Unique villager capsules are always consumed.

Survival station drops carry the resident, inventories and progress into the next
placement. A snapshot that exceeds the saved-stack limit drops the station and
its contents separately.

| Station | Native behavior |
| --- | --- |
| Auto Trader | Install a villager and any valid jobsite in either order; a novice adopts its profession while an experienced villager keeps its career. Insert trade costs, select offer with a held clock; trades every 20 loaded ticks while output has space; tracks uses, villager XP, vanilla career-level thresholds and universal positive-gossip discounts. A matching jobsite triggers an immediate initial restock and later 1,200–3,599-tick restocks; demand updates before uses reset. |
| Trader | Install a villager and optional workstation in either order; a novice adopts the jobsite profession but experienced villagers keep their career. Deposit trade costs, cycle offer with clock, click empty-handed once to perform a **manual** trade at the full displayed price (including universal gossip discount), then again to collect output. Each successful manual trade adds vanilla trading gossip for the interacting player and advances career level at vanilla XP thresholds. The station chooses a new 1,200–3,600-tick restock interval and advances offer demand before resetting uses. A held book opens the native merchant screen. |
| Breeder | Install two different adult villagers, insert 24 nutrition points worth of bread, carrot, potato or beetroot, and receive a new baby capsule at roughly 1,200 loaded ticks. The newborn inherits the station biome's villager type when the optional worldgen lookup is available. |
| Incubator | Insert a villager capsule. Baby age advances twice as fast; once age exceeds 20 adult ticks, the adult capsule moves to an available output slot. Adult age continues advancing while output is full. |
| Breeder | Install two different adult villagers, insert 24 nutrition points worth of bread, carrot, potato or beetroot (or items with a villager-food component), and receive a new baby capsule at roughly 1,200 loaded ticks. Items with an explicitly removed villager-food component cannot fund breeding. The newborn inherits the station biome's villager type when the optional worldgen lookup is available. |
| Incubator | Insert a baby villager capsule. Baby age advances twice as fast; once age exceeds 20 adult ticks, the adult capsule moves to an available output slot. |
| Converter | Insert villager capsule, one golden apple and a weakness potion; cure through 6,180 loaded ticks, then wait for the recorded placer/first user to be online before awarding the cure gossip and returning the capsule. Babies age from the first active conversion tick and continue aging while finalization is blocked. |
| Farmer | Install a seed to grow the internal crop, even without a villager. Harvests require an adult farmer; any non-nitwit with nonpositive villager XP adopts the farmer profession on insertion (`FarmerTileentity.java:53-59`). Sneak-click with an empty hand removes the seed before the resident, preserving harvested output (`FarmerBlock.java:81-106`). |
| Iron Farm | Install a villager; every 4,800 occupied loaded ticks an internal golem cycle inserts 3–5 iron ingots and 0–2 poppies if output has space. The resident's stored age advances through adulthood on occupied ticks (`IronFarmTileentity.java:58-65`, `VillagerTileentity.java:89-101`). Removing the villager pauses the cycle; installing a villager resumes the saved timer. |
| Iron Farm | Install a villager; every 4,800 occupied loaded ticks an internal golem cycle inserts 3–5 iron ingots and 0–2 poppies if output has space. Sneak-right-click with any held item retrieves the resident before other interactions (`IronFarmBlock.java:65-81`), provided the capsule fits in the player's inventory. Removing the villager pauses the cycle; installing a villager resumes the saved timer. |
| Inventory Viewer | Install a villager, then right-click to open its eight editable inventory and four equipment slots in an 18-slot stock chest menu. Native equipment fitting, villager pickup rules, and one-item armor limits govern insertion; binding effects prevent noncreative armor removal. Viewers share the same contents, and stale clicks cannot overwrite external changes. Sneak-right-click retrieves the original villager capsule with its remaining items. |

Sneak-extraction returns the resident, crop or workstation to the selected
hotbar slot when the main hand is empty, or to available inventory space when
it is occupied (`TraderBlockBase.java:68-93`, `FarmerBlock.java:81-106`,
`InventoryViewerBlock.java:71-79`).

Farmer residents continue aging through adulthood even without a planted seed
(`FarmerTileentity.java:104-115`, `VillagerTileentity.java:89-101`).

Seven craftable station items have matching source recipes in
`resources/data/easy_villagers/recipe/`; the pinned Inventory Viewer has no
crafting recipe. The module supplies its required `c:` item-tag fallbacks
under `resources/data/c/tags/item/`. Native timers advance only while
the corresponding chunks are ticking. Every harvest, trade, birth and
conversion updates consumed inputs, outputs and villager state in **one**
validated block-entity commit. A full output bank stalls villager production
and trades without consuming inputs. Farmer and iron-farm cycles instead
retain the loot that fits, discard overflow and restart, as in the pinned
Java release.

Trade costs without component requirements accept matching items with extra
components (such as renamed emeralds), following
`AutoTraderTileentity.java:93-108`. Output stacking still requires identical
components. Component-constrained costs compare only the required effective
native components, preserving any extra components on unconsumed payment.

The Converter selects the last matching golden-apple and weakness resources
in input slot order and consumes one of each atomically
(`ConverterTileentity.java:122-143`).

## Server configuration

Optional `config/easy-villagers/easy-villagers.json` is loaded at registration.
Use `/moddedmc reload` to apply a changed file without restarting. Missing keys
use source defaults; invalid or unknown keys reject registration or leave the
previous settings active on reload. Existing trader restock deadlines are
preserved; new restock intervals use the new settings.

```json
{
  "breeding_time": 1200,
  "converting_time": 6000,
  "farm_speed": 10,
  "crop_blacklist": ["#easy_villagers:invalid_farmer_crop"],
  "iron_farm_spawn_time": 4800,
  "trader_restock_min_time": 1200,
  "trader_restock_max_time": 3600,
  "auto_trader_restock_min_time": 1200,
  "auto_trader_restock_max_time": 3600,
  "auto_trader_cooldown": 20,
  "incubator_speed": 2,
  "universal_reputation": true,
  "trade_cycling": true,
  "villager_sound_amount": 20,
  "villager_inventory_sounds": true
}
```

Times are ticks; conversion includes another 180 ticks for its source phases.
Farm speed is the denominator of the growth chance. Blacklist entries accept
item IDs and item tags. Disabling universal reputation uses the acting player's
weighted gossip for manual trading and zero gossip discount for auto trading.
Utility stations still batch work in 20-tick steps, so completion can be rounded
up to the next callback. Both trader variants restock on the first eligible
callback strictly after the persisted deadline (source `TraderTileentityBase.java:152`).
The source's `villager_sound_amount` controls the
ambient sound opportunity interval (one chance in 40 per eligible tick,
minimum 1); station sounds use the vanilla Blocks sound category. Production
and conversion cues follow committed station transitions. Installing or removing
residents and planting seeds emits the corresponding source cue only after
the player inventory and station state have committed together. Audio is batched
with station work, so cues may be delayed by up to one station interval.
With the companion, set `easy_villagers\:villager_volume=0.25` in the local
`config/moddedmc-sound-volumes.properties` file, then reload resources (F3+T).
The default is 1; 0 mutes these station cues. The override applies only to the
source's selected Blocks-category sounds, preserving ordinary living villagers'
and unrelated block sounds. Carried villager capsules have independent ambient
sound opportunities at the same interval, delivered only to the owner;
`villager_inventory_sounds: false` disables these inventory sounds.
With the companion, V captures the targeted villager and C cycles offers in
the open merchant. Both keys are rebindable. A recovery compass can also
reroll a manual Trader's offers when both item banks are empty and its adult
resident has zero trade XP. Set `trade_cycling: false` to disable rerolls.
The optional original-art package adds the merchant cycle button and station
inventory textures. See the [packaging instructions](INTEGRATION.md#original-screen-pack).

Right-click an Auto Trader, Breeder, Incubator, Converter, Farmer or Iron Farm
with a book to open its input and output inventory. The book stays in your hand. Inputs follow machine-specific restrictions.
Output slots allow withdrawal. The view refreshes when automation or a
machine cycle changes the contents.

## Remaining parity and safety boundaries

Right-click a Trader with a book to open the native merchant screen. Select
an offer and click its result to trade from your inventory. The payment
slots show the current price. The C key rerolls offers when the installed
villager has zero trade XP and the station has no pending items.

Both traders use
the native saved-merchant interface to initialize offers and append career
offers at level-up without spawning the resident. Manual Trader prices
include the acting player's active Hero of the Village discount when the host
exposes the effect instance; automatic trades do not use player effects.
Farmer seed admission uses the active `minecraft:villager_plantable_seeds`
item tag, block-item mapping and configured blacklist. Growth reads the crop's
integer age property and harvests the mature block's active loot table with
an empty tool. The iron farm rolls the active iron-golem table with a native
unspawned golem and lava damage. Both retain full stack components, respect
item stack limits, and discard overflow before resetting their cycle.
The mod rejects live riders and direct passengers using the entity/mob
relationship APIs; the host also rejects these for vanilla villagers.
Preserving the original UUID and using one block state per station are
deliberate safety and stock-client compatibility deviations from the Java
mod.
Capsule release checks for duplicate UUIDs in loaded and saved entity records.
Captured-villager inventory transfers, player and dispenser capsule release,
and native hopper, dropper and hopper minecart moves use the host's durable
transaction journal.

Unit tests cover serialization, malformed identities, passenger/mount refusal,
UUID byte ordering and per-machine UUID deduplication, weighted universal gossip
discounts and manual trading gossip, breeder nutrition and
offspring uniqueness, incubator full outputs, converter costs and owner gossip,
farmer/iron output capacity, automated and manual trades, price modifiers,
restock and one-shot extraction. Dedicated survival, restart, multiplayer and
crash scenarios live in `tests/scenarios/easy-villagers-*.txt`. The
[integration notes](INTEGRATION.md#issue-195-parity-and-verification) track
server and companion acceptance evidence.
