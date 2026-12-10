# Quark 4.1-489 native port

The release reference is Quark `4.1-489` (Minecraft 1.21.1, NeoForge), published November 25,
2026, with Zeta `1.1-41`. The issue originally named `4.1-488`; the release check found the
newer version before implementation. Quark source: `d1ac16463f1d4fe642e42c99599409d7f6f16794`;
Zeta source: `569c38ef788f27b5b26e224eb35f8e59fdc7ee13`. The release jar's SHA-1 is
`c23224423393312f5feaa25e8cd869fbb44b2f77` (Modrinth version `PVhkl2hW`).

## Bottled Cloud (validated integration candidate)

`BottledCloudModule` collects a cloud on ordinary glass-bottle use when the
player's foot Y is strictly between 191 and 196. The release debits one bottle
in survival and creative and inserts one cloud or drops the overflow.
`config/quark/bottled-cloud.json` accepts `enabled`, `cloudLevelBottom` and
`cloudLevelTop`. The module gate also controls the original Cloud Storage
advancement. Acquisition uses the ordinary native item-use platform.
The `quark:cloud` block has no collision, a full selection
outline, zero hardness, powder-snow sounds, and blocks pistons. Creative
pick-block returns a bottled cloud. The physical scenario verifies piston
immovability against a powered stone control and bare-hand breaking without
drops or inventory changes. The corresponding real-client physical scenario
covers collision, hidden static geometry, pick-block and survival breaking.
Its block
entity decrements the saved `liveTime` field from 200 to zero on active
simulation ticks, then removes itself without drops on the next tick. The
lifetime scenario checks freezing, expiry and restart. The unload scenario
checks that a distant cloud retains its remaining lifetime while its chunk is
unloaded, then resumes and expires without a drop when loaded again.
Glass-bottle recollection scans from the selected hotbar slot through
the inventory, including the offhand, even in creative. The native callback
journals the exact cell and inventory edits together, with a durable output
drop when the inventory is full. The recollection scenario covers both hands,
inventory order, stale clicks, creative, full inventory and restart.
Bottled-cloud placement traces block outlines and fluid shapes
at the player's entity interaction range, uses the adjacent air cell for
a hit or the endpoint for a miss, and journals the exact physical hand,
returned bottle or overflow, and new cloud entity. Creative keeps the item.
The placement scenario covers the miss, solid face, fluid, offhand,
creative and world-height refusal. Placement and recollection
require the staged exact-cell settlement platform candidate
(`multi_entity_cas` v4), including the complete new cloud entity NBT.
The staged replacement path uses the read-only native state selection
candidate (`moddedmc:block_replacement_selection` v1): it selects using
the real player's face-adjacent placement context, checks survival at
the original cloud, shrinks the block item in survival, and scans bottles
starting at slot zero. The existing engine accepts barrel/shulker entity
images; engine candidate `e57cd2aaf` extends replay to exact default images
for other native entities, with no arbitrary component transfer. The
replacement scenario additionally checks new chest/furnace entities and
normal inventory writes across a restart. It checks native facing,
unsupported placement, a default native entity, both hands, creative,
no bottle, overflow and restart. The real-client interaction scenario
checks the crosshair, placement/recollection/replacement and placement sound.
The timed block-model presentation renders the released six-quad cloud model
with lifetime-dependent scale, oscillation, full-bright cloud tint and directional
shading. The client emits tinted cloud particles and falling-water particles
in rain; the carrier remains selectable without collision or a second static model.

