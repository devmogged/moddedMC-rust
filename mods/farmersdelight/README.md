# Farmer's Delight 1.21.1-1.3.4

## Include the pie artwork in a local build

The sixteen whole and sliced pie models share two textures that are not in the
source tree. A server-only build still loads, but the host substitutes its
placeholder on the sides and bottoms. Start from the repository root with the
[pinned release](https://modrinth.com/mod/farmers-delight/version/XTVZDOol)
in the ignored `cache/` directory. The helper verifies `module-lock.json` and
accepts only the two missing dependencies traced by the shared art importer.
See the port's [MIT notice](LICENSE.md).

```powershell
$jar = 'cache/FarmersDelight-1.21.1-1.3.4.jar'
python -B mods/farmersdelight/stage_release_assets.py $jar --out cache/fd-pies.zip
pwsh -File scripts/pack-mod.ps1 -Crate farmersdelight -AssetPack cache/fd-pies.zip -OutDir cache/fd-pack
python -B mods/farmersdelight/stage_release_assets.py $jar --verify cache/fd-pack/farmersdelight.mmc
```

Choose a new ZIP name for a new run. Do not commit the local JAR, ZIP or package.
After starting an isolated server with that package, run the same `--verify`
command against its actual `cache/moddedmc/resource-pack-<hash>.zip`. This
checks both the model references and texture bytes, not just the presence
of files in the build. It does not replace a visual check with the client.

Run `python -B mods/farmersdelight/tests/test_pie_assets.py` for the
offline checks. No downloaded assets are needed for those.
