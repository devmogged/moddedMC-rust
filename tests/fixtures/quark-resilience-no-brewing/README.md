# Future disabled-brewing Resilience receipt

This is a source-qualified readiness fixture, **not an actual recorded game run**. Keep the existing `tests/scenarios/quark-resilience.txt` enabled-brewing scenario as a separate acceptance control; this one checks the already-enabled Crabs module with only `enableBrewing:false`.

Use an exact matching updated native server, bot and Quark .mmc on Minecraft 26.4.1 in a fresh, isolated, retained run directory. Use the ordinary PowerShell scenario runner with packaged-assets-only mode for `tests/scenarios/quark-resilience-no-brewing.txt`, with `target/mods/quark.mmc` staged from the exact product. Do not use a user save or production server. Record matched artifact hashes, actual independent scenario PASS, normal process exits, and the complete retained log.

The fresh survival actor must start with no Resilience and attribute 0. A direct ordinary server effect command then applies `quark:resilience` for 600 seconds at amplifier zero, without a potion or brewing action. Current d067 server-native status registration installs the command resolver; logical effect ID and duration are written in active_effects, with zero amplifier omitted. The conditional markers verify that exact typed identity/level and the absence when cleared; raw ID and positive Int duration plus attribute value 0.5 are required. Save and normal stop, then join the same retained world without applying the effect again: exact ID and attribute 0.5 must survive, with a positive non-increased duration. A direct clear then requires no effect and attribute 0. Both boots separately require the existing unknown-item refusal for shell. This does not assert actual potion recipe lookup, external datapack application or advancement criteria; it explicitly checks only the server's direct custom effect independent of the disabled brewing shell, and leaves actual gameplay/GUI elsewhere held.

After an **actual successful** paired run:

```
python tests/fixtures/quark-resilience-no-brewing/verify.py <retained-run>
```

Keep the actual conditional scenario outcome and artifact receipts alongside the raw checker. It requires identical package SHA across two normal boots, exact retained config bytes, ordered typed identity/duration/attribute and shell refusal windows, save acknowledgements and no forbidden server/stop markers. This is supplementary raw verification, not a standalone runtime/exit or timing guarantee. Nothing here has executed an effect, paid inventory action or game.
