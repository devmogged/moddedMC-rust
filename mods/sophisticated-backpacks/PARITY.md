# Release parity ledger (#204)

Reference: Backpacks 26.3-3.26.23.2266 and Core 26.3-1.5.44, pinned
commits in README. Item IDs below omit the sophisticatedbackpacks namespace.
All listed upgrade items are registered; all upstream non-dye recipes are
present, with vanilla equivalents for common loader tags. Registration and
recipe tests do not prove the effects. Infinity items have no ordinary
survival crafting recipe upstream.

| Feature / item IDs | Remaining dependency or implementation | Acceptance case |
| --- | --- | --- |
| backpack, copper_backpack, iron_backpack, gold_backpack, diamond_backpack, netherite_backpack | Release defaults and per-tier startup configuration (1–144 inventory slots, 0–10 upgrade slots), four storage pages, saved nonshrinking capacity profiles and carrier identity implemented. Armor-slot first initialization uses equipped CAS; native smithing rejects malformed/stacked carriers and preserves identity. Global ownership audit remains outstanding. | Fill last slot of each tier, upgrade and reopen after restart; retain contents, upgrade state and identity; reject malformed stacked carriers; test netherite fire resistance. |
| pickup_upgrade, advanced_pickup_upgrade | Native contact pickup applies persistent basic/advanced filters and commits the exact dropped-item remainder with saved storage. Startup config `config/sophisticated-backpacks/pickup.json` accepts `{"filterSlots":9,"advancedFilterSlots":16}` (both 1–20; Core FilteredUpgradeConfigBase.java:11; Backpacks Config.java:175–176). Menu and matching use the configured count; excess saved templates become inactive and are discarded on the next settings save. Each enabled pickup-response upgrade (including magnet) is evaluated separately against current storage, offering only the remaining count and stopping when exhausted; insertion-triggered compaction can free space before the next response (Backpacks CommonEventHandler.java:341–355; Core InventoryHelper.java:117–134, PickupUpgradeWrapper.java:23–36, MagnetUpgradeWrapper.java:93–98). The remaining-count cap prevents overcollection across responses. Configurable row layout, carrier ownership and live verification remain. | Full player inventory, matching/rejected item, partially filled bag and competing pickup; configure slot 20 and reduce capacity without losing active templates; two eligible upgrades with compaction between responses conserve exact counts. |
| filter_upgrade, advanced_filter_upgrade | Persistent ghost templates (9/16 by default); startup config `config/sophisticated-backpacks/filter.json` accepts `{"filterSlots":9,"advancedFilterSlots":20}` (both 1–20; Core FilteredUpgradeConfigBase.java:11; Backpacks Config.java:171–172). Menus, cursor edits and matching use the configured counts; excess saved templates are inactive and discarded on the next settings save. Direction, allow/block/storage and advanced item/mod/tag/component matching; default enabled blocklist, both directions (Core FilterLogic.java:36–37,136–139; FilterUpgradeWrapper.java:31–32,49–65). Manual storage slots bypass I/O filters (Core StorageInventorySlot.java:16,31–37); direct upgrade processing uses raw storage, and transfers through Inception apply the child's I/O filter (Backpacks InventoryModificationHandler.java:20–35; InceptionInventoryHandler.java:45–54). I/O filter ghost slots reject duplicate effective item resources (including damage and components), even when their serialized patches differ (Core FilterLogic.java:287–293). Configurable row layout, external block/item capability routing and real-client controls/verification remain. | Configure default and custom template counts including slot 20, reduce capacity, deny then allow, verify manual access and nested directional filtering, compare component variants and restart. |
| magnet_upgrade, advanced_magnet_upgrade | Native contact and carried remote item pickup use the shared durable item transfer, per-upgrade contents filters and independent persisted item/XP toggles. The same magnet.json startup config accepts filterSlots (9) and advancedFilterSlots (16), both 1–20 (Core FilteredUpgradeConfigBase.java:11; Backpacks Config.java:173–174). Menus and matching use the configured count; reducing it disables excess templates, which are discarded on the next settings save. `config/sophisticated-backpacks/magnet.json` accepts `magnetRange` (3) and `advancedMagnetRange` (5), both 1–20. Carried magnets scan the inflated block AABB every ten ticks and compare exact stack, bag archive and carrier inventory before crediting accepted items. Finite pickup delays are permitted; never-pickup items and remote-movement prevention markers (scoreboard tag PreventRemoteMovement or native custom-data key sophisticatedcore:prevent_remote_movement) are excluded. Placed magnets now debit ground items and credit the exact archive in one journal, with machine override markers and validated nested storage. Carried and placed magnets also journal XP orb debits with tank credits, honoring the independent XP toggle and whole-point capacity. Large stacked orbs with a fractional remainder beyond one vanilla record are collected in whole units; carried XP rechecks the inventory before committing but does not yet journal its custody guard. Placed scans respect the independent item/XP toggles and retry at ten ticks after collection or an empty eligible scan, otherwise forty ticks (Core MagnetUpgradeWrapper.java:79–114,124–138,173–194). XP admission checks whole-point tank capacity and stops on the first eligible failed insertion. Linked/open placed storage, exact cell and carrier custody fencing, Java-compatible prevention-data integration and live verification remain. | Configure slot 20, reduce capacity and preserve active templates and toggles; put tagged items and XP orbs inside/outside configured range; rejected items remain; no second collection after restart. |
| refill_upgrade, advanced_refill_upgrade | host-backpack-transfers and backpacks-filter-settings: cursor-aware count, ANY/hotbar/offhand targets, block-pick interception. | See UPGRADE-CONTRACT; test each target and failed comparison. |
| deposit_upgrade, advanced_deposit_upgrade, restock_upgrade, advanced_restock_upgrade | Sneak-use container transfers with per-upgrade filters. Parent-installed deposit traverses validated Inception inventories in configured order, respecting each child's output filter and restoring rejected transfers to the original child slot (Backpacks DepositUpgradeWrapper.java:47–65, InceptionUpgradeWrapper.java:38–54, InceptionInventoryHandler.java:45–54). Restock schedules non-GUI compaction for the slots that receive items and applies it to the same saved-bag candidate before committing the actual extraction (Backpacks RestockUpgradeWrapper.java:53–62; Core InventoryHandler.java:110, CompactingUpgradeWrapper.java:49). Parent-installed restock traverses the same validated Inception inventories, applies child input filters and commits the accepted count across all receiving bags (Backpacks RestockUpgradeWrapper.java:53–62, InceptionInventoryHandler.java:45–54). Child-installed deposit upgrades run in wrapper order when Inception upgrades are enabled, using only their own inventory and revalidating child ownership before each debit (Backpacks InventoryInteractionHelper.java:47–54, InceptionUpgradeWrapper.java:69–75, DepositUpgradeWrapper.java:47–65). Child-installed restock also runs in wrapper order when contained upgrades are enabled, filling only its own raw inventory and revalidating ownership before each extraction (Backpacks RestockUpgradeWrapper.java:53–62). Cross-container crash atomicity and worn-backpack targeting remain. | Partially filled source/destination, configured rejected items, parent deposit with nested-first order and child output filter, parent restock with nested-first order, partial capacity and child input filter, restock-triggered compaction frees space before the next source slot, child-only restock fills its own bag, leaves parent and siblings untouched, and rejects duplicate child carriers; concurrent hopper and restart conserve counts. |
| refill_upgrade, advanced_refill_upgrade | Cursor-aware count, ANY/hotbar/offhand targets, block-pick interception. Loaded, unlinked placed backpacks also refill nearby players every five ticks when their collision boxes intersect the block AABB expanded by three blocks, using the same exact archive/player-slot comparison and Inception routing as carried refill (Backpacks RefillUpgradeWrapper.java:53–54,105–149, specifically the entity query at line 112). Linked placed routing and live verification remain. | Test each target, failed comparison, players partly overlapping the placed backpack's range with feet outside it, and players touching the range boundary without overlap; preserve counts and reject unloaded or duplicated carriers. |
| deposit_upgrade, advanced_deposit_upgrade, restock_upgrade, advanced_restock_upgrade | Sneak-use container transfers with per-upgrade filters. Restock schedules non-GUI compaction for the slots that receive items and applies it to the same saved-bag candidate before committing the actual extraction (Backpacks RestockUpgradeWrapper.java:53–62; Core InventoryHandler.java:110, CompactingUpgradeWrapper.java:49). Parent-installed restock uses ordered Inception inventories and child input filters. Child-installed deposit upgrades run in wrapper order when Inception upgrades are enabled, using only their own inventory and revalidating child ownership before each debit (Backpacks InventoryInteractionHelper.java:47–54, InceptionUpgradeWrapper.java:69–75, DepositUpgradeWrapper.java:47–65). Child-installed restock also runs in wrapper order when contained upgrades are enabled, filling only its own raw inventory and revalidating ownership before each extraction (Backpacks RestockUpgradeWrapper.java:53–62). Cross-container crash atomicity and worn-backpack targeting remain. | Partially filled source/destination, configured rejected items, restock-triggered compaction frees space before the next source slot, child-only restock fills its own bag, leaves parent and siblings untouched, and rejects duplicate child carriers; concurrent hopper and restart conserve counts. |
| feeding_upgrade, advanced_feeding_upgrade | Persistent food filters, hunger thresholds, placed/carried feeding and retry cooldowns. Placed feeding checks player collision-box intersection with the block AABB inflated by three, including players whose feet lie outside the range (Core FeedingUpgradeWrapper.java:35,55–59). After native rejection, restore the exact food debit before trying the next eligible slot or Inception source, stopping on success or persistence failure (Core FeedingUpgradeWrapper.java:73–84,87–117). Native finish-use effects/remainders and crash-atomic debit still require host support. | Hunger and saturation thresholds; placed player partly inside the range versus touching its boundary; rejected first item followed by eligible food; consume exactly one on successful feeding and stop on failed persistence. |
| deposit_upgrade, advanced_deposit_upgrade, restock_upgrade, advanced_restock_upgrade | Sneak-use container transfers with per-upgrade filters. Restock schedules non-GUI compaction for the slots that receive items and applies it to the same saved-bag candidate before committing the actual extraction (Backpacks RestockUpgradeWrapper.java:53–62; Core InventoryHandler.java:110, CompactingUpgradeWrapper.java:49). Parent and child restock/deposit use the validated Inception routing described above. Cross-container crash atomicity and worn-backpack targeting remain. | Partially filled source/destination, configured rejected items, restock-triggered compaction frees space before the next source slot, child-only restock fills its own bag, leaves parent and siblings untouched, and rejects duplicate child carriers; concurrent hopper and restart conserve counts. |
| feeding_upgrade, advanced_feeding_upgrade | Persistent food filters, hunger thresholds, placed/carried feeding and retry cooldowns. Startup config `config/sophisticated-backpacks/feeding.json` accepts `{"filterSlots":9,"advancedFilterSlots":16}` (both 1–20; Backpacks Config.java:169–170; Core FilteredUpgradeConfigBase.java:11). Menus and matching use the configured count; excess saved templates are inactive and discarded on the next settings save, preserving the active templates and feeding policy. Placed feeding checks player collision-box intersection with the block AABB inflated by three, including players whose feet lie outside the range (Core FeedingUpgradeWrapper.java:35,55–59). After native rejection, restore the exact food debit before trying the next eligible slot or Inception source, stopping on success or persistence failure (Core FeedingUpgradeWrapper.java:73–84,87–117). Configurable row layout, native finish-use effects/remainders and crash-atomic debit still require host support. | Hunger and saturation thresholds; configure slot 20 and reduce capacity while preserving active templates and feeding policy; placed player partly inside the range versus touching its boundary; rejected first item followed by eligible food; consume exactly one on successful feeding and stop on failed persistence. |
| alchemy_upgrade, advanced_alchemy_upgrade | backpacks-player-upgrades: native potion use/effects and remainder placement tied to debit. | Matched potion and full remainder storage; effect, bottle and debit happen together, with configured triggers. |
| tool_swapper_upgrade, advanced_tool_swapper_upgrade | Native pre-mine and pre-attack hooks select tools and commit exact held-slot swaps; advanced filter and mode settings persist. Weapon ranking prefers swords, uses the last applicable attack modifier for each ID, and passes to the next upgrade when no weapon has positive damage (Backpacks ToolSwapperUpgradeWrapper.java:177–245). Parent-installed attack swaps search ordered Inception inventories and honor child I/O filters; weapon extraction and the complete held-stack return commit together (Backpacks ToolSwapperUpgradeWrapper.java:207–217,248–263). Attack-triggered child-installed swappers run after the parent in validated Inception slot order when contained upgrades are enabled; each uses its own filter and inventory, with the same guarded swap (Backpacks CommonEventHandler.java:268–281; InceptionWrapperAccessor.java:63–66; InceptionUpgradeWrapper.java:68–75). Mining-triggered child-installed swappers use the same validated upgrade order, but search and return tools only within their own raw storage (Backpacks CommonEventHandler.java:251–265; ToolSwapperUpgradeWrapper.java:113–156; InceptionWrapperAccessor.java:63–66). Full player-context mining speed, key-driven interaction suitability and live verification remain. | Select appropriate tool on block/entity action; preserve damage/components and reject conflicting slot updates; repeated modifier IDs and zero-damage candidates do not distort weapon selection; select a weapon from a child and return the old tool across eligible inventories, rejecting a partial return; equip a child-only swapper and verify that disabling contained upgrades prevents both mining and attack swaps; mining must not search sibling or parent storage. |
| mob_catcher_upgrade, advanced_mob_catcher_upgrade | backpacks-player-upgrades and host-durable-transfer: capture eligibility, live entity snapshot and portable state, atomic removal/release. | Capture tagged eligible mob, reject disallowed mob, unload/restart and release the same state once. |
| compacting_upgrade, advanced_compacting_upgrade | Manual and opt-in automatic native 2x2/3x3 compaction on managed storage changes with atomic saved-bag transformations; per-upgrade ghost filters, reversible-only default and opt-in non-reversible recipes with loop rejection. Extraction of the blocked output's item type retries full-slot compaction even if the extracted stack has different components (Core CompactingUpgradeWrapper.java:59–63,104–109,243–247). Ingredient debit and repeated compaction match item ID and effective components including damage, even across equivalent serialized patches (Core CompactingUpgradeWrapper.java:94–95,115–125). If an installed compacting upgrade cannot fit its output, later eligible upgrades can still attempt compaction against unchanged storage (Core InventoryHandler.java:110; CompactingUpgradeWrapper.java:93–134). Compaction outputs and recipe remainders merge into partial stacks by effective item and component identity, preserving their saved component patch (Core CompactingUpgradeWrapper.java:104–105; InventoryHandler.java:319–345). External insertion routing, source configured recipes and exact changed-slot scheduling remain. | Convert exact inputs to recipe output, aggregate equivalent component patches without consuming distinct resources, keep remainder, reject full destination and unmatched recipes; remove a named output-type stack to free space for a previously blocked recipe; verify filter and GUI/non-reversible settings across restart. |
| void_upgrade, advanced_void_upgrade | Persisted item filters, always/slot/storage overflow modes and opt-in GUI voiding. Automatic insertion checks slot overflow before each empty slot, including a matching stack created earlier in the same transfer (Core InventoryHandler.java:391–402,430–436; VoidUpgradeWrapper.java:62–72,227–244). Fluid voiding, external routing and live verification remain. | Matched and rejected item, full and nonfull bag, void only the configured quantity and path; with a stack downgrade, fill one empty slot and void the matching remainder. |
| smelting_upgrade, auto_smelting_upgrade, smoking_upgrade, auto_smoking_upgrade, blasting_upgrade, auto_blasting_upgrade | All six variants have upgrade-owned input, fuel and output slots, continuous fuel and recipe timing, stored XP awarded on extraction, and dedicated managed menu pages. Smoking and blasting use their own recipe types, half the recipe's duration and half the normal fuel burn duration. Automatic variants add eight input and four fuel ghost filters, pull matching stacks from storage, return output and spent fuel containers with partial insertion and transfer cooldowns, and move stored XP into tanks. Automatic input and fuel pulls aggregate stacks by item ID and effective components (including damage) even when serialized patches differ (Core AutoCookingUpgradeWrapper.java:180–205). Automatic output and spent-fuel returns also merge equivalent resources into partial storage stacks before empty slots, preserving the destination component patch and any unaccepted remainder (Core AutoCookingUpgradeWrapper.java:94–111). Manual input/fuel top-ups accept an exact resource already in the slot even after a filter changes; new resources still require validation (Core CookingLogic.java:473–483; AutoCookingUpgradeWrapper.java:196–201 distinguishes automatic pulls). They tick carried backpacks and loaded entries in the placed-carrier ledger; physical placement is not yet enabled. Startup config `config/sophisticated-backpacks/cooking.json` accepts per-variant entries such as `{"smokingUpgrade":{"smeltingSpeedMultiplier":2.0,"fuelEfficiencyMultiplier":1.5}}` (both multipliers 0.25–4.0, default 1.0). Recipe duration divides by speed; fuel duration scales by efficiency divided by speed, after the wrapper modifier (Backpacks Config.java:184–189; Core CookingUpgradeConfig.java:10–14, CookingLogic.java:180–186,287,339–340). | Correct furnace type, fuel burn, filter defaults, pull equivalent component patches up to the slot limit while leaving different resources untouched, top up an existing input/fuel after changing its filter while rejecting new unmatched resources and output insertion, output/remainders, blocked output, restart mid-progress and resume. |
| crafting_upgrade | Dedicated managed 3x3 grid saved on each upgrade, native ordinary recipe preview, exact ingredient debit, container remainders and atomic result insertion into the backpack. Opt-in grid refill (default off) consumes one exact matching ingredient from main storage instead of the grid per occupied cell without a recipe remainder (Core CraftingUpgradeContainer.java:93–114; CraftingUpgradeWrapper.java:57–80). Player/nested/infinity refill, distinct shift-click/cursor routing, alternate recipe selection and live verification remain. | Craft/take output once; toggle refill, exhaust exact storage matches across cells, preserve container remainders, reject stale or full destination; close, remove/reinstall and restart. |
| stonecutter_upgrade | Dedicated input and recipe selection saved on the upgrade; native result list and atomic result insertion into backpack storage. The native interface provides result stacks rather than recipe IDs; selection persists by input item ID and exact result, including changes to input components when the same result remains available (Core BlockConverterRecipeContainer.java:85–112,169–176). Opt-in refill (default off) replaces one consumed ingredient from main storage by item ID and effective components (including damage) on every successful cut, even when the serialized component patches differ, with the output and debit saved together (Core BlockConverterUpgradeWrapper.java:77–90; BlockConverterRecipeContainer.java:241–248,261–272; StonecutterRecipeContainer.java:34–36). Storage-bound results respect installed stack upgrades and downgrades and configured item exclusions (Core BlockConverterUpgradeWrapper.java:68–70; BlockConverterUpgradeContainer.java:67; InventoryHandler.java:173–180). Infinity storage refill, nested storage sourcing, distinct cursor routing and live verification remain. | Select and take output, retain selection across input component changes only if the result is still available, toggle refill, verify exact matching and depletion, merge results above 64 with a stack upgrade and reject overflow with a downgrade, reject stale/full destination; close, remove/reinstall and restart. |
| crafting_upgrade | Dedicated managed 3x3 grid saved on each upgrade, native ordinary recipe preview, exact ingredient debit, container remainders and atomic result insertion into the backpack. Opt-in grid refill (default off) consumes one exact matching ingredient from main storage instead of the grid per occupied cell without a recipe remainder (Core CraftingUpgradeContainer.java:93–114; CraftingUpgradeWrapper.java:57–80). The next-result control cycles matching ordinary recipes and retains the chosen recipe while it matches (Core CraftingUpgradeContainer.java:181–205,213–239); selection is saved on the upgrade and revalidated before taking output. Player/nested/infinity refill, distinct shift-click/cursor routing and live verification remain. | Craft/take output once; cycle alternate results, retain selection across recipe order changes and fall back if unavailable; toggle refill, exhaust exact storage matches across cells, preserve container remainders, reject stale or full destination; close, remove/reinstall and restart. |
| crafting_upgrade | Dedicated managed 3x3 grid saved on each upgrade, native ordinary recipe preview, exact ingredient debit, container remainders and atomic result insertion into the backpack. Opt-in grid refill (default off) consumes one exact matching ingredient from raw main storage first, then the player's main inventory, instead of the grid per occupied cell without a recipe remainder. Player debits and the saved backpack result commit through the archive/player comparison (Core CraftingUpgradeContainer.java:93–114; CraftingUpgradeWrapper.java:57–80). Refill matches item ID and effective components (including damage) in both storage and player inventory, even when serialized component patches differ (Core CraftingUpgradeWrapper.java:66–80). The next-result control cycles matching ordinary recipes and retains the chosen recipe while it matches (Core CraftingUpgradeContainer.java:181–205,213–239); selection is saved on the upgrade and revalidated before taking output. Storage-bound crafting results and overflow remainders respect installed stack upgrades and downgrades and configured item exclusions; grid slots retain native limits (Core CraftingUpgradeWrapper.java:48–54; InventoryHandler.java:173–180). Distinct shift-click/cursor routing and live verification remain. | Craft/take output once; cycle alternate results, retain selection across recipe order changes and fall back if unavailable; toggle refill, exhaust exact storage then player matches across cells, preserve container remainders, merge outputs above 64 with a stack upgrade and reject overflow with a downgrade; reject stale or full destination; close, remove/reinstall and restart. |
| stonecutter_upgrade | Dedicated input and recipe selection saved on the upgrade; native result list and atomic result insertion into backpack storage. The native interface provides result stacks rather than recipe IDs; selection persists by input and result identity. Opt-in refill (default off) replaces one consumed ingredient from main storage by item ID and effective components (including damage) on every successful cut, even when the serialized component patches differ, with the output and debit saved together (Core BlockConverterUpgradeWrapper.java:77–90; BlockConverterRecipeContainer.java:241–248,261–272; StonecutterRecipeContainer.java:34–36). Storage-bound results respect installed stack upgrades and downgrades and configured item exclusions (Core BlockConverterUpgradeWrapper.java:68–70; BlockConverterUpgradeContainer.java:67; InventoryHandler.java:173–180). Infinity storage refill, nested storage sourcing, distinct cursor routing and live verification remain. | Select and take output, toggle refill, verify exact matching and depletion, merge results above 64 with a stack upgrade and reject overflow with a downgrade, reject stale/full destination; close, remove/reinstall and restart. |
| crafting_upgrade | Dedicated managed 3x3 grid saved on each upgrade, native ordinary recipe preview, exact ingredient debit, container remainders and atomic result insertion into the backpack. Opt-in grid refill (default off) consumes one exact matching ingredient from raw main storage first, then the player's main inventory, instead of the grid per occupied cell without a recipe remainder. Player debits and the saved backpack result commit through the archive/player comparison (Core CraftingUpgradeContainer.java:93–114; CraftingUpgradeWrapper.java:57–80). Refill matches item ID and effective components (including damage) in both storage and player inventory, even when serialized component patches differ (Core CraftingUpgradeWrapper.java:66–80). The next-result control cycles matching ordinary recipes and retains the chosen recipe while it matches (Core CraftingUpgradeContainer.java:181–205,213–239); selection is saved on the upgrade and revalidated before taking output. Distinct shift-click/cursor routing and live verification remain. | Craft/take output once; cycle alternate results, retain selection across recipe order changes and fall back if unavailable; toggle refill, exhaust exact storage then player matches across cells, preserve container remainders, reject stale or full destination; close, remove/reinstall and restart. |
| stonecutter_upgrade | Dedicated input and recipe selection saved on the upgrade; native result list and atomic result insertion into backpack storage. The native interface provides result stacks rather than recipe IDs; selection persists by input and result identity. Opt-in refill (default off) replaces one consumed ingredient from main storage by item ID and effective components (including damage) on every successful cut, even when the serialized component patches differ, with the output and debit saved together (Core BlockConverterUpgradeWrapper.java:77–90; BlockConverterRecipeContainer.java:241–248,261–272; StonecutterRecipeContainer.java:34–36). Storage-bound results respect installed stack upgrades and downgrades and configured item exclusions (Core BlockConverterUpgradeWrapper.java:68–70; BlockConverterUpgradeContainer.java:67; InventoryHandler.java:173–180). Result insertion also fills partial stacks by item ID and effective components, preserving the existing stack's component patch (Core InventoryHandler.java:319–345). Infinity storage refill, nested storage sourcing, distinct cursor routing and live verification remain. | Select and take output, toggle refill, verify exact matching and depletion, merge results above 64 with a stack upgrade and reject overflow with a downgrade, merge equivalent component patches in full storage while preserving distinct resources, reject stale/full destination; close, remove/reinstall and restart. |
| smithing_upgrade | Dedicated persistent template/base/addition slots and native result control; takes output into backpack storage atomically. Storage-bound output respects installed stack upgrades and downgrades and configured item exclusions (Backpacks SmithingUpgradeContainer.java:60–72; Core InventoryHandler.java:173–180). `Crafting::smithing_ingredient` is available, but the context-only menu admission callback lacks a world handle; alternate result destinations remain unsupported. | Take output once; accept output within an upgraded stack and reject overflow with a downgrade without consuming inputs; enforce input rules; close and restart. |
| anvil_upgrade | Dedicated managed page with two persistent upgrade-owned inputs, native result preview, rename/clear, material and level debit, and output to backpack storage. The stock menu uses a rename command instead of a text field; direct cursor/player-inventory output, source shift-click routing, and crash/client verification remain. | Repair, rename and merge enchanted items; check levels, exact remaining materials, full storage and upgrade removal/reinstall. |
| stack_upgrade_starter_tier, stack_upgrade_tier_1, stack_upgrade_tier_2, stack_upgrade_tier_3, stack_upgrade_tier_4, stack_upgrade_omega_tier, stack_downgrade_tier_1, stack_downgrade_tier_2, stack_downgrade_tier_3 | Implemented default release products (1.5, 2, 4, 8, 16, INT_MAX, 1/8, 1/16, 1/32), candidate native limits, clamping, exact logical pages and cross-page downgrade/removal guard; tank/battery stored quantity guards use default base capacities. Startup config `config/sophisticated-backpacks/stack.json` accepts `{"nonStackableItems":["minecraft:ender_pearl"]}`: listed items retain their native stack limit in both upgraded and downgraded storage (Core StackUpgradeConfig.java:26–29,58–70; InventoryHandler.java:173–175). An explicit list replaces the default bundle and shulker-box exclusions, including when empty (Core StackUpgradeConfig.java:26–55,58–70); backpack identity protection remains mandatory. Changes do not rewrite existing stacks. Coordinator host/runtime verification, live config reload and configurable capacities remain. | Combine factors, test native 16/64/unstackable and configured excluded items, huge counts and downgrade refusal; restart without truncation. |
| stack_upgrade_{starter_tier,tier_1,tier_2,tier_3}_to_tier_{1,2,3,4}_conversion (ten increasing pairs) | Implemented pure pair matching and durable right-click conversion of exact installed tier; survival consumes one token, creative retains it. Coordinator host/runtime verification pending. | Each valid pair; wrong source, no-space and insufficient capacity rejection; conversion consumed once. |
| infinity_upgrade, survival_infinity_upgrade | Source-traced exclusive upgrades; both allow installation and extraction, but admin mode gates removal and empty-slot seeding on gamemaster permission, independent of creative mode. Managed clicks preserve exact seeds, automatic insertion cannot seed without a player, and matching resource extraction never consumes seeds. Sorting cannot rewrite seeds. Host projects native-sized stacks rather than the Java INT_MAX display; carriers/opaque stateful items and oversized physical seeds remain excluded. Placed-block break/pickup protection awaits physical placement. | Unit tests for both permission modes, exact seed preservation, stale mode, insertion/extraction and conflicts. Live menu and placement verification remain. |
| tank_upgrade, pump_upgrade, advanced_pump_upgrade, xp_pump_upgrade, battery_upgrade | Persistent tanks, transactional multi-tank bucket input, bounded XP exchange, native Mending proposals committed with the exact equipment and XP debit, and battery processing that preserves the individual transfer limits between closed-bag ticks. A completed container stranded in its input slot by a blocked result slot is moved to the matching result slot when space returns, without a second fluid transfer (Core TankContainerHandler.java:127–141,160–174; TankUpgradeWrapper.java:339–350 relocates invalid legacy inputs on wrapper creation; the port retries completed containers during its persisted processing tick). Empty supported containers can enter the fill slot even when the current fluid is incompatible; exchange waits for compatible fluid (Core TankContainerHandler.java:66–79,223–229). Nested and placed upgrade routing remains supported. External capabilities and live verification remain. | Fill/drain both directions; exact limits, filters, incompatible fluid, XP boundary and restart; stage an empty bottle while the tank holds lava, then replace the lava with water and verify one fill; unblock both result slots after a saved exchange and verify unchanged fluid and exact container counts. |
| tank_upgrade, pump_upgrade, advanced_pump_upgrade, xp_pump_upgrade, battery_upgrade | Persistent tanks, transactional multi-tank bucket input, bounded XP exchange, native Mending proposals committed with the exact equipment and XP debit, and battery processing that preserves the individual transfer limits between closed-bag ticks. Startup config `config/sophisticated-backpacks/battery.json` accepts `{"maxInputOutput":20}` (1–1000 FE per row per tick before stack scaling; Core BatteryUpgradeConfig.java:17–19, BatteryUpgradeWrapper.java:100–104, BatteryUpgradeItem.java:80–82). The configured limit also applies to stationary energy transfers. Nested and placed upgrade routing remains supported. Configurable battery capacity and stack multiplier ratio, external capabilities and live verification remain. | Fill/drain both directions; exact default and configured limits, filters, incompatible fluid, XP boundary and restart. |
| tank_upgrade, pump_upgrade, advanced_pump_upgrade, xp_pump_upgrade, battery_upgrade | Persistent tanks, transactional multi-tank bucket input, bounded XP exchange, native Mending proposals committed with the exact equipment and XP debit, and battery processing that preserves the individual transfer limits between closed-bag ticks. Startup config `config/sophisticated-backpacks/battery.json` accepts `{"maxInputOutput":20}` (1–1000 FE per row per tick before stack scaling; Core BatteryUpgradeConfig.java:17–19, BatteryUpgradeWrapper.java:100–104, BatteryUpgradeItem.java:80–82). The configured limit also applies to stationary energy transfers. Nested and placed upgrade routing remains supported. Battery capacity uses the startup energyPerSlotRow setting (10,000 FE by default, range 500–50,000) for processing, menu display, stationary capability and admission/downgrade checks (Core BatteryUpgradeConfig.java:12–13; BatteryUpgradeItem.java:59–77,84–85). Configurable stack multiplier ratio, external capabilities and live verification remain. | Fill/drain both directions; exact default and configured limits, filters, incompatible fluid, XP boundary and restart. |
| tank_upgrade, pump_upgrade, advanced_pump_upgrade, xp_pump_upgrade, battery_upgrade | Persistent tanks, transactional multi-tank bucket input, bounded XP exchange, native Mending proposals committed with the exact equipment and XP debit, and battery processing that preserves the individual transfer limits between closed-bag ticks. Startup config `config/sophisticated-backpacks/battery.json` accepts `{"maxInputOutput":20}` (1–1000 FE per row per tick before stack scaling; Core BatteryUpgradeConfig.java:17–19, BatteryUpgradeWrapper.java:100–104, BatteryUpgradeItem.java:80–82). The configured limit also applies to stationary energy transfers. Nested and placed upgrade routing remains supported. Battery capacity uses the startup energyPerSlotRow setting (10,000 FE by default, range 500–50,000) for processing, menu display, stationary capability and admission/downgrade checks (Core BatteryUpgradeConfig.java:12–13; BatteryUpgradeItem.java:59–77,84–85). Battery startup config also accepts `{"stackMultiplierRatio":1.0}` (0–5), applying `1 + ratio * (stack multiplier - 1)` to capacity and transfer rate, including candidate capacity checks; negative results clamp to zero for unsigned energy storage (Core BatteryUpgradeConfig.java:14–16; BatteryUpgradeItem.java:74–85; BatteryUpgradeWrapper.java:100–104). External capabilities and live verification remain. | Fill/drain both directions; exact default and configured limits, filters, incompatible fluid, XP boundary and restart. |
| jukebox_upgrade, advanced_jukebox_upgrade | Record selection, playlist and native playback lifecycle with carried/nested anchors; a verified owner can retire stale playback from another dimension. Lost or stale playback clears the active track without discarding the pending playlist or previous-track history; explicit stop clears both (Core JukeboxUpgradeWrapper.java:182–192,198–213,235–241). Placed and linked playback still require appropriate host anchors. | Insert/play/stop, switch tracks, lose the playback session and resume the pending queue with previous-track history intact, move between worn/placed states, logout and restart. |
| everlasting_upgrade | Native pre-loss veto protects identified bags from damage, age expiry and void removal. Dropped bags rise in water, lava or below the vanilla dimension floor, hover after leaving liquid, extinguish fire and emit happy-villager particles. The rise-to-hover transition now requires confirmed dry contact; a failed host fluid query cannot permanently stop the ascent (Backpacks EverlastingBackpackItemEntity.java:21–45,49–50). Uses the live dimension floor, resolves linked carriers through their canonical storage, and excludes verified placed everlasting backpacks from explosion destruction. Blast propagation resistance, mob-caused destruction, explosion knockback immunity and runtime verification remain. | Compare normal and everlasting dropped bags through expiration, damage and restart; verify rise, hover and a temporarily unavailable fluid query. |
| jukebox_upgrade, advanced_jukebox_upgrade | Record selection, playlist and native playback lifecycle with carried/nested anchors; a verified owner can retire stale playback from another dimension. Lost or stale playback clears the active track without discarding the pending playlist or previous-track history; explicit stop clears both (Core JukeboxUpgradeWrapper.java:182–192,198–213,235–241). Editing an occupied active disc slot preserves playback when the resolved song and duration are unchanged (Core JukeboxUpgradeWrapper.java:54–65); a changed or removed song retires native playback without resetting the remaining queue/history, and removing a disc prunes its slot from both lists (219–233). Placed and linked playback still require appropriate host anchors. | Insert/play/stop, switch tracks, change an active disc's metadata without interrupting the same song or queue, remove the active disc and resume the pending queue with previous-track history intact, lose the playback session, move between worn/placed states, logout and restart. |
| everlasting_upgrade | Native pre-loss veto protects identified bags from damage, age expiry and void removal; buoyancy uses the live dimension floor, and verified placed carriers are excluded from explosion destruction. Linked carriers resolve their canonical upgrade. Blast propagation, explosion knockback and runtime verification remain. | Compare normal and everlasting dropped bags through expiration, damage and restart. |
| inception_upgrade | One-level nesting, navigation and removal guards; persisted inventory order (also editable on verified placed carriers) and independent server switches; nested pickup/refill, feeding, alchemy, fluid pumps, XP, tank/battery processing. Nested fluid handlers follow the contained-upgrade switch. External aggregate energy capability requires a world-aware transactional provider. | Existing inception/nested-view scenarios; nested pickup/refill only when permitted, no self/cycle or duplicate carriers. |
| Settings and permissions | backpacks-filter-settings: main, per-upgrade, memory, no-sort, sorting, item display and player defaults; persist exact identity and reject stale edits. Count sorting groups stacks by effective item and component identity (including damage), even when serialized component patches differ, before filling memory and ordinary slots (Core ItemStackKey.java:39–60; InventorySorter.java:31–34,103–110). | Configure each control, extract/reinstall upgrade, switch bag and restart; unrelated bags untouched. Count sort combines equivalent default-component patches, preserves distinct component variants and item IDs, and retains exact counts. |
| Linked storage | Partial: one canonical saved inventory, separate non-reused group/endpoint identities, possession-based access, primary/secondary roles, first-slot Ender Linker management, secondary detach and stale page rejection. Physical player-slot/block mutations and lost-carrier recovery await the durable-transfer adapter. | Link endpoints, concurrent open/change, unlink, restart and verify group ownership/counts; coordinator live verification required. |
| Block form and automation | Survival sneak-placement, storage pages, empty-hand pickup and protected break use the journal-backed carrier ledger and preserve the exact carrier components, inventory and installed upgrades across reloads. Break compares the exact cell, removes only the placement ledger entry, restores air or source water, and queues one carrier through the durable output journal. Admin infinity break fails closed: the protected break hook needs actor/permission and drop-policy context for Java's admin-only break message, creative no-drop and natural destruction behavior. Pickup checks the clicked cell and selected empty hand, gates admin infinity with a status message, and applies the five-tick cooldown and wool break sound after commit. Host support is needed for the Java right-click interception with an occupied offhand (native sneak-use skips block callbacks whenever either hand is occupied), refreshing an existing cooldown unconditionally, and stopping placed record audio. Creative cloning, linked placed menus, upgrade controls, rotation and hopper access remain incomplete. General replaceable-cell placement and atomic obstruction validation need host support. | Unit tests cover placement, reload, pickup, all six break tiers, water restoration, stale preimages and infinity permission fallback without losing storage or upgrades; live placement and crash recovery remain unverified. |
| Loot and entity backpacks | All nine release chest injections use native exclusive weighted rolls, including empty outcomes, and fresh carriers without copied identities. `config/sophisticated-backpacks/loot.json` supports `{"chestLootEnabled":false}` (default true; reread after datapack reload). Mob equipment, generated contents and drop ownership remain blocked on durable-transfer and native spawn/equipment integration. | Deterministic configured loot fixture, tagged entity drop with contents, no duplicate identity; coordinator live verification pending. |
| Dyeing and presentation | Native variable-grid dye recipes for all six tiers use the registered finisher to preserve the carrier and blend independent body/trim colors. The portable custom-data component uses Sophisticated Core's color keys; legacy Backpacks keys migrate on recoloring. Worn/placed model colors and client display controls remain. | Dye with multiple inputs, preserve identity/components, verify two colors survive upgrades and restart. |

