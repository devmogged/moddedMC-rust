# Neutral logical filled-map colors (#2699)

Two states of one logical block share the physical stone template and stock
stone model but declare different vanilla map palette entries: red and blue.
The loaded native surface probe and real stock map raster must use the
logical map color rather than stone or the issued leaf carrier. The adjacent
ordinary red concrete, blue concrete, stone and Jungle leaves are independent
stock controls. No external assets or third-party client are needed.

Build one synthetic module and use the existing portable packer:
```
cargo build --locked --release --manifest-path tests/fixtures/host-logical-map-colors/Cargo.toml
python scripts/pack_mod.py -c abi_map_colors --manifest-path tests/fixtures/host-logical-map-colors/Cargo.toml --profile release --no-build --out-dir target/fixtures/host-logical-map-colors/mods
python tests/fixtures/host-logical-map-colors/check_map.py --self-test
```

On an already-built matching host/bot, run in one fresh private native-only
scenario with a unique free game/pack port pair. Enable the existing bot
packet-counter mode (`MODDEDMC_BOT_BENCH=1`):
```
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/host-logical-map-colors.txt -Exe <server> -BotExe <bot> -RunDir run/<new-id> -Port <port> -Seed 2699 -Compression -NoCache -Keep -FailFast -PackagedAssetsOnly -RequiredMmcCount 1
python tests/fixtures/host-logical-map-colors/check_map.py run/<new-id>
```

## Exact Minecraft version selection

The original scene above and the checker default retain the exact historical
26.3 profile (saved-map `DataVersion=5023`, packet-registry version 777,
`map_item_data=52`). For an independently matched **26.4.1** build use the
version-specific scene and explicit checker profile:

```
pwsh -NoProfile -File scripts/scenario.ps1 -Scenario tests/scenarios/host-logical-map-colors-26.4.1.txt -Exe <server> -BotExe <bot> -RunDir run/<new-id> -Port <port> -Seed 2699 -Compression -NoCache -Keep -FailFast -PackagedAssetsOnly -RequiredMmcCount 1
python tests/fixtures/host-logical-map-colors/check_map.py run/<new-id> --minecraft-version 26.4.1
```

At engine `8619917b0f2ba9c49119889b81b03e6a001c09d1`, the native map writer
records `MAXIMUM_SUPPORTED_WORLD_DATA_VERSION` = `WORLD_VERSION=5141`,
and the pinned packet registry (version 778, distinct from the advertised
game protocol) assigns clientbound play `map_item_data=53`. The bot counts
raw play packet IDs. The palette metadata blob and sample values are unchanged.
The checker requires the selected saved version and selected raw packet ID in
both ordered boots; it does not infer version from the receipt or substitute
the other profile's packet ID. Other packets can use either numeric ID, so the
caller must still establish independently matched host/bot provenance; raw
traffic counters do not identify the protocol or map pixels by themselves.
The raw terminal guard preserves the already-reviewed historical case-sensitive
stop policy only for the historical profile. The explicit current profile
recognizes the pinned native save, map-save-task join, chunk/entity flush,
due/idle region sync and region/chunk write failures, but does not mistake the
current engine's normal client-packet disconnect flush warnings for a storage
failure. A normal wrapper exit does not prove those operations succeeded.
The new scene preserves all historical placement, paid-map,
cold selection, carrier and raster checks, changing only its version marker
and the two traffic awaits. This is **unrun current-version fixture
readiness**, not evidence of new native map/color or graphical behavior.

The actual native world verifies exact registered states, WORLD_SURFACE height
301 and the loaded packed RGB values. A paid Survival map ID 0 at (370,371),
scale 0, surveys the gallery. An actual player-inventory number-key swap stows that
exact paid map outside both hands before stopping. After the cold reconnect,
verify it is still the one saved map in that non-hand slot. Change both an
original near and distant red patch to blue **before** swapping the map back
and selecting it for its first cold map update. The native `MapData::update` full survey on
creation and bounded local resampling after load are deliberately different:
the final actual stopped gzip NBT raster must show near blue but retain distant
red outside the post-load sampling window. Identical new world colors at those
two regions are separately witnessed, so a blank recreation or fresh full
survey cannot qualify. Other red/blue logical and ordinary stock patches must
remain exact. The checker compares four raw bytes per patch, including normal
brightness, the exact selected native DataVersion and saved center/scale/dimension, and the actual issued
shared leaf wire via the persisted carrier map, the generated leaf JSON and
actual pinned vanilla selector/ID observations. Only map data/metadata is
read, not textures or audio. The packet traffic receipt establishes receipt
of native map traffic, **not** decoded wire pixel equality.

## Initial setup failure (retained)

The initial exact draft proof ([run 51949218860, job 160617118791](https://github.com/devmogged/moddedMC-rust/actions/runs/51949218860/job/160617118791))
loaded the fixture, force-loaded the gallery, and joined the real Survival bot,
but stopped before any map was minted because the before-probe command did not
produce a successful phase receipt. `Player::with_entity_context` requires the
entities table to be initialized and otherwise returns `None`; the first fixture
required only the content table. This fixture explicitly initializes both and
requires the Player extension, and reports missing context. The initial failure
is setup-only evidence, not a measured map pixel result.

## Future actual Xaero verification

This native stock raster is not Xaero's minimap or world-map pixel authority.
Both must run beside the matching Companion in a fresh isolated client profile
with approved, independently pinned compatible Fabric 26.3 addon binaries and
dependencies (including XaeroLib). The repository's corpus inventory lists
Fabric candidates `xaerominimap-fabric-26.3-26.6.2.jar` and
`xaeroworldmap-fabric-26.3-1.47.2.jar`, not installed/runnable binaries.
Additional client mods
are not supported by the stock prebuilt client bundle; use the ordinary
isolated source launch path.

Use the same neutral logical red/blue versus stock/ordinary leaf gallery,
plus independently validated cave/biome/height and cross-chunk geometry
controls. Preserve loaded addon IDs/versions, actual coordinate+logical state
and expected map color, fixed map zoom/projection, fresh private map cache,
minimap and world-map captures for the two separate overlays, and after
world change/reconnect/cold restart. Compare the *actual* displayed logical
colors with the authoritative world samples; never infer Xaero's color
sampling from a vanilla held map, the native saved bytes, or the texture
appearance alone. Capture-only is MANUAL_REVIEW. Missing/incompatible addon
is BLOCKED; an observed wrong color is FAIL. #2699 remains open for this
distinct third-party graphical acceptance.
