# World converter

`moddedmc-world-converter` copies a stopped world to a new directory and converts its terrain and entity region files. It copies player data, POI, datapacks, and other world files. The destination appears after the conversion succeeds. The original world stays available if a conversion fails or is interrupted.

Build `-p moddedmc-world-converter --profile pack` from `engine/` through the shared build gate. The command takes a target format followed by the source and destination paths.

```powershell
moddedmc-world-converter.exe pump 'C:\Minecraft\vanilla\world' 'C:\Minecraft\native\world'
moddedmc-world-converter.exe anvil 'C:\Minecraft\native\world' 'C:\Minecraft\export\world'
```

The CLI writes JSON lines to stdout. A progress event gives the relative region path and counts of completed regions and chunks. The final line contains a result on success or an error on failure. A caller can use the process exit code and final event to decide whether to offer the destination in the app.

```jsonl
{"event":"progress","progress":{"region":"dimensions/minecraft/overworld/region/r.0.0.mca","regions_done":1,"regions_total":3,"chunks_done":64}}
{"event":"result","summary":{"format":"pump","regions_converted":3,"chunks_converted":192}}
```

The library entry point is `moddedmc_world_converter::convert(source, destination, format, progress)`. The progress callback can return an I/O error to cancel before the destination is published.

Importing Anvil preserves the original NBT records, including heightmaps and tags outside the native chunk model. Exporting a chunk saved in the native binary layout writes the block-state palette in the Java 26.3 representation. The converter stops if it detects native block states unavailable without the pack registry. Support for exporting worlds that depend on custom registries remains open.