XP pump exchange considers later installed pumps when an earlier pump is off,
already at its target or unable to transfer. Manual controls still address the
selected upgrade slot (Core XpPumpUpgradeWrapper.java:48–67,132–146,180–196).
Each successful automatic XP exchange is committed separately; later pumps
use the updated player balance and tank contents in slot order, including
eligible Inception upgrades (Core XpPumpUpgradeWrapper.java:48–67,132–146).
Failed guarded commits stop the exchange pass. Each enabled Mending pump
also gets one repair attempt with refreshed equipment and tank state, including
eligible Inception upgrades; failed guarded commits stop the repair pass
(Core XpPumpUpgradeWrapper.java:48–67,70–98). Each pump now exchanges and
repairs before the next pump for the same player, so later pumps see the
repaired equipment and remaining XP fluid. Live verification remains.

Advanced pump filter slots are configurable at startup through
`config/sophisticated-backpacks/pump.json` (`{"filterSlots":20}`, default 4,
range 1–20). The configured slots govern the menu, cursor edits and fluid
matching; legacy four-slot state is resized on decode. Reducing the count
disables excess filters, which are discarded on the next settings save
(Core PumpUpgradeConfig.java:12, PumpUpgradeWrapper.java:54–57).

Tool swapper mining retains the previous target when a suitable held tool
clicks a zero-hardness block, so returning to the previous block does not
trigger another tool search (Backpacks ToolSwapperUpgradeWrapper.java:100–110).
An unsuitable held tool still updates the remembered target before searching.