Integration evidence on engine `04da0e1ad` (combining mmc-engine #179 and #180),
server SHA-256 `1AA558450B25E1A4BB8DD77D6E5205C27DC178888F0087FD6E025CF12C26747C`,
Quark archive SHA-256 `E8B8A12A31E0AF0B44566EC20BEDF807D862BD2284D445E7D0506D993BA44412`:
66 Quark unit tests passed and strict Clippy passed. All sixteen headless
scenarios (acquisition, custom band, disabled, lifetime, placement, recollection,
replacement, physical, placement crash, replacement crash, contended recollection,
modded replacement, acquisition crash, use rules, recollection crash, unload)
passed. The four crash scenarios terminate the process before and after the
durable transfer commit and twice before journal retirement. Recovered placement
keeps the marked offhand stack with one debit, the complete cloud lifetime,
and exactly one overflow glass bottle; expiry creates no second drop. Recovered
replacement preserves both input stack counts before commit and exactly one
debit from each afterward, one chest entity and one overflow cloud. A normal
chest inventory write persists across another restart. Two connected survival
players clicking the same cloud leave exactly one cloud and one glass bottle in
different inventories, with no drop or cell remaining across restart.
Modded replacement exercises Quark thatch and an Ashen Log selected on its west
face; both replace the original cloud, leave the neighboring cell empty, debit
exactly one block and bottle per interaction, and persist the log's X axis.
The acquisition fixture verifies exact server-side boundary
heights with manual bot physics and fences each rejected use on the same connection.
The acquisition crash scenario recovers a full-inventory offhand exchange:
before commit both marked bottles remain and no cloud drops; after commit and
two interrupted recoveries, one marked bottle and all 2304 cobblestone remain,
with exactly one dropped bottled cloud. Another restart preserves the same
inventory and single output entity.
The recollection crash scenario verifies the distinct cell-to-air settlement:
the offhand sends the click, but the marked slot-five bottle is the first
eligible input. Recovery retains that stack's marker with one debit, leaves
all three marked offhand bottles and 2240 cobblestone intact, removes the
cloud, and produces exactly one overflow cloud. Retrying the stale click
and restarting again cannot create another output or debit another bottle.
The use-rules scenario verifies ordinary water-bottle collection outside the
altitude band, cloud collection instead of water within the band, and rejection
of a second placement at a different cell during the ten-tick cooldown. After
eleven ticks the same second placement succeeds and both glass bottles remain.
The unload scenario verifies 200 initial saved ticks, 180 after twenty active
ticks, and 180 after a nearby control expires through 201 ticks while the
distant chunk is unloaded. The original cloud then expires without drops.
The three real Java 26.3
client scenarios passed using the existing verified ZIP transport: interaction
76/76, weather/lifetime 31/31 and acquisition 36/36. Screenshots and client
observations confirm the released texture, shrink, full selection outline,
particles, saved lifetime, placement sound and disappearance on recollection,
replacement or expiry. The diagnostic client temporarily omitted the hashed-assets
capability; normal negotiation was restored and the companion build and 201
unit tests passed. Cold hashed-asset joins regress independently of Quark
(#3067); acceptance with normal negotiation (including the new physical client
scenario) and integration into main remain pending. The opt-in engine item-use
hook merged in mmc-engine #179; the default-image replay admission change
in #180 and the host platform remain pending.

## Compressed blocks

The first stage follows `CompressedBlocksModule`, Zeta's `ZetaBlock`, `ZetaFlammableBlock`,
`ZetaPillarBlock` and `ZetaFlammablePillarBlock`. All 19 released block items are registered:
charcoal, four pillars (sugar cane, cactus, chorus fruit and stick), six fruit/vegetable crates,
five sacks, blaze lantern, bonded leather and bonded rabbit hide. Their 27 block states include
the three clicked-face axes for each pillar. Hardness, resistance, map color, tool requirement,
sound and model orientation are derived from the release. All 37 recipes, 19 loot tables and four
vanilla mining tag files are copied byte-for-byte from the verified release jar, including
NeoForge's default-enabled recipe flags. The native port currently uses the default enabled
module settings; Zeta's configurable flags are not yet implemented.

The stage is scenario-verified for actual charcoal compression/uncompression, survival placement,
charcoal loot and mining tag, all three stick axes, and restart. The native interfaces added by
#279 also restore fuel (16,000/24,000/900 ticks), Zeta's wood and wool fire spread and burn odds,
lava ignition, infinite burning, all ten guaranteed compostables, and light emission 14 for
glowberry sacks and 15 for blaze lanterns. The optional `config/quark/compressed-blocks.json`
accepts `burnsForever`, `charcoalBlockFuelTime`, `blazeLanternFuelTime` and `stickBlockFuelTime`;
omitted keys retain release defaults, zero disables fuel, and the engine limits fuel times to
65,535 ticks. Invalid configurations log an error and use release defaults. Per-block module
flags, larger fuel times and real-client visual/sound checks are outstanding.

`quark-compressed-properties.txt` passed on engine tree `c2093b1b8cd1f7de9e12fff8cdc43c185127df62`
with all three furnace durations, ten positive and two negative hopper compost checks, enclosed
light measurements, fire persistence, stick combustion, positive/negative lava ignition and
restart. SHA-256: MMC `742242BED9CAB68D96FAFD806A6F1D7C3BEAEAC369F6C14DF87B3B8728BBEB26`,
scenario `836A4A9292271F8E058CB1F6E4E8E77509202DEC38748BBFC8D839E64AED1851`, log
`FE513F8D3D6873FE86B8DE182FFE6E1F91BDA13A981EAC4D9B7C108CCDF56468`.
`quark-compressed-properties-config.txt` passed with 1,200-tick charcoal, the unchanged
24,000-tick blaze fuel, disabled stick fuel (item retained), and fire extinguishing on both
configured blocks while remaining on vanilla netherrack. Scenario SHA-256
`121E39D94185FA74B8A365CCDF39E7AD7AC370C5771DFA1638786CC2C099C8B1`, log
`BB05D1BC9E0B9F1BB70AE5F1FF4E7E06AEFCB3B0599EFD87482A0B0F72C6FDFD`.

## Vertical planks

`VerticalPlanksModule` registers the eleven vanilla wood families in Zeta 1.1-41's
`VanillaWoods.ALL`, with their matching vanilla plank materials, original models, 22 crafting
recipes and eleven loot tables. The original plank and non-flammable wood block/item tags are
included. Zeta's copied plank material supplies spread/burn odds of 5/20 and lava ignition for
the nine overworld plank families; their plank item tag grants 300 ticks of furnace fuel. Crimson
and warped planks are non-flammable and excluded from fuel. These properties are registered through
the host's fire and block-item-default interfaces (issue #279). The separate runtime command-tag
fix is tracked in #399.
Ancient, azalea and blossom vertical planks depend on the three Quark woodsets, which remain
unimplemented, as do the other modules. Manual visual and sound checks are pending.

`quark-vertical-planks-properties.txt` passed on integrated Pumpkin `501a750b0`: all nine
overworld fuels measured 300 ticks, both Nether fuels were retained with zero burn duration,
oak ignited beside lava while crimson/warped did not, and Nether blocks/fuel persisted across
restart. MMC SHA-256 `0315C9AC4264FFFDE40AFE4A18B21403608F57C4718F9469A26AE326B3F1704D`,
scenario `344AA57474205FFBB5326C3726F5FFDE6923125B5B2C2263567587D8B552808A`, log
`53B146D3ACB17D06801DCC10FBE034BBD73E7F685A9E1745D9468F2C8F94F444`.

Live verification on engine tree `75ec520113e42752804291a689e672a3fbc49011`, base
`4446da26604dc297a9170024213e49c933d0b65d`: `quark-vertical-planks.txt` passed crafting in both
directions, survival placement, plank/axe tags, loot and restart. The compressed-block scenario
also passed with the expanded package. The server loaded 59 recipes, 30 loot tables and eight
tag files. SHA-256: DLL `4E0B93E6AE92EB488A26E71FBD7CD67CD11E219E4B454CAE181C43B63A20981E`,
MMC `1ED41C5C86388AE0E18527DA85954E402BB84668E5E58BF33475C610C999D30F`, scenario
`4280DE4C9BC4DA9AA83CFD4B7800667E565BA46B50F887225EBA4B400A875311`, log
`E68917C4C48A45AAE13F44D9C351F955249F4D82A43726A126628840770BB32A`, compressed regression log
`5EC49CB187AFD677F7168BF9BF206C3240E68562FCB0F6140E948EE55D6E282B`.

## Utility recipes

The first `UtilityRecipesModule` slice copies 35 default-enabled recipes byte-for-byte from
4.1-489: bent bread/cookies/paper, nine vanilla chest boats and rafts, five coral dyes,
eleven miscellaneous crafting recipes (including dispenser, hopper, sticks and minecarts),
bone smelting and six raw-metal-block furnace/blast furnace recipes. Together the package
initially contained 94 recipe files. Later slices add the raw ore brick recipes and
the woodset chest boat and furnace minecart recipes. The four released
`quark:mixed_exclusion` definitions share the fallback crafting dispatcher with
slabs to blocks. Rings of eight tagged materials craft four chests from logs,
one chest from planks, or one furnace from stone crafting materials. Ordinary
recipes take precedence, including uniform variant chests. The release's
`variant_chests` and `logsToChests` gates control the four definitions; live
datapack reloads invalidate the cached definitions. Custom definitions with
component-bearing output stacks are not supported by this implementation.

Survival scenarios `quark-mixed-exclusion.txt`, `quark-mixed-exclusion-variants-disabled.txt`,
`quark-mixed-exclusion-logs-disabled.txt`, `quark-mixed-exclusion-reload.txt`
and the existing `quark-slabs-to-blocks.txt` passed with restart. They cover
exact ingredient consumption, incorrect tags, variant recipe precedence, config
gates, overridden output counts and both fallback serializers. The Java 26.3
`quark-mixed-exclusion.txt` client scenario passed 201/201 steps, including
four inspected crafting screenshots, output names/counts, taking the result,
reconnect and no render errors. MMC SHA-256
`212406881DFE65C5E97D702B0299134135F788F49DACCCFF860F0D37B2133C60`;
client report SHA-256
`3560973C963CCF87589FDC2280135B6A883199FDCAB55FE72FF12E8251E7882B`.

The 28 released recipe advancements for the registered utility recipes restore
automatic unlocks on the first player ticks. The survival scenario checks five
representative unlocks and crafts their results without console recipe grants.
The Java 26.3 scenario also passed 31 steps, including opening the vanilla
recipe book and confirming the representative advancements after restart.

The vanilla item rules use the host interface from #897. Torches and soul
torches burn for 400 ticks. Poisonous potatoes and rotten flesh compost with
chances of 85% and 30%. The 4.1-489 `effectiveDragonBreath` handler clears the
glass bottle crafting remainder when enabled. Set `compostableToxins`,
`effectiveDragonBreath` or `torchesBurn` to `false` in
`config/quark/utility-items.json` before startup to disable that rule. Omitted
options default to `true`.

The optional `config/quark/utility-recipes.json` controls the released recipe
groups and their unlock advancements. Each option defaults to `true`.
The recipe keys are `betterStoneToolCrafting`, `enableDispenser`,
`enableRepeater`, `enableMinecarts`, `enableChestBoats`, `logsToChests`,
`coralToDye`, `bentRecipes`, `boneMealUtility`, `charcoalToBlackDye`,
`easyHopper`, `easySticks` and `smeltRawOreBlocks`. Set `enabled` to
`false` to disable the recipe groups and the utility item rules at startup.

Release audit against the pinned 4.1-489 jar found 67 recipe files and 52
recipe advancements controlled by the 13 recipe flags. All 119 files are
present, semantically identical to the release and covered by the startup
gates. The complementary `quark-utility-gates-a.txt` and
`quark-utility-gates-b.txt` survival scenarios verify every ordinary recipe's
presence or absence and every advancement's automatic unlock or absence,
including after restart. The special mixed-log recipes have their own
survival scenarios above. `quark-utility-gates-module-off.txt` checks the
module-wide switch, with variant chest items still available.

`quark-utility-remaining-recipes.txt` passes all twelve remaining crafting
patterns (including the bowless dispenser, repeater, hopper, bamboo sticks,
bent cookies and paper, minecarts, charcoal dye and bamboo chest). The real
Java 26.3 scenario of the same name passed 455/455 steps, with all twelve
crafting screenshots inspected, exact ingredient consumption, and a
successful restart. The package used for these checks has SHA-256
`212406881DFE65C5E97D702B0299134135F788F49DACCCFF860F0D37B2133C60`;
the client report SHA-256 is
`35766824458697954AB14B1F6BFAD9CED5D2C9E117D0353CC05500E113C3089A`.

`quark-utility-all-cooking.txt` verifies all twelve raw block/brick
smelting and blasting recipes plus bone meal, including no premature output,
the exact result and consumption, and restart during cooking. It passed
again with the raw-metal module opt-out below on package SHA-256
`B4D9A47BB93545009971F4F6A57B52718C20A9D9F7701EAD064711A8ACF539A3`;
log SHA-256
`DDC200BDC34D56E78C733A078A8413EA3688FF2F6A8133B0B385905312D9FCC7`.

`quark-utility-material-variants.txt` passes the 29 remaining material
cases: all eight remaining vanilla chest vessels, both coral forms for
each of the five dyes (with brain coral fan covered by the earlier
scenario), and twelve remaining wood-specific log-to-chest recipes.
The scenario verifies exact consumption and the final chest output
across restart, using the same rebuilt package. Log SHA-256:
`3759AA784142ABFD4E87CE7EC276B8EAF019F6027D4D7B74AC91056977CCCA8A`.

The five dependent recipes and their five unlock advancements are copied from
4.1-489: direct ancient, azalea and blossom chest boats, and furnace minecarts
made with the blackstone or deepslate furnace. They require both the utility
option and the corresponding woodset or variant furnace module. The survival
scenarios craft all five without a recipe grant, verify ingredient consumption,
check both configuration gates, and restart. The real Java client scenario
passed 229 steps, including all five crafting grids, exact outputs, and retained
items and unlocks after reconnecting. MMC SHA-256
`FBC3A93B3040569255FF0708FC22F51C6C3BB9D9C9CF03C879B3A658750F1F49`.

`quark-utility-items.txt` and `quark-utility-items-disabled.txt` passed against
engine `d5dc22ff5f3a`: survival furnace input, both 400-tick durations, manual
and hopper compost, the exact crafting remainder, restored behavior when
disabled, and saved furnace outputs and composter levels after restart.
MMC SHA-256 `CB60522B463D47F6377BDE26A30A3CC634A128F3E4622B8D3C468F18E1579C30`.

`quark-utility-recipes.txt` passed on base `b3770181f46ab3e19f5a4789d3bb2403c8f38984`,
engine tree `0ac7362375342fc4e32be64e96c58092f003bc25`: survival bent bread, 16 sticks from
two logs, dye from a coral fan, dispenser from bow/dropper, direct oak chest boat, three bone
meal from a bone, delayed ore-block cooking and furnace progress across restart. SHA-256:
DLL `EECA02EFCC54341786DB8A149597FC8D8F9F2B11C70B5CB0647AEF9760C3DB1B`, MMC
`0922C9416CC7EF69A8F54B0026C774ACAEE5356E7C682676691E55C5329FD119`, scenario
`33A1CFE62B2CF5D843598BB69E49ED7DF19B82E3FEECEC875EFC8179EE3D6773`, log
`F39405393DB7DC982B6FDFDFB1090A4439BCCB764C7B14EEC2EBA8BEA411D4C6`. Subsequent
survival coverage for the other recipes is recorded above.

Better stone tools adds the five released recipes and their five tick-triggered
recipe advancements. The source's stone material tag includes `#c:stones`,
`#c:cobblestones`, flint, sandstone, blackstone, calcite and the four released
Quark stones, excluding infested cobblestone via NeoForge `remove`. The tag
uses the exact release definition, including direct additions from datapacks
to the parent cobblestone tag (#1012).

Fresh `quark-better-stone-tools-01` passed on base `a575c3300`, engine tree
`c08190672687e9776cee14916177a7b7cb44bb38`: all five tools in survival,
limestone, calcite, jasper, flint, mossy cobblestone, shale and permafrost,
exact input consumption, infested cobblestone/dirt rejection with unchanged
inputs, vanilla cobblestone control and tool persistence after restart.
SHA-256: DLL `54319D0DA4BB7AFAD412CFE46415FB44079965C9CD4E5E66579E31CD39080A25`,
MMC `104D5A6D84CA01A539944D72F9255B469DF17F38226F800306DE1CD49157347A`,
scenario `76CAB726573CD24B266905797EAC15BF765B0CBC8F344C60EAC1A5A48C883A0A`,
log `A6901958EC65A242A546276834D307C0C893BDD3311E92F531D0E9D81D580F23`.

Vertical slab parity is pending the native placement/replacement, directional shape and water
behavior requested in #293.

## More stone variants: granite, diorite and andesite

The first `MoreStoneVariantsModule` slice registers the three vanilla polished-stone families:
bricks, chiseled bricks, pillars, slabs, stairs and walls (18 block items, 1,245 states).
The shape state spaces and model rotations follow the original blockstates, while native
slab/stair/wall behavior matches the vanilla classes inherited through Zeta. All three
families use the release's 1.5 hardness, 6 resistance, stone sound, correct-tool requirement
and source map colors. The 57 original recipes and 18 loot tables are included, with the
six vanilla slab/stair/wall tags; only trailing whitespace was removed from release recipes.
There are now 151 recipe files and 48 block items in the package.

`quark-stone-palette.txt` passed on base `85d7ca16e432dee63238f0733c42108387c9ab08`,
engine tree `c5a70018b91726e8028cee7584e8f6a30aadddc9`: four polished granite to four
bricks, three bricks to six slabs, two slabs to one chiseled brick, three-axis pillar
placement, waterlogged slab merging and double drops, mixed vanilla stair corners,
upside-down waterlogged stair placement, wall side-height updates, pane connections,
waterlogging, drops, visible stock-client wall carrier/display and restart. Representative
stonecutting recipes unlocked; the bot does not exercise stonecutter selection.
SHA-256: DLL `38D0BACBFBBD4DEF7792422D39FD65C77F7948A90F77DC5D07A46650D167CDA1`,
MMC `42A001C75E3245AACBEEAD7610C776CFA1AEAB02FF4AEC8F18FEB4F13C671BEE`, scenario
`D5A2087514F5B3EAA79F9AFB0796ADC36A1E876D0471839F2599939D902A0C7B`, log
`FECD86CEA82FD92C6CCC93C5FD09B4F3A80A04F003BB3964B6D5833CB70E60F0`.
The first run's wall assertion was invalid because an earlier pillar was adjacent;
the isolated setup in the passing run removes that pillar. New stone families,
vertical slabs, configuration flags and full-pack carrier coexistence
remain outstanding. Official-client models, sounds and stonecutter UI need manual checks.

## More stone variants: calcite and dripstone

The raw vanilla blocks gain slabs, stairs and walls; the polished blocks gain slabs and stairs;
both materials also gain complete brick families. The 24 new block items have 1,824 states,
66 original recipes and 24 loot tables. Raw and polished calcite use hardness/resistance
0.75/0.75, and raw and polished dripstone use 1.5/1.0, inherited from the corresponding vanilla
blocks. Bricks and pillars use the release's 1.5/6 strength and material-specific sounds.
Raw double slabs use the vanilla block models, rather than a nonexistent Quark raw-block model.
The cumulative package has 72 block items and 217 recipes.

`quark-calcite-dripstone.txt` passed on base `16ba03ef032d60c44c8c36246b6b14c90fdbcc85`,
engine tree `c5a70018b91726e8028cee7584e8f6a30aadddc9`: actual calcite polishing and brick
crafting, raw dripstone slabs, raw calcite double-slab placement and drops, polished dripstone
upside-down waterlogged stairs, raw dripstone wall connections and display, pillar axes and
restart. Representative stonecutting recipes unlocked; official-client stonecutter selection,
visuals, sounds and the remaining module configuration are pending.
SHA-256: DLL `20442ECE9B29F0A7875E656A7AFA8E10A979262C0F0B3336FFFF1EBD64AE0EEA`,
MMC `85B7F1257C9A6D9D750924482B401E1793E220C560F8E0B49DCB78579981EDDE`, scenario
`304B46604A7BAA709D164F6296923E7A3D0DCA8CE8F79EB0949CD99B457E7125`, log
`79322CC8F2A012094EE959FBF477A31772E378FAD35DC7D0855E049371F10231`.

## New stone types: limestone, jasper and shale

NewStoneTypesModule and MoreStoneVariantsModule supply thirteen block items per
material (raw, polished, bricks, chiseled, pillar and their released shape variants).
The 39 block items have 2,739 states, 99 release recipes and 39 loot tables, bringing
the cumulative port to 111 block items and 316 recipes. All three use stone sounds,
hardness 1.5, resistance 6, and their release map colors. Raw double slabs use the
native raw block models.

The fresh/restart scenario `quark-native-stones.txt` passed on base
`44bad486249002e81d182b85dcd60f581f2ef5e7`, engine tree
`c5a70018b91726e8028cee7584e8f6a30aadddc9`: actual limestone polishing and brick
crafting, jasper slab crafting, limestone slab merge and drops, wet upside-down
jasper stairs, mixed wall connections/display, shale pillar axes and persistence.
Journeyman masons can sell four raw limestone, jasper or shale for one emerald,
or buy sixteen polished blocks for one emerald. The six offers share the normal
career pool and allow sixteen uses each. Set `addNewStonesToMasonTrades` to false in
`config/quark/new-stone-types.json` to disable new offers. Existing offers persist.
The same file accepts `enabled`, `enableLimestone`, `enableJasper`, `enableShale`
and `enableMyalite` (all default to true); disabled families and their recipes,
tags and new mason offers are excluded. `config/quark/more-stone-variants.json`
accepts `enabled`, `enableBricks`, `enableChiseledBricks` and `enablePillar`.
Chiseled bricks require bricks, pillars are independent, and the module's
calcite/dripstone expansions stay enabled unless the module itself is disabled.
Native raw and polished stone families depend on New Stone Types instead.
Natural generation (#302) and Myalite's position-dependent tint (#304) remain open.
Vertical slabs depend on #293. Official-client rendering and
stonecutter UI remain pending.

SHA-256: DLL `DC6AAFEC29538DA1A5A95C27BE9DC03E6849E1A313DA1259BAEA37D895D92095`,
MMC `804A46042DCEC5B79BB0A39971F83377A94750E354FE5844100BB030777981D6`, scenario
`188B95220DDCD98E82F041CC3A98E10D8A1A8AD626291BE8D3CBB8F8437B6B75`, log
`57297AB7779D46584BB5BE2658F54C836AF5924BAF2D7B17DBEA7D6F67B7CC64`.

## Raw metal bricks

RawMetalBricksModule adds raw iron, gold and copper bricks, slabs, stairs and
walls (12 block items, 1,233 states, 30 release recipes, 12 loot tables).
Properties inherit the corresponding raw storage blocks: hardness 5, resistance
6, sounds and map color. Release conventional tool-tier requirements are
mapped to native Minecraft tags, including the wall variants. Crafting converts
four raw storage blocks to four brick blocks and a single brick block back into
nine raw ores. UtilityRecipesModule supplies the six raw brick furnace/blast
furnace recipes (1,800/900 ticks, release XP values).
Cumulative content is 123 block items and 346 recipe files.

Set `{"enabled":false}` in `config/quark/raw-metal-bricks.json` to disable
the three material families, including their vertical slabs. The startup
gate excludes all fifteen items, thirty-six dependent recipes and twenty-one
recipe advancements. The separate vanilla raw-block cooking recipes stay
available when the utility option is enabled. The disabled scenario
`quark-raw-metal-bricks-disabled.txt` and the original default raw-metal
scenario both passed with restarts on package SHA-256
`B4D9A47BB93545009971F4F6A57B52718C20A9D9F7701EAD064711A8ACF539A3`.
Disabled/default log hashes:
`030C50893023A988C1E36D84C78F2A2C9C4CB63D8064691E4A4F5035A5C03DBC` /
`646BA2C9545C8638A4ABC6C82E38ED36CC6E47438E4BA61C24609E2C55294DD8`.

Fresh/restart scenario `quark-raw-metal-bricks.txt` passed on base
`9fd5f2002a4e81243f08d23e816b8d2a77d8a2a6`, engine tree
`c5a70018b91726e8028cee7584e8f6a30aadddc9`. Tested survival crafting/reversal,
copper slab crafting and merging, double slab drops, wet upside-down gold stairs,
iron wall connections and display, tool-tier tag membership, shape persistence
and furnace/blast furnace progression across restart. Actual tool-speed/harvest
behavior, visual/sound parity, and stonecutter selection remain manual checks.
Vertical slabs remain dependent on #293.

SHA-256: DLL `B136EE7DBE5CFA82057A3860B3E844AB27FC385EF880453A42CC759BA3CF9661`,
MMC `A5733E289D1F7C0FDA72D1D8015AD85934F298BE46692675548C2461D950785A`, scenario
`831066A58409524389BF7FCE542CBA13EF97EB0014359B6533C3CD6A07C1C5EF`, log
`770FE68A16503756F32C3B778D00122B5D9284E4D4A8D5916EFCE2C95CAE0729`.

## Soul sandstone

SoulSandstoneModule and the dependent MoreBrickTypesModule family add 14 block
items (917 states), 28 release recipes and 14 loot tables. Raw, chiseled, cut
and smooth soul sandstone inherit the source's stone instrument, brown map
color and 0.8 hardness/resistance; the brick family instead inherits vanilla
sandstone's sand map color as specified by MoreBrickTypesModule. Raw and brick
families have slabs, stairs and walls; cut has slabs; smooth has slabs and stairs.
The cumulative package has 137 block items and 374 recipe files.

Fresh/restart scenario `quark-soul-sandstone.txt` passed on base
`3259c06219c9ad17c16165b7dc67966996635066`, engine tree
`c5a70018b91726e8028cee7584e8f6a30aadddc9`: actual soul sand crafting, cut,
chiseled and brick crafting, cut slab merging/drops, wet upside-down smooth
stairs, mixed brick walls and display, shape persistence and partial smelting
across restart. Stonecutting recipe unlocks passed; actual client stonecutter
UI, visuals, sound, mining speed, map color and XP remain manual checks.
Vertical slab behavior remains dependent on #293.

SHA-256: DLL `B09FA4D7CA3FC28DEE17FB2089F0A50C804B2A104AD66D7D812F0F7E4771FC91`,
MMC `942B4503D467B9DCD6E147CDD7C4F3B32F6D80A7A91601500B13A6BF6264503A`, scenario
`D2D71BBED386C13A7C7DF2B632E7FB761717BCCD87128496F94DC1FEF4C0023E`, log
`BA66A619448AA3092571AA8FBA31486E8DDDC915A17C4C7F24E61AA49CF97A1F`.

## More brick types

MoreBrickTypesModule adds the eight remaining vanilla-derived brick families:
blue nether, sandstone, red sandstone, cobblestone, mossy cobblestone,
blackstone, dirt and netherrack. This adds 32 block items, 3,288 states,
61 release recipes and 32 loot tables. The source's copied vanilla material
properties, sounds, map colors and tool requirements are registered; all
families have full blocks, slabs, stairs and walls. Cumulative content is
169 block items and 435 recipes.

Fresh/restart scenario `quark-more-bricks.txt` passed on base
`74453a9cb6dbd2810e24141bc308bd3052d81b8a`, engine tree
`c5a70018b91726e8028cee7584e8f6a30aadddc9`: survival cobblestone bricks,
dependent dirt bricks, mossy conversion, blue nether and red sandstone
crafting; stonecutting recipe unlocks; red sandstone slab merge/drops;
wet blackstone stairs; mixed dirt walls, display and restart.

The first scenario exposed host issue #317: native dirt walls match both
the intended shovel tag and the physical stone wall's inherited pickaxe
tag. Full dirt bricks match only the correct shovel tag. An independent
diagnostic confirmed the defect; the passing scenario retains the positive
shovel assertion and the full-block negative pickaxe assertion. Shape
mining-tool parity remains incomplete. Vertical slabs depend on #293;
real-client visual/sound, mining timing and stonecutter UI remain pending.

SHA-256: DLL `47DA36AE09EFBF50C06ACE746685EC728715BB79904792095CE13AD7D6F12499`,
MMC `DF222E692F1319E2431D8D2A5DA7C700B5390B4C3A93A2C642992BD536834DC7`, scenario
`F091FD3BC7D3A2B23D5A2E1C3E519F1CF322E616D1E8A0692EB1157860F0D4B6`, log
`428C8D20F0EAA8577D347A7704B87FF10BA40BF0219F7EA4A5CAF8AAC684E831`.

## Terracotta shingles

ShinglesModule copies the corresponding vanilla terracotta material for all
seventeen colors (including uncolored). The full blocks and horizontal slab
and stair variants add 51 block items, 1,479 states, 152 release recipes and
51 loot tables. Hardness 1.25, blast resistance 4.2, stone sound, map colors
and pickaxe requirements follow the original. The existing release tags
already cover all these variants. Cumulative content is 220 block items
and 587 recipes. Vertical slabs still require #293.

Fresh/restart scenario `quark-shingles.txt` passed on base
`21715a7aae114f3d1878b7d6f6984521da753caf`, engine tree
`c5a70018b91726e8028cee7584e8f6a30aadddc9`: actual crafting of uncolored
shingles, dyeing eight with a red dye, crafting six slabs, merging and
two-item loot, wet upside-down stairs, pickaxe membership, and restart.
Stonecutter recipe unlocks passed; official-client stonecutter UI, appearance,
sounds and mining speed remain pending. All 203 copied JSON documents were
compared semantically with the verified release jar.

The first run failed registration because the lime terracotta map color uses
`terracotta_light_green`, not `terracotta_lime`. The corrected package passed
the same scenario. Failed run `run/quark-shingles-01/scenario.log` SHA-256:
`6334E076C0AA800A6B8A2AF033A9F471058D00C0E1249E0280FA0829B0836CD6`;
failed MMC `0E3ED469DD243736C409F27270999778DCDA73829676C44355F9AA393D6BABA7`.
Passing run SHA-256: DLL
`6441DD257A6A5AE0FC2315C8B16945A162516EB6A17652A854605D8C6310C42E`,
MMC `03CD9E4106D8A92814A2D6A57454EC508A0C5C417AAD2EF49ABDD3AEE5946032`,
scenario `F644FD288AEB289DBB12438904E7046DEAA98A5218AF7AA16C7BAB76FB53AD00`,
log `9DB389FE8E1D530ACFAC8DEF954033905DC2F855B7B15C1E5781FEDC0E1FE700`.

## Industrial iron plates

IndustrialPaletteModule copies the vanilla iron block properties for iron
and rusty iron plates, their horizontal slabs and stairs, and the iron pillar.
Seven block items, 177 states, thirteen recipes and seven loot tables are
added (cumulative 227 block items and 600 recipes). All twenty data documents
match the release semantically. Iron ladder and its mixed metal/ladder sound
profile remain separate; vertical slabs need #293, configurable flags remain
pending, and the host's carrier mining tags require #317 for exact parity.

Fresh/restart `quark-industrial-plates.txt` passed on the shared server
engine `c5a70018b91726e8028cee7584e8f6a30aadddc9`, with mod sources based on
`2b3263c9868ac5f0ec2b1488d5baa07ad7f2a73f`. Eight ingots yielded 24 plates;
eight plates and a water bucket yielded eight rusty plates and one empty
bucket. Six slabs crafted, pillar placement on all three axes succeeded,
double-slab loot returned two, upside-down stairs waterlogged and all states
persisted after restart. Recipe unlocks passed; official-client appearance,
stonecutter selection, mining and sound tests remain pending.

SHA-256: DLL `019EA1FEBA11B05E0E31F1AAE2EC061BE511144CA832216169EC998C250FBA01`,
MMC `4F1D05CE37CDCBBd13AE70176B1F56DD4E164859E8514086F689D912571FDB02`,
scenario `46DDD6637153044FA8312FD5473487FBBBAC832FE0944F188187E722392B976A`,
log `9CECC76920ADC5BBEF2B166F4F28D207EFE5782A7B7AE0BAF524E39B3F5D6004`.

## Duskbound building blocks

Four block items (88 states), six recipes and four loot tables follow
DuskboundBlocksModule: full blocks, horizontal slabs, stairs and lanterns.
The purpur material is retained, including hardness 1.5, blast resistance 6,
map color and pickaxe requirement. The lantern uses the shroomlight physical
template, whose full-cube flags, opacity, piston reaction and shape match
purpur after the material tool flag is copied, with luminance 15. Actual
light propagation and official-client appearance remain to be checked.

Only the release's obsidian fallback recipe is enabled while Spiral Spires
is unavailable. When that module is ported, enable its dusky-myalite recipe
and honor the mutually exclusive module flags; vertical slabs need #293.
All ten included JSON documents match the release semantically.
Cumulative registered content: 231 block items and 606 recipes.

Fresh/restart `quark-duskbound.txt` passed with mod base
`ebb703651553a0cc6a539264f7c88221aed6e10a`, server engine
`1d9ed1d862233c6bcedc4d81ab8bcfe987305d9f`: eight purpur plus obsidian
yielded 16 blocks; eight blocks plus ender pearl yielded four lanterns;
six slabs crafted, double slab loot returned two, wet stairs and lantern
placement and loot worked, and states persisted on restart.

SHA-256: DLL `C8FD6489BFC7B572ABA7C9F2D33D7BA0F618F8BDD34E77720AC233B6EBE5C63B`,
MMC `8D92B8EE55409B99CFE4D6B2D8A68984F5C010513C2189D8C0877F4995935F55`,
scenario `67018257D187E6C10C1B7F04C266AD25FD55AB6E15BFBA1B31D28E2D4EB45C94`,
log `E6BD772E16B4459CDC2F66E1B2A8C2BA5AA35DDBB6C9824D3569085270657A29`.

## More mud blocks

MoreMudBlocksModule adds carved mud bricks, mud pillars and mud brick
lattice (three block items, six states, six recipes and three loot tables;
cumulative 234 block items and 612 recipes). All nine data files match the
release semantically. Vanilla mud brick material supplies hardness 1.5,
blast resistance 3, map color, tool requirement and sound. Lattice uses the
two transparent, full-cube waxed copper grate states, with the mud brick
material; placement detects a source water fluid and native bucket handling
switches the waterlogged property. The shared placement callback also
handles all pillar axes.

Fresh/restart `quark-mud-bricks.txt` passed with mod base
`29f25d98eb7bb5755afadbfcb346ea06836bca80`, server engine
`2c9298cd430eaea843cc6d57543e57ef1b3294e6`: all three crafting yields,
stonecutter recipe unlocks, pillar axes, dry and wet lattice placement,
bucket filling and draining, item conservation, loot and restart.
Real-client cutout appearance, adjacent face culling, light/skylight,
fluid overlays, mining and stonecutter UI remain pending.

SHA-256: DLL `4DF47B209D20219ED6A0731E285A8828C02C9440781DBBA9536B6C9C9F643CB1`,
MMC `EF591993E995D75C567F2FAB92DE29412EF0893E6CB6C773A2EE4AB24DC9AFA5`,
scenario `C8993397E092A50550D4F89F9DD0666C2140F3DC7A46C096A7B870F7A7211509`,
log `0345202A2CFC599979288BC5AA3471DED65EC032C9FB9007A88AE5A23E744AD4`.

## Midori

MidoriModule adds moss paste and four block items (90 states): Midori blocks,
pillars, horizontal slabs and stairs. The stone material supplies hardness
1.5, blast resistance 6, pickaxe requirement, basedrum and light-green map
color. All eight recipes and four loot tables match the release semantically,
including the original unusual stairs recipe path. Cumulative registered
content: 238 block items, one standalone item and 620 recipes.

Fresh/restart `quark-midori.txt` passed with mod base
`917adebcf7d84f441d060b226f604e655d5089b7`, server engine
`2c9298cd430eaea843cc6d57543e57ef1b3294e6`: moss smelting across restart,
four paste recovered from the furnace, four blocks crafted from four paste,
six slabs crafted from three blocks, recipe unlocks, three pillar axes,
slab merging and double loot, wet upside-down stairs and restart persistence.
Moss paste now registers the released compost chance 0.5 through #279;
the Midori block itself is not compostable. The expanded fresh/restart
scenario passed all prior checks, hopper composting, and retention of the
non-compostable Midori block after restart. The probability is source-derived.
MMC SHA-256 `BD1BCB6CB128922E8EC2F0F660F06DD6CF9FE5349D8C24E77E940C2C41B93DFA`,
scenario `0F330F0C6FB85513B37035E28A57CE231E5A260B13FC7BE358039F457DBD1FF2`,
log `28CBEBCF53FCA21AD7D1C830BAD010F1C02206E30398BF53F8B844355893FB05`
(server engine `eb9e79095841`, run `quark-midori-compost-01`). Vertical slabs
need #293; module configuration, furnace XP and official-client appearance
remain pending.

SHA-256: DLL `250A60F6C765D45895F87E26BE15616A5EE8246728FA773F7CE7FB8B420F90D0`,
MMC `7827179387D7C8A617E84FD8A7E10BED740691B5CF297EFCD779E1BD37E5816B`,
scenario `A44C94F991FE963E73C1E80B267A8B9FBE6BC84221B40BE95F1374A79CE686F2`,
log `4C5C0951ED61161AB6373D3E2D2D78599AD04C13EA86EC13C48F2B196331672B`.

## Paper lanterns

Two JapanesePaletteModule lanterns (two block items/states, two recipes and
two loot tables) use the released paper/bamboo/glowstone recipe and sapling
decoration. All four JSON documents match the release semantically. The
dry conduit physical template provides light 15 and normal piston reaction;
the two explicit collision boxes reproduce the released post and lantern
geometry. Wood material supplies hardness and resistance 1.5, wood sound,
bass instrument and snow map color. Cumulative content: 240 block items,
one standalone item and 622 recipes.

Fresh/restart `quark-paper-lanterns.txt` passed with mod base
`fe091061a1836ee8e8d36e8a9d788784d6b72dfa`, server engine
`d293bd7a3f8c0b47ec6443c34f2d4ac15a18c084`: both crafting recipes,
ingredient conservation, stacked placement, axe tag, loot and persistence.
The generated resource pack contains both released models and their
textures, distinct carrier variants, and both exact two-box collision
descriptors, without missing-asset warnings. Manual visual/collision/light
checks remain pending. Fire behavior (flammability 30, spread 60) is now
registered through #279, including lava ignition. Bamboo mats are a separate slice, and module
configuration is not yet ported.

Japanese palette fire verification: `quark-japanese-fire.txt` exercised all five
paper variants (spread 60, burn 30) and both bamboo mats (spread 5, burn 20),
with isolated lava ignition chambers and a nonflammable stone control. Dry
lantern and mat combustion, wet wall survival and restart assertions passed.
Run `quark-japanese-fire-05`, engine `4031d35d52fb30b35f3b9d5d7727495bb1065031`.
MMC SHA-256 `2609298CB0D5E80C1AB618D702A1DE2D4D6C963CE0348FFA92B42F2AA8DB241F`,
scenario `4AC0D7AB1B19E6D4EE5052C195D7144B90950D29D1ECA216B9D8EC13D6194D38`,
log `CF70E1E648EE95CDA1F4FB86A8AABDE712FD43CBDD8C515DA6BABA2E27E95537`.
The exact odds are source-derived, not statistically fitted. Client fire visuals
and timing comparison remain pending.

SHA-256: DLL `48E1CA7F7FC1773099D7092307FC7DF7BD48C962FC1A605BE8D4DAE8C6ECD9D3`,
MMC `5F4CE4FDA837103FB6A9F063C01766496771EB21A603CCBF8BDAB3F5BAA984B4`,
scenario `D5680F85E7DC7BAF15E683130173361A39B65E623DBFBB01851427770A76D735`,
log `C82F4B36801C0BA8A3A1D482EC3D90977DF4AE02E99D0DE8DDFE5A8E4EF525D4`.

## Paper walls

Three released paper wall families add 96 native pane states, three crafting
recipes and three loot tables. Native pane membership is derived from the
complete physical state set rather than glass or metal tags, so the paper
walls connect reciprocally to native and vanilla panes and bars while
remaining axe-mined paper. The shared display carrier leaves Create's
dedicated pane carriers available. Boolean multipart conditions and inherited
vanilla geometry use the local matching Java client jar; no vanilla template
files are bundled in the mod. Fire spread/flammability remains #279, exact
render layer remains #400 and official-client validation is pending.

Fresh `quark-paper-decor.txt` passed all five recipes, ingredient
conservation, waterlogging, mixed native and vanilla connections, loot and
restart. Fresh `quark-paper-panes-mixed.txt` passed all 16 connection masks
with Quark, Create and vanilla neighbors, corresponding overlay IDs, correct
material-tag isolation and restart. Combined pack inspection confirmed all
48 composite item models and all 27 oriented parts from the local 26.3 client
templates. The combined startup required #454's stair carrier replacement
isolation. Host tests passed 58/58.

Engine fork `4aa8338928acf72b7ab7f951399c85ca1a417a0f`, server SHA-256
`5BD11A2CD171E172E3C73E573D57240E43D22FAC1F88562636AAA732D4C17DBC`,
Quark MMC `55E2A20138038CAECA7B812218B1C1C32D31DC505DA0DBEE9B9492DE8A6139D1`,
Create MMC `F4EB09241CF67783B873AD81D9100654DA119BB44D2579DCFEAFA5B2556F0ED7`,
mixed scenario `4EEEBA4F60A5F1BC150BC0457881CF13A2A45A57B335DDB1B5FDEA1790ED4013`,
log `7159D53020C11FFAEA9C5293B4916770197CB891FD31EC9BEC19641085FF74CD`.

## Celebratory lamps

The two CelebratoryLampsModule blocks add two states, recipes and loot tables.
The released recipe consumes six stone or stone bricks, two glass and one
torch for three lamps. All four recipe/loot JSON documents match 4.1-489.
The full, opaque froglight physical template supplies light 15, normal piston
reaction and solid conduction; stone material supplies hardness 1.5,
resistance 6, pickaxe requirement, sound, instrument and map color.

Fresh/restart `quark-celebratory-lamps.txt` passed on base
`da04d96774f01bd0966b256743109a4ee90076e9`, engine
`ef6410af9d14ec0cbf1998b1d612147a59abdef0`: actual crafting of both recipes,
ingredient conservation, stacked placement, pickaxe tag, loot and persistence.
The existing sky-light fixture measured adjacent brightness 14 with enclosed
sky light 0 for both variants, at night and after restart. Generated resource
pack contains both released models and textures. Strict Quark Clippy and all
four tests passed. Manual client checks and the advanced-only anniversary tooltip
remain pending. Configurable emission now uses the native block-light interface
from #279. At startup, `config/quark/celebratory-lamps.json` accepts `lightLevel`
in 0–15 (default 15); malformed values log an error and fall back to 15.
The 14 and 0 scenarios verified both variants with enclosed adjacent brightness
13 and 0, respectively, against a separate vanilla glowstone control, including
restart. Both passed on Pumpkin `2489070e1`, server SHA-256
`8DE01845D58CC15155F1978F44423C07D1292E579D553BF251475D4155D84986`,
MMC `663F5FEF6730D623D60DDC3948C8C8A4A27D8B2E62FD49A944FB5320867C9565`,
fixture `562E817DCF0BEDB1FC6478BD2171C2FA6AC6A5483285E626D560574FC76EA4EC`,
scenarios 14/0 `755946ADD134FF4D302330EF3AFC7A11250969441D6E34D8DF5E6979627C2215` /
`870F6FCDBF4091814F8A5CB431A484332F22CD9AD1A9B41396C1177CDD8CAEFF`, logs
`ABBA48FB1E7D65E049DE223C712229DCC0C77A1B808C38DD0EDAA7F176E698E2` /
`184EB04864FC5962AB90CAC29D2B82540C22A0828422B4827E09E92FA24DE0B4`.
The previously blocked workspace gate (#179) was restored by #405;
celebratory lamps merged in #411 after the complete gate passed.

Set `enabled: false` in `config/quark/celebratory-lamps.json` to suppress both
lamps and their conditional recipes; `lightLevel` retains its released default
and range when enabled. The combined building-module opt-out scenario checks
both lamp IDs and recipes across a restart. The advanced-only anniversary line
still needs the shared companion tooltip capability (#2770).

SHA-256: DLL `79D866F3489EB8A981D481B602C2A1F761AC1FEDB8499E63D1908A871BD74788`,
MMC `981B650D1B88EB1833FC607DF92D86EE67FD91657F6CF1FEE4E4C3E67E2BDE2B`,
scenario `EAAEC5E9109EF67A919C91F061E429EB96230875DED3ADCA71FDB91281CFD0EE`,
log `7B4A7141681E85B5892FB3213016E301852352F48E9F135AE9D56A35C5FA0EAC`,
light fixture DLL `8BE4EC554F39053E0BA6B95AA6ECA86558919965EACD19661F0E4F89A526DF3E`.

## Variant bookshelves

VariantBookshelvesModule registers the ten non-oak woods from Zeta 1.1-41's
VanillaWoods.NON_OAK. Each has one full-block state, the released wood sound,
bookshelf strength 1.5/1.5 and wood map color. Twelve crafting recipes (including
oak and variant lecterns), ten loot tables and two common bookshelf tags match
the 4.1-489 release. The additional native 26.3 enchantment-power-provider tag
implements the release's Zeta enchantment bonus of one per bookshelf. The
cumulative native content is 252 block items, one standalone item and 636 recipes.

Fresh/restart `quark-bookshelves.txt` passed on base
`a9d65ae6294a38ffc2b5786ce54420c9e865b750`, engine tree
`ef77c87bc8470c746a0ad34138c65b35dce80f41`: actual birch bookshelf crafting
and ingredient conservation, survival placement, axe/common/enchantment tags,
three books without Silk Touch and one intact bookshelf with Silk Touch,
crimson bookshelf tags, lectern crafting and restart. All 24 copied JSON
documents matched the jar semantically; the generated pack contains all ten
models and textures. The first run failed on the obsolete 1.21.1
`non_flammable_wood` block tag, which is not present in 26.3; the second run
tests the supported tags instead. Actual fire behavior remains open (#279).

The engine supports lower-priority recipe filters (#376), but the native
package still needs a conditional filter for vanilla's generic bookshelf and
lectern recipes. The variant recipes craft correctly via Polymorph. The
`variant-bookshelves.json` startup switch now removes the variant items and
their recipes, including the Quark oak/lectern replacement recipes, while
preserving the vanilla generic recipe. The `changeNames` option defaults to
true and supplies the release's translated Oak Bookshelf item name. Set it to
false to retain Bookshelf without disabling other variants. Default overlap
with Woodworks, Woodster or Carved Wood suppresses the vanilla-wood variants.
The original Quark woodset bookshelves are registered with their parent sets.
Conditional vanilla recipe replacement, overlap-override configuration, actual
enchantment-menu level checks and fire behavior remain open.

SHA-256: DLL `A18DFD5DBB9EAC76E4D02D4C27A0E00BCE456E430064D71E83581C402E2A32D6`,
MMC `1E648C7AC8D0BAC3D3582C51E9E02C2BFE3E8247B2F375548FC1743BCE80F34B`,
scenario `4F63956971B5881794008C7FAA0C844B3A5292A17ADC3919B57D57DF4160CD5F`,
log `492382C81CFFEBE17BA336F50C8B76258A5F2F29D89294E0A78065A66C1CBC25`.
First failed scenario log SHA-256:
`50420F6393B38E091D430D8F3969D14E2460409C1DDC7FF7F1AF9AA958DEE332`.

After the main integration merge, rebuilt Quark and Polymorph on base
`da04d96774f01bd0966b256743109a4ee90076e9`, engine tree
`ef6410af9d14ec0cbf1998b1d612147a59abdef0`. The fresh/restart scenario
passed again, as did focused strict Clippy and all five tests across these
two crates. Root gate stopped at unrelated Saints Dragons rustfmt differences
(#179). SHA-256: DLL `ECABB079DF775E87BC1DEE10CD2226B4EAB930891928B6DDD7D46A1FB5BC1B0C`,
MMC `B6AC62563D00F5292B581973B93A2822764B6DA361309527FD94E993505E0AD5`,
log `200C7EFEB1FD6EC20DCD3BD42CE047AA2E540A148217AF9267FD09D7898990B5`.

## Bamboo mats (checkpoint)

The two JapanesePaletteModule mat blocks have five states each, matching the
released north/east/south/west/down models and names. Both recipes and both loot
tables match Quark 4.1-489. Placement follows BambooMatBlock: yaw determines
horizontal facing; a pitch strictly above 70 degrees selects the borderless
down model; a matching mat ahead reverses direction unless the opposite-facing
mat behind takes priority. Carpet support is checked against the three vanilla
air states on relevant native events. Material strength/resistance is 0.5/0.5,
map color yellow, sound bamboo. Both forms are destroyed by pistons.

Fresh/restart `quark-bamboo-mats.txt` passed on base
`da04d96774f01bd0966b256743109a4ee90076e9`, engine tree
`ef6410af9d14ec0cbf1998b1d612147a59abdef0`: two blocks from four sticks and five
bamboo, four carpets from two blocks, conservation, paired orientations,
steep-look and lateral placement, axe tag, loot, carpet support removal, piston
destruction of both forms, and restart. All four released models and their
referenced Quark textures are in the generated resource pack. Six Quark unit
tests and focused strict Clippy passed. The first run failed registration code
1 because Content accepts one placement dispatcher per mod; routing through
the existing dispatcher fixed it. No evidence of full physical parity yet:
opaque full-mat lighting/side support and independent physics predicates need
#388; immediate rejection of unsupported placement and synchronous support
updates need #389; lava ignition and flammability 20/spread 5 need #279. The initial
checkpoint preceded the #405 workspace gate restoration.

SHA-256: DLL `5C2F480C52F2C2FFD49C9A0771C9CCD84D9FB855E86DF0D32AD1CED3AF0F0F01`,
MMC `E3776D5D1A9ADBC080B7EC6440FC1056A652EEC88866A37BFFBB6F1EFE219158`,
scenario `016657BE6E0520383E13F5566B836D8CBA27A972A78B4A30AFD8D66F9D29F628`,
log `0C0DF10EFEFB69C42F00A7649D6B6C712A33A8344EBC23204EAB00BCE2F60E88`.
Failed initial run: MMC `96976254DCE13073728E911AD5A16B5729B2CB4AF655F2B48E94A390D7F0FDD9`,
log `B25C89E49E1F09D1F1265FF76C26DFA8A714ECD1E0A3065BDB191FE28757EB66`.
## Map washing

`MapWashingModule` (default enabled without Supplementaries) intercepts vanilla
filled-map use on a water cauldron. It replaces the entire held stack with
fresh blank maps of the same count, removing all old components, and lowers
the water one level. Sneak-use and non-water cauldrons pass through. The
implementation uses a native conditional transition at every water level,
including the final layer changing into an empty cauldron. The staged held
stack is restored if its expected block state loses the comparison. The
transition emits one native block-change game event only on success.
Set `{"enabled": false}` in `config/quark/map-washing.json` to disable
washing at startup. The module also disables itself when Supplementaries is
in the pack, unless `"ignoreAntiOverlap": true` is set in the same file.

Configuration acceptance on the shared engine tree `bc43ab47877d`: the
disabled, overlap and explicit overlap-override scenarios all passed,
including repeated use after restart and preservation of map IDs and custom
data on rejected interactions. The overlap fixture is a synthetic package
identity, not an implementation of Supplementaries. The original full
map-washing regression and all 52 Quark unit tests passed. The full checklist
row remains open: the real Java client sends a follow-up item-use packet that
activates a newly washed blank map, and the nearby native sculk sensor did
not receive the block-change vibration.

The conditional-transition update passed the default survival/restart
scenario on the shared server and all four map-washing scenarios on the
candidate engine `42223d708` (mmc-engine #169). Quark unit tests: 56/56.
The candidate's real Java 26.3 client regression passed 51/51, including
four blank maps, restart, two blank maps from the final layer, and normal
activation on a subsequent physical click. The client regression remains
pending the shared gesture fix reaching main. Native sculk vibration delivery
is a separate unresolved capability, so this update does not close the
remaining map-washing checklist row.

`quark-map-washing.txt` passed on base `da04d96774f01bd0966b256743109a4ee90076e9`,
engine `ef6410af9d14ec0cbf1998b1d612147a59abdef0`: actual survival and creative
stack conversion, no map ID/custom data after washing, all three water levels,
non-water and sneak negative controls, offhand use, empty cauldron and restart.
Strict Quark Clippy and six unit tests passed. Manual client checks remain
pending. The original shared root gate was blocked by #179, subsequently
restored by #405.

SHA-256: DLL `4C2EC4B3CA566ECA50151E5050AF79948B949226DE345B3B9620CD6EFCFCD1D0`,
MMC `19794AD95B21563765C973B87DE33D35ABA48BEFD779B1A35E3AFAA648BF8E95`,
scenario `7900D95AC3157B0E5DEB8C54CEEDE7FAB5E5C491B91A0D4073E4AE4258E1774B`,
log `24847A6895500A9661EEAB8DE9050F4466BFC0CDDEC9A71E5397670F3ADE799B`.

Rebuilt and packaged the integrated slice on `f7f88e9d`, engine tree
`10ad761367cabb4c991d8315684ec4a5f2ebb461`. The fresh/restart scenario
passed all assertions, and the full workspace gate printed `check: passed`.
DLL SHA-256 `6F0414DB1D8C772432F054FE9E7E8B75F6D69D17B707189BA276BC373538F76D`,
MMC `49C519F65A1D3BD2D89A703A251FE47AB2BF6DA0433B326D382CA2265F4A365F`,
scenario `D5A78837DB819464B7AE50E0500ABE09913DBEB8326FE9876A952CB25D9F6F3A`,
log `476DE7A89AFE74517F3CA834CA0F856333FF78B1C13EC95D03282C1F64F66D7D`.
An initial packaging invocation failed to launch Python and left the previous
MMC in place; its 15 failed assertions are not evidence against this build.
That stale-package log is `6939E916A8B524D23146A4991A594C2FDA216C9E192CD97A70AE7A438EE45F86`.
The corrected run used the installed Python 3.11 launcher and verified the
copied MMC hash. The subsequent rebase onto `253bed2e` did not change the
Quark, API, engine or map-washing scenario inputs.
## Renewable spore blossoms

`RenewableSporeBlossomsModule` handles player and dispenser bone meal use on a spore
blossom. The source's default roll is strictly less than 0.2; every positive
chance attempt consumes one bone meal in survival even on a failed roll,
and a success pops one new spore blossom without changing the original block.
The normal outer creative-use semantics preserve the held count. The item
spawn uses the vanilla pop-resource position/velocity ranges and default
pickup delay. Set `config/quark/renewable-spore-blossoms.json` to
`{"boneMealChance":0.0}` to disable or `{"boneMealChance":1.0}` to guarantee
success. Omit the file for the release default. Values below zero disable
the action, values above one always succeed, as in the source. Invalid config
logs an error and disables this module; settings are read on server startup.

Three scenarios passed on base `da04d96774f01bd0966b256743109a4ee90076e9`,
engine `ef6410af9d14ec0cbf1998b1d612147a59abdef0`: guaranteed success verifies
survival, creative, offhand, other-block pass-through and restart; disabled
chance verifies no consumption and no drop; default chance consumes all 64
meals without replacing the plant (8 items collected in this sample, not a
complete statistical or drop-count measurement). The first guaranteed test
had a fixture pickup race: one offhand drop was collected before the entity
query. Moving the bot away corrected that without modifying the package.
Strict Quark Clippy and six unit tests passed, including exact threshold and
config behavior. The original player-only implementation used generic feedback;
the native bonemeal callback (#398) now owns consumption and growth feedback.
Sculk vibration parity (#397) and full module
configuration and real-client execution remain outstanding. The original root
gate failure (#179) was subsequently fixed by #405.

SHA-256: DLL `EDAB632BD4E8FAE036E66996EB899CA0DAC2DF5F21BAD46B4545243E74B1BA19`,
MMC `3054983D1E0A4965DAE5D9BCCA54135CC9F3E10DDB81DC36231AB10721CAADAA`.

| Scenario | SHA-256 | Passing log SHA-256 |
| --- | --- | --- |
| Guaranteed | `7B390BBBFF2E27319B253C1BE623B0C9EFCA5D45322FB9D87C229A193EEADBB4` | `BF219645E6B4CDB80E283CCC1FB73546390DFF7E7C53F328CCCAB06E6AF15DED` |
| Disabled | `627CEEBACBA281D99D8F8BA3505E1A381478D514056A2576B325FEE34EE7CD5E` | `F58502875F5A5058D2113828DB31D4AF6FA5C854525C5ED5E7361AC271E67152` |
| Default | `ABF3F22EC18066B2C95D7FAB8AC8CF7A15C06CE26570E92C8D4CB7350BC7D793` | `C119DF971053F99152ECEE2296D0D05B9F320B574B6A18EF85F4D7B0C0B2C55A` |

Native bonemeal follow-up: all three fresh `spore-native-*-02` scenarios passed
on root `539591660`, engine tree `63386bef003544188994eac554f3d554e4b8e488`.
Survival, creative, offhand, restart, dispenser two-pulse exact debit and
disabled dispenser retention passed. Default consumed 64 meals and collected
14 blossoms (one observation). DLL `355F4645C7EDF2E556E1AEBB06E8B8F901E28F92702241E1E2A074CD26E30255`,
MMC `8F2A3A4D1063954A4746622E114E1504D98747CDFC938951720D8C86156CDCA9`.
Passing log SHA-256: guaranteed `BFA7477A1E2AE91BCF8A415E093BF757F3B8475870969CE6D89C8DD967F96D6E`,
disabled `66284A3926D637D0486C16AC60272B94122D8D8D7D83E8BA0929AE934E8E9611`,
default `F7B997BACE825CB05368A186A512CA3F4EFD76423CCE0E0D7FAD774A7377D651`.

Initial failed guaranteed scenario hash `5C9414D35DAC3BFD42A90F388DCB532A3D506C41F836B79E385EB258D7453136`,
log `7B3FCCA00411DE3233F061ACC30B13C9F86C31E4C93C0F3B993D7D650A965F18`.

Integrated with map washing through one vanilla item-use dispatcher; the SDK
permits only one callback per mod. On base `4d38b72d`, engine tree
`10ad761367cabb4c991d8315684ec4a5f2ebb461`, all three fresh scenarios and
the full map-washing restart regression passed. The default run consumed 64
meals and collected eight blossoms. DLL SHA-256
`7D2BC0356E39F78A421A83C78D7A9B32A37FE0FAF7FB922BD4DA4DA80AE4B0A8`, MMC
`815141998257587CEF7948056CDE40D7A8F5056892D0F0B761769D5E86DDAC55`.

| Integrated scenario | SHA-256 | Passing log SHA-256 |
| --- | --- | --- |
| Guaranteed | `74CE7F6139C0F0FA3DA00D5CBF91242A21648E0240F9DA46A76031C532820037` | `263CDD838B797F8DD2F0ECE441D129D63DDDD809C1CF716C20D72B5B34FC710E` |
| Disabled | `381066B93C5E36FF18C954D7CFD733C9DB5FD3B6BA988B166DF90973EEDF8741` | `73034037B790911E260E223ABF0A58A3AF16CA11DF674CE5F77CC4DB2314E665` |
| Default | `ABF3F22EC18066B2C95D7FAB8AC8CF7A15C06CE26570E92C8D4CB7350BC7D793` | `C6C703FC4338CB2BB3A08B2333DFF6DC3A627A3773F4DEFE2707AFE26CCB3D7D` |
| Map washing regression | `D5A78837DB819464B7AE50E0500ABE09913DBEB8326FE9876A952CB25D9F6F3A` | `654566AD2B203E51745CADEB8BF5BF50D338E7A37E0C9135FD2A19B0450DD2B2` |

Full workspace gate printed `check: passed` after rebase onto `abb7fcf0`,
with unchanged Quark, API, engine and scenario inputs.
## Framed glass full blocks

`FramedGlassModule` registers the clear cube and all sixteen dye variants.
The native glass physical and material templates give full collision,
nonconducting glass behavior, glass sound and note instrument, no map color,
hardness 3 and blast resistance 10, with no required harvest tool. All 17
recipes, 17 loot tables and eight applicable conditional tag files match the
release jar byte-for-byte. The dye recipes use undyed framed glass, not an
arbitrary stained color. The clear block belongs to the colorless glass tag.
The full blocks now use native glass rendering (#400): clear cutout, stained
translucent, and same-block face suppression without item displays. All 17
pane variants remain on the separate multipart display path below. Set
`enabled: false` in `config/quark/framed-glass.json` to suppress all 34 block
items and their conditional recipes. `quark-building-disabled.txt` covers
clear, dyed, pane and dye-recipe opt-outs alongside the lamps, including a
restart and unaffected vanilla glass and Gold Bars controls.

Reverification against engine tree `bc43ab47877d` and root `6c3e1a6de6`:
all 52 Quark unit tests, strict Clippy, the six restart scenarios (framed
glass, panes, lamps default/14/0, both modules disabled) and all 61 steps of
`tests/client/quark/framed-glass-lamps.txt` passed. Actual client terrain
quads were five for each cube with a same-color neighbor, six for the isolated
blue cube next to red, with full collision and non-solid render for clear
glass. Both lamp models reported block light 15 before and after restart.
The three inspected screenshots show clear cutout and colored translucency,
the released lamp textures, and the persisted scene without missing assets.
Server SHA-256 `30708E7B7771F8AF57EC51BBAA295671CA18899A20F5FBC5B76AE479363E6C56`,
MMC `B22088909A9EF7054247EC947197A4D3D532ECB45DC2DB6A4EB2B544C41C7A1A`,
DLL `14818D3170A523E60985981AC8BA5971BED279BD3D3F0F86CEB97A1D039FE7E4`,
client report `005FED6C1D97EE511BCFE04B33E06BE47B73E35DC424C375A751D10E47ACB1B2`.
Native pane rendering and the advanced-only lamp tooltip remain open (#2770).

Fresh/restart `quark-framed-glass.txt` passed on base
`da04d96774f01bd0966b256743109a4ee90076e9`, engine
`ef6410af9d14ec0cbf1998b1d612147a59abdef0`: eight clear blocks from four
glass and four iron, eight red blocks from eight clear and one dye,
ingredient conservation, both survival placements, colorless/pickaxe tags,
non-Silk Touch loot and one display at each block center across restart.
First run failed the custom namespaced tag command (#399); the second run
had an overlapping display-query radius. The third run uses separate
block-center queries, with the identical package. All four unit tests and
strict Quark Clippy passed. This describes the historical display-based
implementation; the current scenario checks the absence of display entities
before and after restart.
The original root gate failure (#179) was subsequently fixed by #405.

SHA-256: DLL `4D3A0CC1F528720F5147C57DE28D56932A2DC41BD936DA82E3DEC4A73DBB5402`,
MMC `84279AE513369B89BC8F4202BD06AFC34CEC2A89A0384E786A41E9E70FDFC39A`,
scenario `941069C11EB4ED2530E73E5359B788816540E41C537407CDF6095950099DEA26`,
log `A96D25ED3FD6D23D5A462447AF7B7ED065540A887D8F8C9BF240759A0EA1F566`.

Integrated with the merged map-washing and renewable-spore-blossom slices on
base `53a8582e`, engine tree `10ad761367cabb4c991d8315684ec4a5f2ebb461`.
Fresh crafting, dyeing, ingredient conservation, placement, loot, display and
restart checks all passed; the workspace gate printed `check: passed`.
DLL SHA-256 `FB3145050DDCF99D0F7BA47E12BF0F0EBA3C2C7583FF17FBFC57D29E09648D43`,
MMC `D353F042053C18E7E1B3EB242F05886C0E8552A427DB80E63A7F1457360128C5`,
scenario `11325D7B47268C1EEED213FA7E162ADAB2E68D8B451CFEB81BD105A9427A4AF4`,
log `92F734B84450FEEF39838C7A65ACD4D239E98AB645E469C72E234974B6EE4F30`.
The subsequent rebase onto `462356b5` did not change the Quark, API, engine
or scenario inputs.
## Framed and dirty glass panes

All 18 pane block items register 32 states each (576 states), using the
shared pane registration and display carrier from #354. The 34 recipes,
18 loot tables and six block/item tag files are copied from 4.1-489.
Framed panes drop themselves normally; dirty panes require Silk Touch.
The generated resource pack contains 288 connection-mask composites and
162 oriented model parts for these panes. Native render layers and face
suppression for shaped panes still need the shared capability requested in
#2770; the full-cube glass API does not support their collision shape.

Fresh/restart `quark-glass-panes.txt` passed on base `57fda879`, engine
`8c271d42b`: 16 clear and dirty panes from six matching cubes, eight red
panes from eight clear and one dye, ingredient conservation, survival
placement, mixed reciprocal connections, isolated/full display masks,
waterlogging, framed and dirty loot, persistence and neighbor removal.
Earlier attempts exposed intermittent bot crafting-menu synchronization;
reconnecting between the first two crafting sessions and allowing server
processing time yielded a clean pass. Both the Quark and matching Java
26.3 client jars were supplied to the asset loader; no missing-assets
warning appeared in the final log. Actual client rendering remains manual.

SHA-256: MMC `52DB06CA8B7C388FBA1159A625CC2ACC4F775820F5C0E21CD687DDEB870B1E89`,
scenario `75B9A307C7D0C10B7F0BD977AB8731D1999FE80F64FFB970DE6ACD58FE03865B`,
log `E43EB80BEB12B8B1834D7C0895BFB415FBDF7E0E88ECD31B7693CFB699A78CE9`.

## Glass shards and dirty glass cube

`GlassShardModule` registers all eighteen released shard items (clear, dirty,
and sixteen dye colors) and the dirty glass full block. The latter uses the
glass physical/material template with hardness and resistance 0.3, brown map
color and glass sound. The display follows the framed-glass precedent; exact
translucency and internal-face suppression depend on #400. The 18 uniform
2x2 recipes, dirty glass loot table, shard tag and two silica tags match the
release data. Ordinary dirty glass loot yields 2–4 shards, Fortune increases
the count subject to the cap of four, and Silk Touch yields the intact cube.
The mixed-shard exclusion recipe and all seventeen additive vanilla glass
shard loot modifiers are enabled by #408. They retain the vanilla and other
datapack pools, apply the released tool, Fortune and explosion conditions,
and exclude all eighteen uniform recipes from mixed-shard matching.
The dirty glass pane and its recipe are registered in the pane slice below.
The brown beacon beam multiplier (#409) and exact glass rendering (#400)
remain outstanding.

`quark-glass-shards.txt` passed fresh/restart on base `5f30052b`, engine
`ef6410af9d14ec0cbf1998b1d612147a59abdef0`: clear/red/dirty uniform recipes,
four shards consumed per block, survival dirty glass placement, distinct
display, ordinary (2), Fortune III (4), and Silk Touch (1 intact block) loot,
shard stack counts and block/display persistence. Strict Quark Clippy and
all four unit tests passed. Manual client checklist remains pending.

SHA-256: DLL `60D0A8F3BE9A15EAB0DE22561B46363F440B3C06EB6422DE764C387C8CBA7441`,
MMC `3BF71353A3EB2ABB2FF69AEA650843B10C956EE79B2F2E78988F0603E97DCF3C`,
scenario `EAB50C17A6762E34667A798CE04C85434B68B63AAE4343A544748EFD16BC96FB`,
log `1D4AEC3945F2D2D49A4F206F27611AD91A8491851D77677EF32FC5B7DEE9CCFF`.

Fresh integrated reruns on base `95daeeb2`, engine tree
`10ad761367cabb4c991d8315684ec4a5f2ebb461`, passed both the glass-shard
scenario and framed-glass regression, including ingredient conservation,
loot and restart. DLL SHA-256
`43E83046A806636F14A80B1D86619B49D104C23E2D260F36F67717608F48A473`,
MMC `0DD8D083DD35E074165368398883479377B739F89A99F55E8E85C1C9CF8572DE`,
scenario `74FE1743A612DA6F5FCB323C658142516C02377AB9CEC4B38DB6E7FC340E8D12`,
shard log `1EEF59D58977E269838088EA4083A19B008E3A71CF8634AA846C78754BB33C2B`,
framed-glass log `6586A5B25B2D32AC76B3A486AC51404C65DF8D6EFE896A8822C394683A48752B`.
Rebase to `706b89d4` did not change the Quark, API, engine or scenario inputs.

### Additive vanilla glass loot and mixed shard recipe

The generic datapack implementation honors global modifier ordering,
definition replacement, list replacement and reload. Additions use the
root loot context and RNG, without replacing vanilla tables. Recipe
exclusions are applied before exposing matching crafting recipes to
Polymorph. The integrated debug engine at `bb2eefc708d42ca2cee0835e37cbb626069e7ec9`
passed all four scenarios: vanilla clear/red shard acquisition, Fortune,
Silk Touch, uniform/mixed crafting with exactly one matching recipe,
independent additive packs and override/replace/disable behavior, dirty
glass and framed glass crafting, placement, loot, and restart.

SHA-256: server `6D8E0AAFA7897C7643DF8673A638630A959C4AC9D3DE82B551BC92A9BA9B75C8`,
bot `C9C871B8DB5E077ACB9C56118B6E5F3EC35E73823A91E256410B13D7658AC7BA`,
Quark MMC `23BCD7799A54E14453699FBCDE3C3ABF669C15ADDCCE77F4E2F18D1A8F520E4C`,
Polymorph MMC `81E38369C80BFCDB901DBE0F0A409CB53E6E427BED560552942945CEEFA13703`.
Passed logs under `run/`: `quark-glass-shards-additive-408-rebased-v2/scenario.log`
`0223DE3966521473FDE696E065253274FDA4EFB97B6D6DEA06237EAF8454C02C`,
`quark-glass-loot-overlap-408-rebased-v2/scenario.log`
`818EFBC6D00B49EC7A71B68C052DBC8C0360C35A9E90548D31F7FC6F57F980E5`,
`quark-glass-shards-408-rebased-v3/scenario.log`
`227479FED621F8E0854E597E07842B2AB1F8359A72A2AC68F889C4F2EEC09574`,
`quark-framed-glass-408-rebased-v4/scenario.log`
`615E4C5DEBE78D1C61DCDE4DEB594FC9CDFB97625FC3F1065A0420CDE74564B6`.
Earlier failed runs exposed unloaded chunks and inventory-packet timing;
the scenarios now wait for chunk readiness and verify cursor transitions.
All four passed again on engine `73a7d3fad7f28d5bcba92db74551dceedc53c504`
and freshly rebuilt packages. SHA-256: server
`FFFD5B171FF524C4294C706329F2579F1E67CC969621439E0033A2B6744FA037`,
bot `3ADF606C1F38086EEB3468429F2F96BB74FC7E130D6E68672CC8A0AC12916518`,
Quark MMC `6779C6CE02E43CD7028B7D5052BE3E2F1C1331617851E1FFFF346C87A919AB7C`,
Polymorph MMC `08A67856DB4AEC5D94483B8E63ED115F6AC08D57D467B48D5092F8F13B81EB96`.
Logs under `run/` with suffix `-408-engine73a7/scenario.log`, respectively:
additive `58EF34015288EB4D0D77AE5368F950A94107B4519601B685365150843E12A9D5`,
overlap `00BE63005C474969A7C4980188C16787EB369AAE69C2BD24222B533370BCED2C`,
dirty glass `0F3240DC651135DB7BBC11E8506BEE2DB299557359B93AFF33F310FCE57BEC0B`,
framed glass `83E4D6ED4A9F1BB2ACC3D33BEDE673C7C84FFAB886B6293410ED9B9FBDFEFE2E`.
The subsequent engine rebase onto `50149f60c` changes only upstream tests;
`1c0dab323` adds a targeted explosion-context regression, not production code.
Explosion-decay uses the released function, but has not been independently
exercised by a live explosion scenario. Real-client checklist remains pending.

Revalidated after the engine integration on Pumpkin `8fc9b71dddd4dcc3cb9ebb62ed5e10cba75dc65d`.
The additive and overlap scenarios passed; the standalone shard scenario initially
missed a craft during a 43-tick backlog, so its input and cursor assertions were
strengthened. The shard and framed-glass retries both passed. The three modifier
tests, one exclusion-matching test and two dye tests passed on this engine.
SHA-256: server `627910865F25F1DF20C055D8E1739CB08EECE54AB4F51C39CE6F6556D543B828`,
bot `C6515640BF69DF82F3A1FE9F0B7924453245E69526B074E26D2AA8C756E35721`,
Quark MMC `1EE0350E232ACB3C4085546A3A53E509D425F20973757E7A4F716D7E889CCB2A`,
Polymorph MMC `2C59FD4BE2630B01ABF71D0F8320871BB6FDF6B55CCAB8A12586B18EA29B8BF9`.
Scenario logs under `run/`: additive `-408-engine8fc9`
(`7C5E5AC5B34CFD9CD1CBD74484469D152AE8DCF2266EA561CA6D18E7289A7B77`),
overlap `-408-engine8fc9`
(`522464971689E190FCE1E9B3F3015BF2FA069B0DC3C2A0F584AD3B88062DB4E1`),
shards `-408-retry8fc9`
(`CB76814CB47D7CC0F0BC513B98FC44F5278D7A1DC3F3AD9E7C3E5397DE88FFF3`),
framed `-408-retry8fc9`
(`1345BBBB2A6BA48DD63CCA319C45F9D151A871D9589B29C79A3E67FD68F5D5A8`).

All four fresh scenarios passed on root `7148c74b`, rebased onto `b021d1d7`,
and Pumpkin `9ce1f5a8040eb0e818433474b5318b867a3b0832` after integration of the
live hand-slot fix. Root `scripts/check.ps1` printed `check: passed`;
engine format check and debug server/bot build passed. Both mods were
rebuilt and repacked from the rebased checkout. SHA-256:
server `67B6E188233EEBC0348D8D55F6E0DB57D7F865BCB4F0D95E4DB565893FB1F49D`,
bot `B15D7E18390359CFFBD686225FA0D74A478986329AE4C5D2151B35AFA9FE1FD2`,
Quark MMC `F769878A8D342615906414AB21C63E1C84230786F57EF2449CF72197D86523BB`,
Polymorph MMC `55FD29DB6D7FBC59B211C88AF4FF35E65BBD5CD9AF482C6965FDE079EBEFA000`.
Logs under `run/` with suffix `-408-engine9ce1/scenario.log`:
additive `405737351DA2A36ACC311747C467B7CD43778920C8E6D485ED4F172E1B6CE87D`,
overlap `D1DB0DA6BEA0F399B9DB79426751864AC22C4EAEDDE9D70DA1D6C8808F081066`,
shards `CCF36CF841722E24E9FAC280B7FCA1031110A64346E13E1212B24F3A8CD70189`,
framed `DF2489CD67E10CA5E2C7A05671A6E42E5F13309398340390D63CB7375BD3E7C2`.
All four reported `all checks passed`. Official-client rendering and live
explosion checks remain pending.

## Thatch building family

`ThatchModule` adds a full cube, six slab states and eighty stair states.
The source uses grass sound, yellow map color, hardness/resistance 0.5 and
no required tool; the existing release hoe/slab/stair tags apply. The
full-cube moss template avoids borrowing vanilla hay's fall reduction.
Four release crafting recipes (including reversible wheat conversion)
and three loot tables are copied byte-for-byte. The source's full-block
fall-damage multiplier (default 0.5) uses the #396 native landing interface;
the slab and stair classes inherit flammability but not the fall override.
`config/quark/thatch.json` accepts `fallDamageMultiplier` from 0 to 1 at startup;
invalid values log an error and fall back to 0.5. Native fire and
compost registration now preserve Zeta's burn odds 300, spread odds 0,
no lava ignition, and full-block compost chance 0.65. Module settings
remain pending, vertical slabs require #293, and the stone slab/stair
carrier's inherited pickaxe tag is tracked by #317.

Fresh `quark-thatch.txt` passed on base `a9b1c435`, engine
`10ad761367cabb4c991d8315684ec4a5f2ebb461`: wheat-to-thatch and back,
slab/stair crafting and ingredient conservation, survival placement,
double slab and two-item loot, waterlogged top stair, hoe tag, bare-hand
loot and restart persistence. Client checklist remains pending.

SHA-256: DLL `75656A5AC1765BC640ED4C5A3BEBED62B23F5DF6FD6757606A54D42883859052`,
MMC `9C213C0228867C2E4B96355504063450528CAC0503E1C6AF8A33E5D25405C9A9`,
scenario `726A95AA77AA9B5498075652EA1DE8220AE92E5FAC39EB5DBA36D6075C7E0DAF`,
log `2F6F6FF43210821EB8490C0D5CC1990AD33DF3EF9BC03A3EFD5832B011468632`.

`quark-thatch-properties.txt` passed on engine tree `eb9e7909584152e2d29cb42741859b304e6d5fca`:
dry block/slab/stair combustion, wet slab/stair survival, full-block
composting with both shape items retained, lava ignition negative with
oak positive control, and restart. The exact 0.65 chance follows the
source; the scenario verifies the gameplay path, not a statistical fit.
SHA-256: MMC `9E89BC2BE5330D6EE22CC601F000E2A3032D1677CCD43FA77588277CF154C0DA`,
scenario `33871115B8A32D34FB75E1BD1D1A16AAFED09251FC75C28ACD7FCCA15722EB81`,
log `F803181C6A6543566B7C8D47F4C1F7BA3A67A0B6D1352796EE3A41AB0F99A0E1`.

Three fresh landing scenarios (default, 0 and 1) passed on Pumpkin
`a43a69cb2`. Confined, gravity-enabled pigs landed from the same height:
stone, a double thatch slab and a top thatch stair took four damage; the
full block took two, zero and four respectively. A short safe fall caused
no damage, and a new full-block landing after restart repeated each result.
The initial NoAI fixture did not fall; the corrected fixture verifies
ground contact and actual health. Thirteen unit tests passed. SHA-256:
DLL `573480C32C5F86E153FA07317389EE86DA436F9BA549E01C872227E58C575EBF`,
MMC `1CDF43DBB22104AEB30F3E175EE612E579DE2D67EB4A08E52A15ABED9F206ED9`,
server `5F537056EECB0A4293430618178D45076C49BF0B31DFD13D0E35161F036ED978`.
Scenario hashes (default/0/1): `2BE025AA12BAAA489E95BA3034C18F96768B3735CCFA520910031F757D404C56`,
`65E27D62066A126F64EC1E7CAD188AFE83EA74DC30CE32532FA52837CCA669BB`,
`B9DD0127AF6004E5068450DF00D82B664C4790D94F6822BD47CBBC00ADFDF86A`.
Log hashes (default/0/1): `8FAE80DE63BEADD22251BC52466412FF8089AEF10B6141FC5664CAE2299809E6`,
`3853CB80EEEC6DD0DE93F244CA4275AEEDD28FD611A1B0970EAB904FC4F31F7C`,
`10C20AE119CBA45E145437DBFA2F578A06C0FE5F2C20FD7D3BB9D76FE0A3F5D2`.

## Sturdy stone

`SturdyStoneBlock` uses stone sound, hardness 4, resistance 10, correct-tool
loot and a blocking piston reaction. The native block inherits the full cube
collision and immovable reaction from lodestone, with stone material and the
release's own mining tag. Its two crafting recipes compress nine cobblestone
and reverse the conversion; its original loot table is included. The generic
generator fix (#351) maps all 99 extracted `IMMOVEABLE` states to `Block`
instead of `Ignore`; no Quark-specific piston exception is needed.

Fresh `quark-sturdy-stone.txt` passed on root `d9f85c2c`, base `3410ac52`,
Pumpkin `8c271d42b`: compression and ingredient conservation, survival
placement, wooden-pickaxe loot, ordinary stone push and sticky pull controls,
blocked push/pull for sturdy stone, lodestone and obsidian, restart, renewed
piston power, and reverse crafting. Root gate printed `check: passed` and
the focused generated-state regression passed. SHA-256:
server `A27963987C9074CC5E58E855A3AB9C15EA1F33740FBF75A87A0BF939F7CBFDE2`,
bot `7D16D3ADDD4A9CFDD9B4D0E5DF694F378946B26CA0ECB037D7B7BBC64F1EB611`,
MMC `AB8907FF1B01417BCC81ADB33AD9474C82F8383B59802F62D2BE16AA96B8DE9F`,
scenario `EA96C23E89C0139CCEE298A124C4B35709C5E033C09CFC710B62B5494385ED0F`,
log `FC89B74155AEF9ADC4371BA85CC0B688A8862F963A9529E2C82C91B1A5946CE9`.
Official-client appearance, actual mining duration and blast resistance
comparison remain manual checks.

## Permafrost building family

`PermafrostModule` supplies raw permafrost and permafrost bricks, both with
slabs, stairs and walls (eight block items, 822 native states). The release
uses stone sound, light-blue map color, hardness 1.5, resistance 10 and
pickaxe mining. Seventeen crafting/stonecutting recipes, eight loot tables
and the common stone tags are copied from 4.1-489. The vertical slabs still
require #293. Natural frozen-peaks cavity decoration (packed-ice walls,
permafrost floors/ceilings and pillars) remains pending #302; registering the
building content does not generate deposits in survival worlds.

Fresh `quark-permafrost.txt` passed on Pumpkin `2489070e1`: four raw blocks
to four bricks, three raw blocks to six slabs, ingredient conservation,
stonecutter recipe unlock, survival placement, merged-slab loot, waterlogged
top stair, reciprocal vanilla wall connections, stone/mining/shape tags,
raw and brick loot and restart. The first two runs returned all three slab
ingredients without crafting; a longer grid synchronization wait resolved
the bot interaction on the third run. Twelve focused unit tests passed.
Manual client appearance, sound, mining duration, blast resistance and
stonecutter interaction remain unchecked.

SHA-256: DLL `0E67275F358923480CEC5506E35F0D0B2A12360592FA97068AEAD49AD13B42A9`,
MMC `839491DE28360A5ECC5A2E36D1C75E62F30A4BE4EA55F4185A6FC0C2449186DD`,
scenario `7CAB0C927A7BDCDA2FEA35ADD3F91576659DA7660F8895EC05B51BA0138D9578`,
log `2392EBDD0A1ED3B17A58F264383BF702720AFEC0FED83C3348DC2FDF87106441`.

## Vanilla-derived vertical slabs

VerticalSlabsModule registers all 59 vanilla-parent variants (590 exact states),
including eight copper stages, 185 recipes, 118 advancements and 59 loot tables.
All four directional half shapes and the double use the source collision and
clicked-face/local-hit rules; the native placement API owns consumption and
collision rejection, wet neighbor scheduling and copper transitions. Doubles
have full face and center support and cannot receive water. The two obsolete
`quark:polished_tuff` stonecutter inputs and corresponding double-model
references use the vanilla 26.3 material; the released revert advancement
still checks vertical oak planks. Wooden fuel and fire properties are registered
but require a separate live property comparison.

Fresh/restart `quark-vertical-slabs-03` passed on engine tree
`3e74507faa36cddbfd8f8e3348406e5136b184f4` (Pumpkin
`461c9d3dd25ceae0dec496dae3b01b187090daf0`), source `7db420da7`:
actual forward/reverse crafting and recipe unlocks, inventory conservation,
12 directional placements, direct and adjacent merges, rejected consumption,
full-face pane/wall connections, bucket fill/drain and water propagation,
single/double loot, copper waxing/scraping/oxidation and restart. No placeholder
asset warning with the release and 26.3 client jars. The subsequent connection
and module-switch acceptance below covers #943 for the Quark slab families.
The original dedicated mining, sound, stonecutter UI and fuel checks remain
separate acceptance work.

SHA-256: DLL `3C8EA01236C97239B49E81D21E9CDBBF7DDB8B5E558BD16473B7E8CA76462F87`,
MMC `36C223E6981D8AAFA51A66203716138CCB842C166964EEEE441A32BAC323CE31`,
scenario `D0C8126B8D11D2A2003090F89A173E92F9B63CB7DD78593EEEEF9360D3F9DA9F`,
log `0FE121E6F89CED9BEC02624B2892696127DA47DCBB9D24E0B0E0CFA06D0A943B`.

## Quark-parent vertical slabs

All 57 currently registered Quark horizontal slab families now register their
released vertical counterparts through the same directional placement path as
the 59 vanilla families. This adds 570 states, 209 recipes, 114 advancements
and 57 loot tables in that earlier batch. The parent palette supplies hardness,
resistance, tool, sound and map-color properties; thatch inherits its source
burn odds (300), zero spread and no lava ignition. Dirt and other carrier
mining-tag isolation is tracked in #317.

Fresh `quark-custom-vertical-slabs-01` passed on engine tree
`f146520e6eb7c041d9ba1eb0ff70d63a503c581a`: all 116 vertical slab families
registered (1,160 states), granite brick forward/reverse crafting and automatic
recipe unlocks, all four orientations, merge and two-item loot, representative
shingle/iron/dirt placement and tags, dry thatch combustion, wet thatch survival
and restart. The same MMC passed `quark-vertical-slabs-custom-regression-01`,
including the previously accepted copper and water behavior. No placeholder
asset warning. All 380 added JSON files parsed, and the 16 whitespace-only
differences between the tested package and committed JSON have no semantic
differences. Client collision, visuals, timing and stonecutter UI are pending.

SHA-256: DLL `B24C5F7F479C460B6CA262CDA63637B35F34D365C7034B261EC6F7B508F85B3D`,
MMC `91AEF787E04C11ED775952FE947DA94D03F5A95224CBD4E265058D388AD0132E`,
scenario `2455F0FBBBA54EB8A279465E7B40B26804FF8ED6BE5121611E8436BA8AB1D3B1`,
log `3DB2864A420FA77CB9C7760EE7D813DC92B062237AA14B0DE382A8DDFE58E333`,
vanilla regression log `556BED082F5D818A9214E24181C6A641CBBA00BBBA82FE0011E03811F6973B81`.

### Side connections and module switches

All 122 slab IDs in the 4.1-489 release (59 vanilla and 63 Quark-parent)
are registered. The default `allowSideConnections` option in
`config/quark/vertical-slabs.json` adds pane and wall connections on
the two sides perpendicular to a half slab's direction. The independent
native connection masks preserve normal full-face support and do not
permit attachments such as wall torches on non-sturdy faces. Set
`{"enabled":true,"allowSideConnections":false}` to keep only the
ordinary connections; `{"enabled":false}` suppresses all vertical slab
items, their dependent recipes and advancement resources while leaving
horizontal parents available.

Both connection scenarios passed before and after restart, covering all
four directions, double slabs, dry and wet halves, a Quark-parent example,
neighbor removal and reinstallation, and torch support and debit controls.
The full vanilla-parent and Quark-parent survival regressions also passed
with the original release jar. The matching Java 26.3 client galleries
each passed 100/100 steps with the option enabled and disabled; all four
screenshots were inspected. The full-module-disabled regression reproduced
recipe admission with absent blocks before the filter and passed after it.
The final package passes all 53 unit tests and strict Clippy.

Connection evidence: server SHA-256
`24eed4fb30fa7ff3e4d7312d925f006599ed4049a85d9bb96da3f6b122716a44`,
MMC `7d29c6e5aeef457539b4f2f523ffd3c7bc119eba9555c7464ce11a695c633bb`,
client reports `4d4f237d1e9c584a91822b3511837c4f406d4a601c3117915cee380f57f071d2`
and `39de364d9ccc76f6f66962a7dd2763c190c12fb2c64151f472f255d4e07cf49f`.
The final MMC with the additional disabled-module recipe filter has SHA-256
`e596afea8f2971d7a4a2a24725c77a7f44a45add5a0e4f69534fdac292176f3b`.
The full Vertical Slabs checklist row still needs dedicated stonecutter,
mining/sound and rotation/mirror acceptance, and the source's tag-based
connections to non-Quark slab implementations are not covered here.

## Endermosh record

`EndermoshMusicDiscModule` registers the rare, nonstacking record with the
released 189.4-second song, comparator strength 14 and original sound and
translation keys. The fresh `quark-endermosh-01` scenario on engine tree
`9472eefc4bf88d0fcd846cbddbf37df480bf32f0` passed survival insertion and debit,
exact saved record identity, comparator strength before and after restart,
and ejection. The generated pack contains the original item model and texture.
The host resolves the streaming track and song description translations from
the local release jar (#996). The item references the synced `quark:endermosh`
song so the Java client can hash the stack during inventory clicks. The disc competes in the first End City treasure
pool with the released weight of 5 and quality of 1 (#991). Set
`addToEndCityLoot`, `lootWeight` or `lootQuality` in `config/quark/endermosh.json`
before startup. The optional dragon-fight music is disabled by default and
remains unimplemented.

`quark-endermosh-loot.txt` passed with the host fix from #2103. A survival
player took exactly one disc from a seed-3 End City treasure chest, retained it
after restart, and found a second disc in a chest that was first opened after
the restart. Both chests also produced ordinary treasure. The same seed with
`addToEndCityLoot` disabled yielded ordinary treasure with no Endermosh disc.
An inserted disc from the previous package kept its saved identity and
comparator strength across the upgrade, then ejected normally.
MMC SHA-256 `DE19803C170D0AE9342AB826C09D6B395B81F363BEFD34598655FA0139D0CF49`.

SHA-256: DLL `1AF5A94C30F7DE545009307B63FA33C1DEFE8623CB6EF99FA6861BA1397B860D`,
MMC `34B89F19FF17EC8DC7AD11829C1003CAF813951444FA852FBA39E4C95C7E3424`,
scenario `CCAED6F811DDB4E8AF9130AA62B98B17369AF30A7BB02BD51E533F9C6E2125CF`,
log `03AA6EDBF9D702EC0353F10B5E47AC9015B45300285876A2FFAA3813E4DD2EC1`.

## Ambient discs

Quark 4.1-489 adds eight rare, nonstacking ambient records. With the module
enabled, a native skeleton-caused spider or cave-spider death drops one of
these eight records uniformly at random, even with ordinary mob drops off.
The direct projectile alone does not qualify; other skeleton variants,
players, and other victims do not qualify. Set `dropOnSpiderKill: false` in
`config/quark/ambient-discs.json` to disable acquisition without disabling
the items. The independent `enabled: false` switch disables the entire
module.

The native living-death observer dependency is #2973. All 58 Quark unit
tests and strict Clippy passed. The three survival scenarios
`quark-ambient-disc-acquisition.txt`, `quark-ambient-disc-drop-disabled.txt`
and `quark-ambient-disc-module-disabled.txt` passed, covering attributed
deaths, negative controls, exact persisted drops, pickup, jukebox insertion,
ejection and restart. The actual Java 26.3 client passed 116/116 steps in
`quark-ambient-discs.txt`: distinct models, correct initial sounds,
consumption, ejection and saved record identity for all eight records.
MMC SHA-256 `02B9BA352234B9EE9296A50397A909ABCFCD3B1D52681E553C5648525D789AE2`;
client report `6B3CAB280359D6839F829CDCB4255876433D5433D5F616782644F5817FE8E43D`.
The acquisition, drop-disabled and module-disabled logs are respectively
`066EEBD47430B32FE91BD6DA56B51BDF188BD52242D3EA867C1F068B340B65CF`,
`0C51E237C63FC9181BC2A55816A0BED95F91A08DB391249F6A21DEF9E499F59D` and
`0DBFC9DBEA1732AAECC0587BD8B733B0A8125CD7AD48151CF8FBF4C9073A26DA`.
Source-specific looping, configured volume (default 3) and resuming the
loop on a fresh chunk load remain a companion presentation dependency on
#2770; the full Ambient Discs checklist row remains open.

## Abacus

The released six-plank, two-stick and iron-ingot recipe creates a nonstacking
Abacus. Right-click a block to store its exact coordinates on that item; click
another block to display the inclusive Manhattan distance and clear the anchor.
The distance is capped at `48+`, as in the original HUD. The original coordinate
component is projected into vanilla custom data to preserve stack identity.
The generic companion measurement descriptor supplies the continuous crosshair
counter, released bead models and X/Y/Z outline from the actual client pick
(#1026). The action-bar confirmation remains available with a vanilla client.
Set `abacus.highlightColor=1,0,0,0.8` in the local client file
`config/quark-client.properties` for a red outline at 80 percent opacity.
The released default is `0,0,0,0.4`. Restart the client after changing it.

The highlight-color scenario passed all 45 real-client steps with the configured
`0xccff0080` fixture, including a normal held block and server restart. The
measurement regression passed all 132 steps with the released `0x66000000`
default; all six screenshots were inspected. See the client checklist for the
exact artifacts and report hashes.

All 18 Quark unit tests passed. Fresh `quark-abacus-02` on engine tree
`c08190672687e9776cee14916177a7b7cb44bb38` passed survival crafting and exact
ingredient debit, coordinate binding, both action-bar messages, restart,
independent stack markers, anchor clearing and item conservation. The first
run's gameplay assertions passed but its generic error check caught unrelated
Bedrock OIDC network failures; the rerun used the standard Quark gameplay
error check and passed. The #1026 regression passed the server scenario again,
all 19 Quark unit tests and all 132 real-client steps, including the resolved
bead model, live HUD and outline, reach changes, invalid picks, hand switching,
dimension changes and persistent reconnect. See the client acceptance checklist
for the pinned artifact evidence.

SHA-256: DLL `383528F9DA201845014EA19D260D236B69EFB0C71D37602B26868BFACB43C40D`,
MMC `43346BE361DF65E8E94B5B5C2B624470CC85F762650949A4457D8EBD8EA2153F`,
scenario `35D2F6BA7A0510E853609F5E74718C6F8917756C7D020BF81023F7EDCC347816`,
log `1160F9C1945A61D65C22CD842E447AD683418740183BA1296F9C9DDC5114ABFE`.

## Gold Bars and fortress generation (#835)

Gold Bars use the five vanilla iron-bar state properties and released Quark
recipe, loot and advancement data. The default-enabled Zeta structure rule
replaces nether-brick fences only while the natural `minecraft:fortress`
structure is being decorated, transferring compatible state properties.
Set `{"generateInNetherFortress":false}` in `config/quark/gold-bars.json`
before startup to disable generation without disabling the block or recipe.
Set `{"enabled":false}` to disable the entire module, including its recipe and
fortress replacements. Neither option retrofits existing terrain.

The acceptance fixtures in `tests/fixtures/quark-fortress-replacement`
use seed 20261120 and a placement-only datapack selecting start chunk
(67,16). A second datapack uses the same generator but a different
structure ID to check the scope. See the corresponding
`tests/scenarios/quark-gold-bars-fortress*.txt` files and
`tests/client/quark-gold-bars-fortress.txt`.
On the refreshed root tree `731640cac` (built from `429a7f246`, with identical
engine/API/Quark source) and engine `4b83fb337`, all five server scenarios
passed, including the two exact generated display IDs before and after
restart. The real 26.3 client passed all 39 steps with no render errors;
all three framebuffer captures were inspected and showed natural golden bars
in the fortress corridors. The merged engine `476bf69e3` has the identical
source tree. See [#835's acceptance report](https://github.com/devmogged/moddedMC-rust/issues/835#issuecomment-7417146421)
for artifact hashes and report paths, and the [matched worldgen benchmark](https://github.com/devmogged/moddedMC-rust/issues/835#issuecomment-7417522397)
for nine successful 256-chunk probes against the pre-change engine and the
candidate with the rule disabled/enabled. The probes found no clear
regression at their polling resolution.

## Ladders

`VariantLaddersModule` registers Zeta's ten non-oak vanilla wood variants.
`IndustrialPaletteModule` adds the iron ladder with metal break, place and hit
sounds and ladder step and fall sounds. Each variant uses the native ladder's
four facings, waterlogging, backing-block checks and climbing. The wood
variants keep the ladder material and use their plank sounds. Overworld wood
variants burn for 300 ticks. The release recipes include the four-ladder oak
alternative for the vanilla item. The vanilla `Oak Ladder` rename and the
ancient, azalea and blossom woodset ladders remain open.

`quark-ladders.txt` passed on engine `d5dc22ff5f3a`: four spruce ladders from
the released recipe, wet spruce and dry iron placement, mining and climbable
tags, spruce fuel at 300 ticks, crimson/warped/iron fuel controls, both placed
states after restart, and one exact ladder drop each when backing blocks were
removed. MMC SHA-256 `F4DC633B7807F714085B94FABBD8C159340944195991189FA7309AC9D883ACAD`.

## Leaf carpets

`LeafCarpetModule` adds carpets made from the eight vanilla tree leaves and
both azalea leaves in Quark 4.1-489. Two leaves craft three matching carpets.
They can sit on any non-air block and drop when their support disappears.
The visible outline is one sixteenth of a block high, and players can walk
through it. Another block can replace a leaf carpet. The released compost
chance is 20 percent, and the original models come from the local Quark jar.

The Ashen and five Trumpet variants use the same native registration,
selection, support, compost and loot paths as the vanilla variants. Disable
`leaf-carpets.json` to exclude the entire family and dependent recipe resources;
disabling `ancient-wood.json` or `blossom-trees.json` excludes only their own
carpets. Default overlap with Woodworks or Immersive Weathering suppresses the
leaf-carpet module. Every variant has one native block state.

`quark-tree-leaf-carpets.txt` crafts all six Quark-tree variants from two
matching leaves, checks the three-item result and exact ingredient consumption,
places each carpet in survival, checks all six after restart and verifies that
Ashen and Fiery Trumpet support removal drops one matching carpet.
The Java 26.3 `tree-leaf-carpets.txt` scenario passed all 63 steps, including
each released model, nonempty terrain geometry and empty collision before and
after restart. Both inspected screenshots show the six distinct leaf textures
over the stone floor.

## Wood building module switches

`wooden-posts.json`, `hedges.json`, `leaf-carpets.json` and
`variant-bookshelves.json` accept `{"enabled": false}` independently. The
module switches and parent woodset switches exclude the matching items and
dependent packaged recipes. `quark-wood-building-disabled.txt` checks the
four disabled families, surviving parent woodsets, crafting a vanilla
bookshelf from birch planks, and restart. The independent
`quark-wood-building-parent-disabled.txt` confirms that disabled Ashen and
Trumpet parent woodsets remove their building variants while vanilla families
and recipes remain available. `quark-wood-multipart.txt`,
`quark-leaf-carpets.txt` and `quark-bookshelves.txt` passed the default survival
and restart regressions. Hanging-sign/lantern support below posts and the dry
hedge plant-support rule still need their native support hooks; the whole
Hedges and Wooden Posts checklist rows remain open.

Reverification on root `182d115841`, engine tree `bc43ab47877d`: six server
scenarios and all five real-client scenarios passed: wood multipart 41/41,
woodset decor 53/53, bookshelf default rename 41/41, rename disabled 30/30,
and custom leaf carpets 63/63 (228 client steps total). The bookshelf name
assertions include saved player inventory after restart. Server SHA-256
`30708E7B7771F8AF57EC51BBAA295671CA18899A20F5FBC5B76AE479363E6C56`,
MMC `3E6EB92F526040CF04ED1F37150DBACC056722BBFE23004E8EF9A5C8D83612BC`,
DLL `389A46968E4B769F400DE7F4CC2AE06855989994E71DC35290435C9B7812BB38`,
tree-carpet client report `F19D95E252B02691C322655B1FA6C0BE767BBD8FB6F33392D5C396C1EC0D6453`.

## Chorus Vegetation

Set `radius` in `config/quark/chorus-vegetation.json` to change how far the
generator checks for End Highlands sources. The release default is seven
blocks, rounded up to one chunk. Zero disables generation. The host supports
radii up to 128 blocks.

## Assets and license

Use the original release jar via `MODDEDMC_ASSET_JARS` (or the host's local asset lookup). Do not
commit the jar or original model/texture assets. The port and its copied data are adaptations
distributed under Quark's CC BY-NC-SA 3.0 license; see `NOTICE.md` and `LICENSE.md`. Build the
`quark` crate as a standalone `.mmc` using the root workspace, without a Java Zeta dependency.

## First live evidence

`tests/scenarios/quark-compressed-blocks.txt` passed on server engine tree
`75ec520113e42752804291a689e672a3fbc49011` (Pumpkin `aa68b04f8f26c676e0ff1a10016b6fb8fab1ce5f`),
base `c79b1c50476398b2b45f77eada25ba53bf8fe7de`, seed `20261126`, ports 25660/25661.
The server logged 37 recipes, 19 loot tables and four tags, all 19 block registrations and
startup in 119 ms (fresh) and 52 ms (restart). This is an observed startup, not a benchmark.

| Artifact | SHA-256 |
| --- | --- |
| Native DLL | `761F177F96D7DA59261DA3C75040825787F37E38AB1F505C12A542682CCFAE66` |
| MMC | `A631FF5492CD1B6B31246B8180982069C6368E4BA4E0D3A5E78726C5B87E7492` |
| Server | `6FFE5BF06175F10DE2E7DC51A2F87004DE7DDE7035D94BF845965F6EF539B952` |
| Bot | `D72127D5ECFC47BAB0036FB0FE2030CA8650B72A4742907BBFD8EFFA4C4AE036` |
| Scenario | `A60FDA7DFB4F6C242957C123EDA664BD54FF682FD0B6DB196E3EEF3FC2F47E06` |
| Log | `AD9A64A09EFD306FE6B29A8CDD7278BD1D53EE5E3FC3B53ABB06B1CCAFBECA4B` |

## Auto-walk

Bind **Walk Automatically** under Quark in the companion's Controls menu.
The action starts unbound. Press it to start or stop walking, or press forward
to cancel. While walking, the companion enables auto-jump when step height is
below one block. It restores the previous auto-jump setting on stop or disconnect.

The default HUD label is **Auto-Walking** at height 10. In the client's
`config/moddedmc-player-actions.properties`, set `quark\:auto_walk.drawHud=false`
to hide it or `quark\:auto_walk.hudHeight=10` to set its vertical position.

## Double door opening

A survival use on a manually operable door also opens or closes a matching
opposite-hinged door. The adjacent door must have the same block type, facing
and open state. A matching stacked fence gate below the clicked gate takes
priority over one above it. Sneak-use and blocks in `#quark:non_double_door`
bypass pairing.

`config/quark/double-door-opening.json` accepts `enableDoors` and
`enableFenceGates`. Both default to true.

## Trowel

Right-click a block with the Trowel to place a block selected from the hotbar.
The saved seed controls the ordered selection, and the selected block stack and
Trowel state settle in one transaction. Creative preserves the selected stack.
The native placement path covers ordinary vanilla blocks, logs, slabs, stairs,
doors, barrels and shulker boxes.

The startup settings in `config/quark/trowel.json` are `enabled` (default true)
and `maxDamage` (default zero). A positive value enables wear on successful
survival placement. The released item has 255 durability.

## Simple Harvest

Right-click mature wheat, carrots, potatoes, beetroot, nether wart or cocoa to
harvest and replant in place. Cocoa keeps its facing. The server rolls native
loot with the held tool and reserves one matching seed or crop item. Direct
harvest honors the `quark:simple_harvest_blacklisted` block tag.

The released regular hoe harvests up to one block away in X/Z; a diamond or
netherite hoe reaches two blocks away. The optional
`config/quark/simple-harvest.json` accepts `emptyHandHarvest` (default true),
`regularHoeRadius` (default 2) and `highTierHoeRadius` (default 3).
The radius is the width from center through edge and accepts 1 through 5.
Right-click harvesting uses the released default of no durability cost.

## Environmental block tweaks

Magma preserves concrete powder directly above it even when water touches the
powder. Dry living floor coral fans can be placed on cactus and stay alive while
the cactus supports them. Set `enabled` to `false` in
`config/quark/magma-keeps-concrete-powder.json` or
`config/quark/coral-on-cactus.json` to disable either tweak at startup.

`config/quark/improved-sponges.json` controls `enabled`, `maximumWaterDrain`
(default 256, range 64?65,535) and `maximumCrawlDistance` (default 10, range
6?255) at startup.

## Anvil tweaks

Netherite tools and armor use diamonds for anvil material repairs. In
`config/quark/diamond-repair.json`, set `enabled` to false to restore the
vanilla materials, or supply `repairItemChanges` as a list of
`"item=material,material"` entries. `unrepairableItems` disables material
repairs for those items even if they have replacement ingredients. Entries
with only unknown ingredients leave the vanilla materials available.

Renames with an empty right slot and applications of items in
`#quark:cosmetic_anvil_items` preserve the anvil. Survival operations still
use the normal items and experience. In
`config/quark/no-durability-on-cosmetics.json`, `allowCosmeticItems: false`
keeps the rename exemption and restores wear for tagged items. Set
`enabled` to false to restore wear for both. Both files are read at startup.

## Slabs to Blocks

Place two matching slabs in any two crafting slots to recover their source
block. Quark derives the source material from the active three-wide slab
recipe and refreshes it when the server reloads datapacks. A regular
crafting recipe for the same input takes precedence. Set `enabled` to false
or add slab item IDs to `bannedSlabs` in `config/quark/slabs-to-blocks.json`.

## Villagers follow emeralds

Villagers follow players holding an emerald block in either hand. Set
`{"enabled": false}` in `config/quark/villagers-follow-emeralds.json` to
disable the temptation goal.

## Crab shell brewing

Crab shells brew awkward potions into Potions of Stability (Resilience), or
water bottles into mundane potions. Redstone extends Resilience from 3 to 8
minutes; glowstone makes it level II for 90 seconds. Gunpowder and dragon's
breath produce splash and lingering variants. Resilience adds 0.5 knockback
resistance per level; the server saves the effect and the companion projects
the released icon. `config/quark/crabs.json` controls `enableBrewing` (true by
default).

Survival `quark-resilience.txt` and the existing `quark-crab-items.txt` passed
against server engine tree `62ddeea917e749cf4e463b0de6505bad461e4e13`
(Pumpkin `0cffda3cdb54c1c1bdd241cad2fe538a3b55d5b2`), including restart.
Java 26.3 `tests/client/quark/resilience.txt` passed 47/47 steps: actual
brewing, the Potion of Stability tooltip, drinking, the 0.5 attribute before
and after restart, and the released HUD/inventory icon. The report's render
error assertion passed. Player saving is explicitly enabled in the fixture.

| Artifact | SHA-256 |
| --- | --- |
| MMC | `37B3665A2532C80F0CAFBD71F2E2C08D611FDA44A3549883053A97F9FC3ED0B7` |
| Server | `7F246301C4C4AF4FE93960ECCF20B49617B038784C817A66FF6657D39F906826` |
| Survival scenario | `8CF05637C1CB6524DAA4556B0B59D0A382336A70FF39422FAEB3D4613EA622A6` |
| Client scenario | `B4910D9BEFFBC08D3552F9B58FD57810A3D3FA150FE470E11F7A3DA6375D5F6D` |
| Client report | `21A3B42C177E5A9B2F13AD7B6112F88EEBBC76809DC18D3DB7DA63BE3A21917E` |

Extended and strong potion naming/tooltip parity, actual splash/cloud
application, effect advancement modifications and crab entity acquisition
remain follow-ups.

## Optional Oddities hide catalogue

The Java release gates Oddities behind the separate `quarkoddities` add-on.
The native port recognizes that packaged mod ID, or an explicit opt-in via
`config/quark/oddities.json` containing `{"enabled":true}`. Without either,
the optional hide content and its data are excluded. The backpack module's
`config/quark/backpack.json` accepts `enabled` and `enableRavagerHide`, both
defaulting to true within enabled Oddities.

The source registers rare ravager hide and bonded ravager hide, with the
release's nine-to-one compression and reverse recipes, block loot, material
and fire properties. Natural ravager drops use additive entity-context pools
and the release's Fortune calculation (not Looting), with configurable
`baseRavagerHideDrop` (default 1) and `extraChancePerLooting` (default 0.5).
The native pool limit bounds the total at 4096 items. Backpacks and the other
Oddities mechanics remain unfinished. The catalogue, acquisition and disabled
server scenarios passed on the integrated pack; Java 26.3 passed 26/26 steps
and rendered the released bonded-hide block and rare held item before and
after restart.

## Tiny Potato

Oddities opt-in and the release Botania overlap rule gate this block.
`config/quark/tiny-potato.json` supports `enabled` and
`neverUseHeartOfDiamond`; the Stonelings module selects the heart recipe
unless the latter option is true. The block stores six independent
single-item face slots, uses the player/block transaction interface for
exchanges and inventory overflow, and preserves item components across
placement, replacement and restart. Comparator output follows the
release's six-slot container. Petting emits hearts and awards the pat
advancement via the native manual-award interface; named sounds and
child messages follow the reference.

Automation follows Zeta's all-slots, all-faces container semantics:
insertion chooses the first empty slot, and extraction checks the exact
stored item. Native hoppers and droppers use the mixed durable transfer
interface; hopper minecarts use the native output planner. The shared
input dispatcher preserves the chute's existing insertion path.
The automation scenario is `quark-tiny-potato-automation.txt`.

The body uses an invisible, waterloggable carrier with the
release's exact logical shape and 65 named display models from the local
jar. Unknown names use a client-local Halloween/default/angry fallback;
the release's two-bounce 20-tick pat/random jump drives body and attached
item transforms together. Standard enchantment glint and release face
offsets are projected via transient displays; they are refreshed on
load, external NBT changes, placement and committed inventory changes.
Named and angry items use the release models in the companion. Named
placed potatoes carry a transient crosshair-only label, including the
Pahimar and Soaryn subtitles. The colored rune projection selects all 18
released glint textures through the 26.3 item material pipeline, with
separate colors for simultaneous held and placed potatoes. The item
migrates legacy anger markers without losing unrelated data,
selects the released angry item translation and persists the 17-step
name easter egg in player inventory slots using exact slot comparison.
The inventory scenario is `quark-tiny-potato-item.txt`. The same normalization
now runs on native block-item ground ticks (#2472), with passing assertions
for angry and calm stacks, count, unrelated data and an unrelated item.

Validation on server source `24e79ba4dc` and engine `39f68902d` (identical
tree to merged engine `14b5044f2`): Quark 36/36 unit tests, strict Clippy,
and all eight Oddities survival scenarios passed. These cover opt-in,
hide acquisition, both potato recipes, survival attachment exchange and
restart, name/anger normalization, and journaled hopper insertion and
extraction including disabled hoppers, vanilla regression and exact
component conservation. Client source `b75d6de624` passed 95/95 Tiny Potato
steps and 26/26 hide steps. Inspected captures show the targeted name,
invisible Soaryn body and its subtitle, no off-target label, separately
colored held and placed glints, saved diamond attachment, heart and child
action-bar message. The tooltip reads `Angry Potato` and render diagnostics
are empty. The full reports and artifact hashes are recorded on #2092.

| Artifact | SHA-256 |
| --- | --- |
| Quark MMC | `39DF979D907A0283813D297C8B4A7753B5B3A995E1F225AC090B535A1B2EB887` |
| Server | `52B1FA06EED04A2198B41BABF464C5D359C63101FE0A603B0F57F042739A0A3D` |
| Automation log | `724EC4D913E0EC91A83ACCAC8E6A854BF9E23EDEA888B04EC0D467F2FB6765DE` |
| Tiny Potato client report | `59EAAB30A80CE0619AB766ED07063E5408D9CD6006FBB451BFC273650D6593F2` |
| Hide client report | `AA5E0B640817E1EDA7D672ECCE6BAB397A295FA489A7FDC4958C0C6E0F644876` |

Three additional survival scenarios passed against the same hashed server
and MMC: `quark-tiny-potato-dropper-comparator.txt` verifies waterlogged
placement and restart, exact comparator outputs 0/3/5, and two marked-item
dropper transfers; `quark-tiny-potato-minecart-journal.txt` forces crashes
before and after transfer commit and twice before retirement, recovering one
marked diamond without duplication; `quark-tiny-potato-overflow.txt` verifies
the displaced marked diamond drops exactly once when all 36 inventory slots
are occupied and persists alongside both emeralds and 2240 cobblestone.

| Additional scenario log | SHA-256 |
| --- | --- |
| Dropper/comparator | `461B0AE85C3FDF8846855BC66586AF220455B9E9591833D8AF80C83910FDE8A0` |
| Minecart journal | `2DFA020894FEDA8C08D3A7407458395E0D4531115C287657B2BCCEFE1EA1D2A2` |
| Overflow | `53C755D517FD1DC901D6295A9CB5595E94F304920908F5E767F3BD7F919385C6` |

The isolated Java 26.3 `tiny-potato-sounds.txt` scenario passed all 33 steps,
including observed playback of the three release named sounds, one occurrence
each, and no render errors. Report SHA-256:
`54ACB0888CBDEE3B73D601A1FA74B9F2C4AD1A7025482EA283381868C0129C33`.

Contributor hats use the authoritative profile and the server's
`config/quark/contributors.properties` snapshot, read at registration and on
login. Positive tiers permit only the head slot. Missing/zero/negative tiers
do not permit equipment; the potato remains usable as a normal block item.
Automatic refresh of the release's official HTTPS contributor list remains
open in #2474; the local snapshot is the deterministic offline path.

The two-profile survival scenario passed on source `7c73634db2` / engine
`090361a78`: refused air-use, number-key swap and shift-click for the zero-tier
player, preserved both marked potatoes, equipped one of two potatoes for the
positive-tier player, and retained its exact component across restart. The
isolated Java 26.3 positive-tier scenario passed 41/41 steps, including the
named Bob head model and blue glint; the screenshot shows the potato above
the player's head with the remaining potato in hand. The denied-profile
scenario passed 27/27 steps, including client prediction correction.

| Hat acceptance artifact | SHA-256 |
| --- | --- |
| Server | `BB48043AEB94B64A63FF6E7005FF1C72FC079BD9269FF66A73B4DB0197C772FD` |
| Quark MMC | `0794C814EB1B6EFD94514BC46A3D89A3BB57651019B2CBE84C6370F8852E3498` |
| Two-profile survival log | `72F02F696114C24785A81B8A2CBF44C10B7E18BDE66D99D7954FA4B6FCF1ACD9` |
| Eligible client report | `4917493943E3A93B78D5335C4FE465C63AE21ABBD2162BCA86FA52037C3B0A17` |
| Denied client report | `FB88692E900FBC84FD3AB4D01564067FB0F8A6905CF758319EF07635D15A1531` |

Other Oddities modules and compatibility remain tracked in #2092.

## Totem of Holding

The release's optional module uses the same Oddities opt-in. Its native
settings are in `config/quark/totem-of-holding.json`: `enabled` (true),
`darkSoulsMode` (true), `enableOnPK` (false), `destroyLostItems` (false),
`allowAnyoneToCollect` (true), and `dropAllItemsOnHit` (false).
The death archive owns exact saved stack images. A journaled publication
projects the archive's stable UUID as a selectable native actor; a later
player punch transfers the first three to six stacks (or all by setting).
The equipment and inventory transaction preserves components, with owed
overflow retained until its durable ground publication. Empty eligible
deaths supersede the prior actor without claiming a nonexistent drop batch.

The exact integrated build (`757d83e86e`, engine `247b913c9`) passed
`quark-totem-of-holding.txt`, `quark-totem-settings.txt`, and
`quark-totem-journal.txt`. These cover death capture without vanilla drops,
one actor across restart, a real attack packet, exact marked stack and
equipment recovery, empty-death supersession, PvP opt-out/opt-in, owner-only
access, full-inventory overflow and cursed helmet replacement. The journal
scenario interrupts before and after commit and twice before retirement;
recovery leaves exactly seven marked diamonds in the player's inventory,
no totem and no ground item.

| Totem survival artifact | SHA-256 |
| --- | --- |
| Server | `EA80B923F5D2D711DBD2FBD0E06D718D6430EE505EE937B714AA0EF282AE7D66` |
| Quark MMC | `E5EB4EE96880FC54416722187D555EDCB400B13781B560F4F05B4487FEE35729` |
| Default scenario | `91F7C9EBD2C75B70EDA3EF500F02D52C9F4C305790E9B83CB38DD845152C3842` |
| Settings scenario | `FC6A73F937E1D1044159F48AFC74806AD345C29AEDF7FC46819BC1990D7B2024` |
| Journal scenario | `3CD671DE51C7A3CB1839E17C1D5D109D5C2E94D28D938AACF0FA5C2D135D5E64` |

The isolated Java 26.3 `quark/totem-of-holding.txt` scenario passed 55/55
steps on the same artifacts. Inspected captures show the release sprite,
portal particles, the targeted owner name (absent off target), recovery
particles and restored equipment while the actor rises. The harness
observed three damage-indicator and three enchanted-hit particles, exact
helmet and shield damage, and removal of both actor and display. No render
errors were reported. Report SHA-256:
`6DFE2FB5BC2A4C42D98C0CE657E43DB3D573C939CC3C87ED253836C63B50DA5B`.

External Curios accessory recovery remains tracked in #2092; the pack has
no native Curios inventory provider yet.

## Spawner Replacer

The experimental module is disabled by default, matching `SpawnerReplacerModule`
in Quark 4.1-489. Set `config/quark/spawner-replacer.json` to
`{"enabled":true,"replaceMobs":["minecraft:spider,minecraft:skeleton"]}`
to enable it. Entries use registry IDs; unqualified names use the vanilla
namespace. Malformed or unknown pairs are ignored, and the last valid pair
for each original entity wins. `moddedmc reload` reloads the configuration;
malformed JSON retains the previous valid settings. The change runs before
ordinary block spawner ticks, preserving their other parameters and publishing
the target through the normal block-entity update and save path. Trial and
minecart spawners are unaffected.
