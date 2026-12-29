# Future Quark rune chest pool receipt

**This is an authored readiness fixture, not an actual recorded game run.** Source CI and the synthetic checker test do not qualify runtime acquisition, ordinary vanilla chest loot odds, recipe-book UI, or whole-rune parity.

The three scenarios are intended for **separate fresh disposable directories** with the exact same matched native host, bot and Quark .mmc package on Minecraft 26.4.1 / DATA 129.0. Keep the source and captured binaries/package hashes. Use the ordinary PowerShell scenario runner with its packaged-assets-only mode, retain each run and require its actual independent successful outcome and normal stop. Do not run against a user world, a production server, or a previously reused run directory; these deliberately override four standard chest loot table keys in the isolated world's authored datapack.

Scenario names: `quark-rune-chest-pools-default.txt`, `quark-rune-chest-pools-selective.txt`, `quark-rune-chest-pools-disabled.txt`. Stage the exact updated `target/mods/quark.mmc` for all three, using distinct clean run roots. All three explicitly disable Ancient Tomes, which otherwise competes in the Simple Dungeon pool.

| Arm | Dungeon | Nether | Jungle | Desert | Unrelated control |
| --- | --- | --- | --- | --- | --- |
| Default | rune + marked stick | rune + marked stick | rune + marked stick | rune + marked stick | marked stick |
| Selective (weights 0, -5, 4, 6) | marked stick | marked stick | rune + marked stick | rune + marked stick | marked stick |
| Module disabled | marked stick | marked stick | marked stick | marked stick | marked stick |

Each table has an intentionally inert zero-weight empty entry in its first pool and one independently marked stick in its second pool. On a successfully loaded named table the exact sole positive native template addition is deterministic, so no loot odds assumptions are involved. The unique synthetic second-pool item-name translation string identifies each actual authored override rather than a stock-table result. The current engine's set_name item_name path serializes it as `components."minecraft:item_name".translate`; the raw checker requires it. The unrelated synthetic table is also under `minecraft:chests/`.

Each independent scenario stages the exact config and data pack, makes five separated pending chests only in its synthetic arena, opens each once with the real bot, and tests unrolled-to-rolled transition, exact list cardinality, logical rune identity or absence, raw item IDs/counts and each sentinel. It never picks up or moves the generated contents, does not assume randomly selected chest slots, and does not overwrite chests after opening. Save/flush and normal stop then a second boot in the same disposable world must preserve the same exact observations. Both server-stop failure families are rejected. The receipt checker also reads full retained output including bot cleanup and requires exact same package SHA across all six boots, ordered raw readouts, normal stop receipts and config/data-pack bytes.

After **actual successful** runs, verify the retained directories (in this order):

```
python tests/fixtures/quark-rune-chest-pools/verify.py <default-run> <selective-run> <disabled-run>
```

Keep each actual scenario pass, raw logs, process exit status, package/host/bot/source hashes and independent review. The checker is supplementary to the actual conditional scenario and matching artifacts, not a standalone claim of execution, payment, broader chest custody, natural loot or visual parity. No protected media or original resource payloads are used; all staged loot JSON is newly authored inert test data.