Automatic item insertion fills existing partial stacks, then matching empty
memory slots, then ordinary empty slots (Core InventoryHandler.java:338–400).
This preserves remembered placement even when slot-overflow voiding consumes
the remaining items after the first stack (Core VoidUpgradeWrapper.java:63–69).

Advanced refill block-pick pulls up to one native stack across the ordered
Inception inventories, including matching infinity seeds without consuming
them. The displaced hotbar stack may be stashed across the same inventories;
if that fails, partial stashes are discarded before trying player inventory.
Both the extraction and displacement commit together (Backpacks
RefillUpgradeWrapper.java:162–188; InceptionInventoryHandler.java:45–63,
108–133). Live verification remains.

Carried jukebox keep-alive admission follows Backpacks
`BackpackItem.inventoryTick` (352–354): when the worn-only option is
enabled, equipment slots and the selected main hand tick, ordinary
inventory does not. The vanilla 26.3 Inventory and EntityEquipment
bytecode confirms those slot arguments. Manual playback controls are
unaffected. Sessions refresh after more than five elapsed ticks and
expire after more than ten without a refresh; the source batches expiry
in a world-wide ten-tick sweep, while this port expires per session.
Invalid physical custody still retires playback immediately.
Live audio timing and placed/linked playback remain unverified.

