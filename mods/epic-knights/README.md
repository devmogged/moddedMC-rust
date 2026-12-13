# Epic Knights local build

The native crate targets [Epic Knights 10.18](https://modrinth.com/mod/epic-knights-shields-armor-and-weapons/version/Vdzcp58k).
The release is All Rights Reserved. Keep the original JAR, generated resources and resulting package local.

Install the prepared `.mmc` on the Rust server. Players use Minecraft 26.3 with Fabric and the moddedMC companion. The server supplies the models, sounds and item data. NeoForge 26.1.2 is only needed to run the original release for comparison.

The package includes the release's German, English, French, Japanese, Polish, Russian and Simplified Chinese translations. Names, equipment descriptions and numeric tooltips follow the client's language. Custom names take precedence. The language scenario uses an isolated German client and also checks the English fallback for an untranslated item.

The companion's **Server Mods** Creative tab lists the 459 visible items in the original search order. The medieval bag and cat ears stay out of Creative. The original release has no inventory model or English label for cat ears, so the port uses a plain fallback icon and readable name. The heater shield's inventory icon shows its outer face. In first person the player sees its wooden back, grip and rim. The shield profile scenario shows both sides next to a vanilla shield.

Run the following from the repository root with Python 3.11+, JDK 25 and an isolated 26.3 client cache containing `client.jar`, `26.3.json` and `libraries/`. Set `JAVA_HOME` to the JDK directory. Adjust the two paths to the local copies.

```powershell
$env:EPIC_KNIGHTS_RELEASE_JAR = (Resolve-Path 'cache/epic-knights-10.18.jar').Path
$env:MMC_CLIENT_CACHE = (Resolve-Path 'cache/client-26.3').Path
python mods/epic-knights/prepare-resources.py $env:EPIC_KNIGHTS_RELEASE_JAR
if ($LASTEXITCODE) { throw 'Epic Knights resource preparation failed' }
.\scripts\pack-mod.ps1 -Crate epic-knights
python -m unittest discover -s mods/epic-knights -p test_prepare_resources.py -v
```

Prepare resources before packaging a fresh checkout. The packer includes only files present in the crate. The importer checks the JAR's SHA-512 before loading model classes and writes generated files under ignored resource paths. To match a custom server configuration, pass `--profiles <path-to-profiles.txt>` when preparing resources and rebuild the package.

The default profile supplies 450 original recipe IDs and three native crafting finishers under `epic-knights`. Tin, silver and bronze ingredients require a mod or datapack that supplies the matching conventional tags. Recipe presence alone does not establish that a player can craft the output.

Minecraft 26.3 picks white wool slabs by default for three white wool blocks in a row. In BUJA, use Polymorph to select `magistuarmory:woolen_fabric_from_wool` for four fabric. The release's string recipe also works standalone.

The banner and decoration recipes accept equipment registered by other mods. A chest item can take a surcoat and a body item can take a caparison. If `enableSurcoatRecipeForAllArmor=false` in `config/epic-knights/general.txt`, only Epic Knights chest armor takes a surcoat. The recipes use the registered equipment slot even if a stack has been renamed or damaged.

Run `tests/scenarios/*epic-knights*.txt` and `tests/client/epic-knights-*.txt` against the prepared package. Build Polymorph for the wool selection scenario and Legendary Monsters for the cross-mod armor scenario. The optional-metal fixture supplies test-only tag members and never enters the package.

To generate Survival crafting checks for the standalone grid recipes, use the [release importer](../../docs/PORT-IMPORT.md). Keep its generated scenarios local. The white wool case needs the separate Polymorph selection described above.

```powershell
python -B scripts/port_jar.py $env:EPIC_KNIGHTS_RELEASE_JAR --port mods/epic-knights --select "magistuarmory/recipe/*" --craft cache/epic-survival.txt --partial --json
```

## Comparing the two clients

The [Windows reference adapter](../../reference-client-testkit/neo-26.1/README.md) runs the pinned original on an isolated client and server. It can generate inventory assertions for all 461 items from the original client's live registry. Run those alongside the checked-in presentation, Creative, configuration and optional-metal scenarios. The adapter and the original mod stay out of the deployed pack.

## Release parity checks

The comparison uses the listed stable release `Vdzcp58k`. Several downloads share the version number 10.18, so the importer also checks the archive hash. The 26.3 beta builds are outside this comparison.

| Release source | Rust implementation | What the checks cover |
| --- | --- | --- |
| `ModItems`, `ModCreativeTabs`, `ArmorTypes` | [Catalog](src/catalog.rs), [armor](src/armor_catalog.rs), [importer](prepare-resources.py) | Live registry IDs, visible Creative order, inventory models, localized tooltips and durability |
| `CommonEvents`, `MedievalWeaponItem`, `MedievalShieldItem`, `LanceItem` | [Combat](src/combat.rs), [equipment](src/lib.rs) | Offhand penalties, laceration, mounted poses, incoming damage, wear and block sounds |
| `MedievalCrossbowItem`, `PaviseBlock`, `PaviseBlockEntity` | [Ranged profiles](src/lib.rs), [placed shields](src/pavise.rs) | Loading and firing, placement, obstruction, retrieval, patterns and restart |
| `HeraldryRecipe`, `ArmorDecorationRecipe`, `DecorationRemoveRecipe` | [Heraldry](src/heraldry.rs) | Survival crafting, renamed and damaged stacks, other mods' armor, multiplayer recovery and persistence |
| `GeneralConfig`, `MobEquipmentHelper`, `ModLoot`, `ModMerchOffers` | [Settings](src/config.rs), [mob equipment](src/mob_equipment.rs), [loot](src/loot.rs), [trades](src/trades.rs) | Profile overrides, disabled mechanics, mob gear across restart, loot tables and merchant offers |

The recipe sweep exercises one valid input combination per recipe. It does not enumerate every combination of dye colors, enchantments, third-party tags or server settings.
