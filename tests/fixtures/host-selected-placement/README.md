# Selected crafting placement fixture

Build the standalone probe through the machine build gate using the worker's target directory:

```powershell
& ..\build.ps1 cargo build --manifest-path tests\fixtures\host-selected-placement\Cargo.toml
New-Item -ItemType Directory -Force target\fixtures | Out-Null
Copy-Item "$env:CARGO_TARGET_DIR\debug\host_selected_placement_fixture.dll" target\fixtures\
& tests\fixtures\host-selected-placement\pack.ps1 -Library target\fixtures\host_selected_placement_fixture.dll -OutDir target\fixtures\host-430\mods
```

The server scenario stages the recipes as a removable world datapack and verifies that previously enumerated and discovered recipes become unavailable on removal. Discovery covers a shaped recipe with an item tag and holes, shapeless ingredient order, repeated vanilla planks in the stick recipe, exclusion by serializer tag and source ID suffix, exact saved candidate components, and invalid or ambiguous inputs. The real-client scenario packages the same recipes and tags as built-in mod data, submits both probe commands through the actual chat screen, and checks the unchanged player inventory. Neither fixture changes the default crafting selection. Run `tests/scenarios/host-selected-placement.txt` with the matching server/bot and `tests/client/host-selected-placement.txt` with `--subject-mods target/fixtures/host-430/mods`.