Advanced jukebox disc capacity is configurable at startup via
`config/sophisticated-backpacks/jukebox.json` (`{"size":16}`, default 12,
range 1–16; Core JukeboxUpgradeConfig.java:11; Backpacks Config.java:196).
Reducing the size retains occupied legacy slots until emptied. Advanced
playback controls remain available even at size one. The same config accepts
`slotsInRow` (default 4, range 1–6; Core JukeboxUpgradeConfig.java:12,
JukeboxUpgradeTab.java:87–88); disc display, insertion, shift-click and
saved-slot comparisons share the configured layout. Narrow layouts widen
only as needed to fit the stock menu's five disc rows without hiding discs
or overlapping controls. Verify a nondefault width and access to every disc
after reducing width or size. Exact taller upstream layouts, placed/linked
playback and live verification remain.

Feeding upgrades can use food from an eligible Inception child with either
infinity upgrade without consuming the saved seed (Core
FeedingUpgradeWrapper.java:81–99, InfinityInventoryPart.java:94–108;
Backpacks InceptionInventoryHandler.java:74–77,101–104). Native food effects,
remainders and live verification remain.

Deposit, restock, compacting and void upgrades (both tiers) accept startup
filter capacity in their respective `deposit.json`, `restock.json`,
`compacting.json` and `void.json` files in the mod config directory.
`filterSlots` defaults to 9 and `advancedFilterSlots` to 16 (both 1–20;
Backpacks Config.java:165–168,179–182; Core FilteredUpgradeConfigBase.java:11).
Matching and menu controls share the configured capacity; reducing it
deactivates excess ghost templates and discards them on the next settings save.
These files also accept `slotsInRow` and `advancedSlotsInRow` (3/4 by
default, both 1–6), as do pickup, filter, feeding and magnet settings.
The stock five-row screen widens narrow layouts only as needed to show all
configured templates (Core FilteredUpgradeConfigBase.java:12).

