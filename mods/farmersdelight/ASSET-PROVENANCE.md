# Farmer's Delight 1.21.1-1.3.4: bundled pie artwork

## Verify the pie artwork in a normal build

The sixteen whole and sliced pie models use two bundled textures. Build the mod
normally; no upstream JAR, asset overlay, or download is required for these
files. Verify both the archive and the ZIP downloaded from an isolated server:

```powershell
pwsh -File scripts/pack-mod.ps1 -Crate farmersdelight -OutDir cache/fd-pack
python -B mods/farmersdelight/stage_release_assets.py --verify cache/fd-pack/farmersdelight.mmc
# Replace the example with the exact ZIP delivered to the client:
python -B mods/farmersdelight/stage_release_assets.py --verify 'cache/resource-pack-<hash>.zip'
```

Each check requires all sixteen model references and the exact pixel files. The
native archive must contain the root `LICENSE.md`; the client ZIP must contain
those notice bytes under `assets/farmersdelight/moddedmc/notices/`. This is not
itself a rendering test. The Linux or Windows real-client pie scenario verifies
what the player actually sees.

**Source and credit.** The [original Farmer’s Delight assets](https://github.com/vectorwing/FarmersDelight/tree/dd8b9b0bfec916a2da88a6d64e3a37f4a02c3259/src/main/resources/assets/farmersdelight/textures/block)
are licensed under the [included MIT notice](LICENSE.md), copyright 2020
vectorwing. Both PNGs are unmodified and match the corresponding files in the
[pinned NeoForge 1.21.1–1.3.4 release](https://modrinth.com/mod/farmers-delight/version/XTVZDOol):

| File | SHA-256 |
| --- | --- |
| `pie_side.png` | `0f88aa89c706e035d94ff18dc9cb8ce3a97907f9989465930151c1bccb9f1f07` |
| `pie_bottom.png` | `e078e3c2949f8e79d00f1bdc3f209c84b8a699bc5b7dc4a5419f2c76e025606d` |

For an independent comparison, pass your pinned local JAR before `--verify`.
The older `--out` option stages only missing files and produces an empty overlay
when both are already bundled. Keep the JAR, generated ZIP and native binary
out of Git. Run `python -B mods/farmersdelight/tests/test_pie_assets.py` for
offline regressions.
