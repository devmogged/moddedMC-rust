# Review additive loot from a Java release

Start with the release's global NeoForge modifier list. A modifier file on disk is not a registration. The reader requires an additive list, one exact target table, and a local subtable with one plain item roll. It records the load flag, excluded tool enchantment and quantity function order. Replacements, arbitrary conditions, other table contexts and unsupported functions stay under review.

NeoForge's [1.21.1 add_table implementation](https://github.com/neoforged/NeoForge/blob/1.21.1/src/main/java/net/neoforged/neoforge/common/loot/AddTableLootModifier.java) rolls the subtable separately and appends the stacks to the original loot. It does not add another weighted choice inside the original pool. This source check does not decide which mods are loaded or a flag's live value.

```powershell
$jar = "cache/port-jars/Quark-4.1-490.jar"
python scripts/port_loot_injections.py $jar --check tests/fixtures/port-import/quark-glass-injections.json --native-data mods/quark/resources/data
```

Quark declares 17 glass injections: plain glass and all 16 stained colours, no panes. The glass_shard flag and an inverted Silk Touch check gate one shard roll. The functions set a count of two to four, apply the Fortune bonus, clamp to one through four, then apply explosion decay. All 17 selected definitions match the current native data tree. The cached 4.1-489 and 4.1-490 releases match these source routes and function order after SHA-512 verification. The Sniffer injection file is unlisted and this reader gives it no credit; it does not inspect separate Java registration.

The [earlier additive glass scenario](../tests/scenarios/quark-glass-shards-additive.txt) is a replay candidate for clear glass, stained glass, Fortune, Silk Touch and reload. It does not test all 17 definitions or prove 4.1-490 gameplay and explosion behavior.

## Review an external codec before treating its JSON as additive loot

If a modifier names another mod's codec, an extra table-looking field is not proof that the provider decodes it. Supply the already cached consumer and provider JARs from an exact reviewed pair. Both SHA-512s are in the receipt; the Veggies pin also comes from the [four-release lock](../tests/fixtures/port-import/four-releases.lock.json).

```powershell
python scripts/port_loot_providers.py $veggiesJar $farmersDelightJar tests/fixtures/port-import/veggies-additive-loot-provider.json --check
```

The reviewer uses the existing JDK 25 class-file reader without loading the release classes. It checks the required NeoForge dependency, literal codec ID in the global loot modifier serializer registry, and attachment of that registry to the common mod bus on every supported constructor return path. It follows the registered supplier to a single required loot-table ResourceKey and directly forwarded constructor. Its supported runtime shape is a positive Boolean supplier gate: delegate to NeoForge's additive implementation on true, return the input loot unchanged on false. This is static evidence, not a live configuration or a successful reload.

Veggies Delight 1.9.3 declares Farmer's Delight `[1.3.1,)` as required. Against the pinned Farmer's Delight 1.3.4 build, all nine `farmersdelight:add_loot_table` definitions use `lootTable`, whereas the provider requires `table` and gates application on `GENERATE_FD_CHEST_LOOT`. The provider's 14 own listed definitions are field-matching controls. Five other Veggies definitions use `farmersdelight:pastry_slicing` and are a separate unreviewed codec. The reviewer neither aliases the wrong key nor lowers any modifier, recipe, or loot pool. A changed release pin, lifecycle, schema or guard requires new evidence; another installed provider version is outside this proof.