Refill and advanced refill accept `refill.json` filter capacities (6/12 by
default, both 1–20); every active template retains its target selection and
has a distinct stock-menu target control even at 20 slots. Advanced tool
swapping accepts `tool_swapper.json` with `filterSlots` (default 8, 1–20);
shrinking its filters preserves weapon and mining mode settings. These use the
release defaults in Backpacks Config.java:177–178,191 and Core
FilteredUpgradeConfigBase.java:11. The void config also accepts independent
`voidAlwaysEnabled` and `advancedVoidAlwaysEnabled` booleans (default true).
When disabled, saved Always mode is treated as Slot Overflow and menu
cycling excludes Always (Core VoidUpgradeConfig.java:12–14,
VoidUpgradeWrapper.java:134–160).
Refill uses the same row settings; advanced refill lays target controls
beside templates, limiting each half to four columns. Advanced tool swapper
accepts `slotsInRow` (default 4, range 1–6). Exact taller Java layouts are
outside the stock menu's geometry.

Both compacting tiers share additional shape configuration in compacting.json:
`additionalCompactingShapes` (default ["111/101/111"]) and
`additionalCompactingShapeOverrides` (default [], entries "namespace:item=shape").
Full 3x3 (advanced only) and 2x2 definitions take priority; item-specific
shapes precede general shapes. Configured shapes must fit the upgrade grid
and have an exact inverse count, even when non-reversible vanilla compaction
is enabled (Core CompactingUpgradeConfig.java:54–71,120–135;
CompactingUpgradeWrapper.java:155–168).

Automatic cooking variants accept separate input and fuel capacities
(`inputFilterSlots`/ `fuelFilterSlots`, defaults 8/4, range 1–20)
and row widths (`inputFilterSlotsInRow`/ `fuelFilterSlotsInRow`, defaults
4/4, range 1–6) within each existing variant entry in cooking.json
(Core AutoCookingUpgradeConfig.java:13–16). Stored active templates and
matching policies survive resizing; every configured template is available
in the stock menu, with input and fuel groups distinguished by their empty
markers. Crowded layouts widen or use a dense arrangement to avoid covering
the three cooking slots and the bottom control row.

Alchemy and advanced alchemy accept alchemy.json with `filterSlots`
(default 4) and `advancedFilterSlots` (default 8), each in 1–20
(Backpacks Config.java:197–198; Core AlchemyUpgradeConfig.java:10).
Both tiers now select only configured potion filters and their per-filter
conditions, replacing the basic tier's automatic unfiltered selection.
The stock menu pages eight filters at a time, retaining separate condition
and health threshold controls and the advanced matching options. Capacity
changes preserve the active prefix of potion templates and rules. Native
finish-use effects, nonstandard consumables and splash potions remain
dependent on host support.

Unlinked placed carriers now expose the upgrade inventory, filter menus,
cooking tabs, memory and no-sort settings, and the dedicated crafting,
stonecutting, smithing and anvil pages. The placed cell incarnation is
rechecked under the store lock before edits and deferred recipe actions.
Cursor acceptance follows the actual rendered ghost controls, including
later alchemy pages and configured cooking rows. Count sorting uses the
installed stack capacity (Core InventorySorter.java:172–190), with native
item capacity queried on a single-item template. Other placed upgrade
tabs and live verification remain. Placed tank, battery, fluid pump and XP
pump menus now use the live placed-cell checks, including cursor transfers,
manual XP exchange and pump settings. Closed placed processing skips the
specific open tank or battery so it is not ticked twice. Tank cursor transfers
use the existing player-cursor/archive journal; live cell admission is checked
before that transaction, rather than included in its durable preimage.

Sort mode is saved with backpack settings (including linked canonical
storage), selectable in the no-sort settings page. Count and tag sorting
use the release comparators (Core InventorySorter.java:21–74); tag sorting
queries actual host item-tag memberships and rejects the operation if they
are unavailable. Name and mod sorting use literal custom/item names when
present and registry paths otherwise, pending native localized hover-name
resolution. Existing records default to the previous count sort.

Carried linked endpoints now run archive-only automatic compaction, void,
cooking, tank and battery processing on canonical storage while the group
has no open menu. Multiple carried endpoints share one processing pass per
tick. Linked tank and battery tabs operate on canonical storage, including
native cursor exchanges and ticking gauges. These live tabs admit one endpoint
at a time and retire closed sessions; other automatic menus, player-dependent
linked upgrades and physical placement of linked carriers remain unsupported.

Tier expansion across the nine-to-twelve-column boundary now fits captured
mob rectangles and item stacks together before changing the saved inventory.
Occupied memory/no-sort slots stay fixed; fallback compaction prioritizes
fixed slots and larger mob rectangles, then fills gaps with ordinary stacks
(Core InventoryLayoutFitter.java; Backpacks MobCatcherStorage.java:87–119).
The archive growth still occurs when a verified upgraded carrier is opened
or placed, rather than in the pure crafting preview.

Crafting and stonecutting refill extract from the upgrade's own raw
inventory, including when its backpack is nested. Inception's combined
processing inventory is not used by these two Java wrappers (Core
CraftingUpgradeWrapper.java:66–80, BlockConverterUpgradeWrapper.java:86–90;
Backpacks BackpackWrapper.java:210–230). Nested recipe menus preserve
the parent-slot context. Matching infinity seeds refill without changing
their saved contents. Storage-bound products and remainders can populate
empty infinity slots only when the acting player has the appropriate
permission; occupied seeds never accept additions. A full destination
rejects the entire recipe (Core InfinityInventoryPart.java:47–108).
Carried linked endpoints expose the same four dedicated recipe menus and
operate on the group's canonical upgrade and storage records, while retaining
the physical endpoint's tier. Input changes compare the displayed upgrade
preimage and group generation; detached endpoints cannot mutate the former
group. Automatic linked cooking and processing, native result-to-cursor
routing and live verification remain.

Pump transfers into installed tanks honor enabled fluid void upgrades for
canonical water/lava bucket templates. Always discards the input; Slot
Overflow tries the first matching tank (or first empty tank); Storage
Overflow tries every compatible tank before discarding the remainder
(Backpacks BackpackFluidHandler.java:60–119). Pump input routes share this
policy for carried buckets, world sources, adjacent bags and sided block
handlers. Custom item-fluid capability lookup, separate fluid ghost
resources with components, and external crash-atomic fluid exchanges
remain host-dependent. Opaque exclusion templates fail closed for fluid
voiding.

Backpack opening, capture and five upgrade-toggle actions use the SDK's
shared action dispatcher. Toggle keys are rebindable and default to unbound
because the current action API cannot express Alt+Z/Alt+X. Supported filter
upgrades toggle on the first carried backpack (canonical storage for linked
endpoints); active menus reject toggles to avoid stale preimages. GUI hover,
targeted inventory interaction and manual tool swapping remain.

Runtime evidence: the existing eight scenarios plus upgrade-recipes are
coordinator-run; the prior tier scenario failed and the merged namespace
repair has not yet been exercised on a live server. The acceptance cases above
are requirements, not completed scenarios. Do not mark #204 complete on unit
tests or item registrations alone.

Additional release-parity corrections: placed magnets retain their own
10/40-tick deadlines, including the idle 40-tick deadline when both pickup
toggles are off (Core MagnetUpgradeWrapper.java:79–114, 173–194). They no
longer depend on the carried scan phase; dead item entities are rejected.
Deposit rejection recovery compares against the exact archive produced by
the debit rather than rebasing the refund onto an unrelated newer archive.
If that comparison fails, the rejected remainder uses the existing player
return path; crash-atomic external container transactions are still absent.
Carried automatic processing uses the same equipment-slot admission as
jukebox keep-alives (Backpacks BackpackItem.java:352). Closed carried and
placed Inception processing skips children with foreign carriers or active
views. A sole linked endpoint viewing native-sized storage can continue
cooking through its existing managed projection; competing linked views
still defer processing, with exclusivity checked again at commit.
Linked placement, non-native linked open processing and full external
capability parity remain unsupported. These changes require live verification.

Cooking output slots now compare the effective item and components (including
damage), preserving the existing destination patch when growing an equivalent
stack. Distinct resources still block cooking without consuming fuel or input
(Core CookingLogic.java:205–210, 319–335).

Closed carried and placed automatic cooking uses the validated Inception
inventory order for ingredient and fuel extraction, cooked output and spent
fuel insertion. Child I/O filters apply in the corresponding direction; the
owner's raw inventory bypasses those filters. Transfers use native stack
limits, memory, overflow voiding and insertion compaction scheduling, and
publish the affected bags together with the cooking state (Core
AutoCookingUpgradeWrapper.java:88–209; Backpacks
InceptionInventoryHandler.java:45–54,108–119). Child-installed cooking uses
its own storage. Cooking XP follows the Inception fluid-handler order when
contained upgrades are enabled, independently of the inventory-routing switch.
Tank rejection and partial capacity leave unaccepted XP in the cooking upgrade
(Core AutoCookingUpgradeWrapper.java:115–133; Backpacks
InceptionUpgradeWrapper.java:78–85). Open root and nested storage/cooking
views use the root's validated members and publish the displayed bag's
projection with the archive update. Conflicting views and stale archive or
projection preimages reject the update. Conversion menus use the existing
guarded archive update and reopen path; other specialized pages retain local
processing. Live verification and journaled player-XP custody remain
outstanding.

Item display settings: carried and placed settings menus now persist a single selected storage slot, 45-degree rotation, depth (-16 to 16), and selection color across reloads (Core ItemDisplaySettingsCategory.java:191-263; Backpacks BackpackSettingsHandler.java:24-29). Rendering the selected item and native localized hover-name sorting still require host/client support.

Tier completion: the verified primary held result grows its archive on the next carried processing tick, even when not worn; the inventory and archive are compared together. Exact crafting-result take timing and rejection of secondary linked recipe inputs still require native recipe lifecycle support. Placement now considers clicked air/source water, checks collision clearance on both admission and deferred execution, and plays its sound only after the journal succeeds. Creative cloning and other replaceable block types remain unsupported.
