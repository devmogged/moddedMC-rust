# Client companion

The companion is a required Fabric mod for joining moddedMC servers with loaded mods, on Java Edition 26.4.1. Its own code is MIT OR Apache-2.0. The same JAR works with every pack. Mods supply data through the server's existing content interfaces.

The companion implements shared client capabilities. A pack supplies rig descriptors, assets and state for the mods installed on that server. The animated display descriptor below is the existing example. A creative item catalog or new control bindings would also use shared code and per-pack definitions. A feature that needs its own client code can use an optional add-on.

## Install

[Watch Windfall from the companion handoff (0:40)](https://devmogged.github.io/moddedMC-rust/assets/windfall.mp4#t=40.8) to see the host share the JAR link and a player install it and join. The walkthrough uses an example address. Use the address and port your host sends you.

Use the companion JAR from the [server’s release](https://github.com/devmogged/moddedMC-rust/releases) in your Fabric 26.4.1 profile’s `mods/` folder. If it is missing, use your host’s build or build from the same revision as the server. See [Join a server](../README.md#join-a-server).

## Build (developers)

With JDK 25 or newer, run `.\gradlew.bat build` on Windows or `./gradlew build` on Unix from `companion/`. Use `build/libs/moddedmc-companion-0.1.0.jar`. The JAR bundles the Fabric networking modules. Your launcher supplies Fabric Loader 0.20.1 or newer and Minecraft 26.4.

## Release JAR sound assets

A mod with registered blocks or items can ship
`assets/<namespace>/moddedmc/local_sounds.json`, a JSON array of sound event
names in its namespace, such as `["machine.loop","machine.stop"]`. The host
resolves these events and their aliases from the matching local release JAR,
using its normal asset lookup. It includes referenced audio and available
subtitle translations and gives shipped resources precedence.

## Release JAR advancement assets

A mod can declare advancement IDs from its own namespace in
`assets/<namespace>/moddedmc/local_advancements.json`. The host reads the
shipped advancement definitions and resolves their title and description
translations and background sprites from the shipped assets or local release JAR.
Background IDs use the 26.4.1 sprite path, such as `example:gui/advancements`.

## Native map canvases

A native item's `minecraft:map_id=-1` selects the companion renderer when its
`minecraft:custom_data` contains `moddedmc:map_canvas`. Version 1 uses an ARGB
integer palette of up to 256 colors and exactly 16,384 `indices` bytes in
row-major order. An optional `textures` list pairs palette entries with PNG
resource IDs. Missing textures use the matching color. The companion tiles
PNGs of at most 128 × 128 pixels and accepts up to 32 distinct textures per map.

Up to 32 `labels` supply `x`, `y`, a `translation` key and optional `rotation`
in degrees. Optional ARGB `label_color` and `label_outline` control the label
style. A held map can fade towards the corners with `hand_fade` and show
the local player using a `marker` with `dimension`, `center_x`, `center_z`,
`blocks_per_pixel`, `texture` and optional `yaw_offset` in degrees. Item frames
display the saved canvas and labels.

Mods can declare PNG paths and localization keys in
`assets/<namespace>/moddedmc/local_client_assets.json`. The `textures` and
`translations` arrays accept up to 2048 textures and 256 translation keys.
Set `item_translations` to true to include `item.<namespace>.<path>` names
for up to 4096 registered items from that namespace. Other keys still need
an explicit declaration.
The optional `dispenser_mining_blocks` array names up to 256 registered local
blocks that use the ordinary Dispenser material. The host verifies the actual
native registered material, default hardness and harvest requirement before
binding the exact logical state to its issued remote visual wire. Only that
loaded logical block uses ordinary vanilla Dispenser mining prediction. The
server still owns actual native tool admission, wear, drops and completion.
Texture paths start with `textures/` and are relative to the mod namespace.
For localized word puzzles, `word_lists` accepts up to 256 explicit namespace-relative
`.txt` paths such as `words/en_us/treasure.txt`. Each file must be UTF-8 and at most
64 KiB. The host skips missing or invalid files so the screen can fall back to another locale.
Translation keys use the `<kind>.<namespace>.<name>` or
`<namespace>.<name>` form. Optional `atlas_sprites` maps a supported atlas
name (`blocks`, `chests`, `shulker_boxes`, `decorated_pot`, or `gui`)
to up to 256 sprite paths per atlas. Each path must have a corresponding
declared `textures/<path>.png`. The host adds sources for available PNGs
and merges them with other registered sources in the same atlas. Shipped
resources take precedence over the matching local release JAR.

For older sign art, list the wood paths in `legacy_signs` (up to 64).
From `textures/entity/signs/<wood>.png` the host builds the 26.4.1 block
sprite at `textures/block/sign/standing/<wood>.png` and an editor background
at `textures/gui/signs/<wood>.png`. The sheet in `textures/entity/signs/hanging/`
supplies the hanging sprite at `textures/block/sign/hanging/<wood>.png`.
Both inputs must be static 64×32 PNGs or integer multiples up to 8×.
List the existing hanging editor background under `textures` as usual.
Use these paths in the [sign appearance](MOD-ABI.md) sent for each placement.

A negotiated custom effect can opt into a heart overlay by supplying
`assets/<namespace>/textures/mob_effect/heart_overlay/<effect-path>.png`.
The 32×32 texture uses 9×9 tiles: full at (0, 0), half at (9, 0), and
container at (0, 18); hardcore uses a vertical offset of 9 pixels. The
companion draws the container and current health or absorption over the
native HUD at its actual row, shake and regeneration positions. If multiple
active effects provide an overlay, the first namespaced effect ID in sorted
order wins. Missing overlays leave the native HUD unchanged. A manifest
`texture_aliases` entry can expose an existing local release texture under
this path without copying its bytes into the source tree.

A registered custom status effect can also supply a shipped JSON object at
`assets/<namespace>/moddedmc/effect_glows/<effect-path>.json` (up to 4096
bytes). The companion selects the first matching active effect in sorted ID
order. Required fields are `base`, `pulse`, `high_base`, and `high_pulse`
(three-component nonnegative RGB vectors, with base plus twice pulse at most
2 per component), `high_amplifier` (0–255), `opacity_per_level` and
`high_opacity` (0–1), and `frequency` (0–10000 radians per 24000 game ticks).
The mask color is `base + pulse * (1 + sin(frequency * day_fraction))`,
using the high vectors at or above `high_amplifier`. Opacity is
`min(1, (amplifier + 1) * opacity_per_level)` below that threshold, and
`high_opacity` otherwise. The renderer uses the tracked living entity's
actual submitted model and texture alpha, a separate mask with copied scene
depth, two 32-pixel-radius separable blur passes, a local gradient brightness
adjustment, and an additive composite. Color and alpha are quantized in the
vertex color. It does not change vanilla outline rendering or gameplay.

Cache discovery accepts both underscore and hyphen spellings of the asset
namespace. Set `MODDEDMC_ASSET_JARS` to a platform path-list of authorized local
release JARs when the server's ancestors do not contain the repository cache
or the release filename otherwise differs from its asset namespace. Managed inventory
screens fall back to their generic drawing if their chosen texture is absent.

For Create, point `MODDEDMC_ASSET_JARS` at your local `create-1.21.1-6.0.10.jar`
for the released Station map glyph, Chassis checkerboard, and Train whistle
audio. These upstream assets are not bundled in the Rust port. Without the
release JAR, the map uses its native red-X glyph and caption, and the Chassis
board still draws the terrain outline. The whistles need the release audio.

Create's Quill **Save Locally** writes a structure file under `schematics`
inside the active client game directory without converting the Quill. In a
Schematic Table, put an Empty Schematic in the input and choose a file with the
paper control. Only the selected file is sent to the current server. An
occupied output or unreadable template does not spend a blank. Unsupported
entity and block-entity data is rejected rather than silently discarded.

Native equipment can use vanilla layered definitions. List same-namespace
equipment paths in `assets/<namespace>/moddedmc/local_equipment.json`.
The host publishes each `equipment/<path>.json` with its referenced
`textures/entity/equipment/<layer>/<texture>.png` files. Equipped stacks
select a definition through `minecraft:equippable.asset_id`.

A local manifest can set `equipment_overlays` to include
`assets/<namespace>/moddedmc/equipment_overlays.json` and list that catalog's
textures in the same manifest. The companion uses the equipped stack's item
model to select worn geometry. A catalog can also read saved attachments from
its named custom-data compound and use the native base color and banner
pattern components to draw heraldry in layer order.

An item model can tint an icon layer with
`{"type":"moddedmc:decoration","decoration":"example:plume"}`. The decoration
must belong to the item's namespace and appear in its equipment catalog.
The layer is transparent without that attachment. An attached decoration uses
its saved dye color or opaque white for an untinted texture.

Worn armor meshes can declare up to 32 `armor_motion` entries. Each names a
nested `part` path (for example `head/filter`) and may set `head_yaw_factor`
to rotate that child by a fraction of the wrapped head-minus-body yaw.
An optional `scale_wave` gives `frequency` in radians per wearer tick and
three-axis `base`, `amplitude`, and `phase` (radians) vectors. Each axis uses
`base + amplitude * sin(age * frequency + phase)` on its authored scale.
`static_on_armor_stand: true` leaves the authored scale on armor stands.
Motion is applied after the wearer pose each frame and starts from the
authored child pose; it cannot accumulate between renders or modify gameplay.

An equipment catalog may also map head item model IDs to `head_particles`
profiles. Each profile has a pack particle ID, up to eight eye-relative
`offsets` (blocks), a `frequency` in radians per wearer tick, a
`minimum_cosine` phase gate, per-offset `chance` and uniform per-axis
`velocity_spread`. The companion emits locally for nearby living players,
rotating offsets by negative wearer pitch and head yaw. Removing the model
stops new emissions; armor stands and non-player mobs do not emit them.

The particle catalog's `drifting_puff` mode is a translucent billboard with
an inverse-uniform lifetime (`lifetime / (floor + (1-floor)*random)`),
normalized jittered launch, uniform vertical acceleration, drag, and early
linear growth. Fields are `lifetime_floor`, `velocity_jitter`, `launch_speed`
(base of a triangular speed distribution), `launch_rise`, `velocity_scale`,
`rise_min`, `rise_max`, `drag`, `size_jitter`, `grow_rate`, three-axis
`color_min`/`color_max`, `blue_from` (`red`, `green`, or `independent`), and
`block_light` (0–15). Size starts between the profile's `start_size` and
`end_size`, multiplied by a uniformly sampled size factor. The billboard
grows to that size over the first `1/grow_rate` of its lifetime and keeps
its opacity until expiry. It cannot combine with the other motion modes.

The mutually exclusive particle motion mode `entity_attraction` is available only
to a local mob emitter. It uses uniform integer `lifetime_variation`, normalized
jittered launch (`velocity_jitter`, `launch_speed`, `launch_rise`), independent
size multipliers, early growth (`grow_rate`), uniform RGB and alpha ranges, and
normal world lighting. The `eye` target is the carrier's eye plus its current
velocity. `attraction` sets the pull magnitude; `replace_velocity` selects the
axes to replace instead of add; `drag` applies after movement; `collision`
controls native collision. Removed or replaced targets no longer attract their
existing particles. No emissions are scheduled by network packet receipt.

A standalone item layer can use a `moddedmc:biome_palette` tint. Set
`biome_key` and `rainbow_key` to the custom data field names, `period_ms` to
1-60000 milliseconds, and `colors` to an ordered list of 1-64 objects with a
`biome` identifier and a 24-bit `rgb` integer. The first matching entry wins.
An unassigned stack cycles through the list. A true rainbow flag takes
precedence and cycles through hues. Other registered biomes use grass color
for ordinary overworld fog or a brighter version of their own fog color.

Standalone item definitions may use `minecraft:special` with a
`moddedmc:layered_shield` renderer. Its base is an ordinary item model that
supplies the hand and GUI transforms. The renderer uses the supplied model
parts for the handle and plate and reads banner components from the stack at
render time. Use a vanilla `using_item` condition to supply separate
resting and blocking definitions.
Block items and standalone items also accept an explicit vanilla
`minecraft:chest` or `minecraft:shulker_box` special model with a texture
resource ID; the accompanying texture must be supplied in the proper atlas.

## Native item gauges

The host emits `assets/moddedmc/moddedmc/item_gauges.json` for items registered
through `moddedmc:items`' optional gauge extension. The companion loads the
declarations from the verified server pack for the current session. Each
registered logical item model selects a custom-data integer key, a positive
capacity, two RGB colors and a short unit. The inventory bar and tooltip read
the current synchronized stack, so a charge update needs no presentation
component or additional packet. Unregistered items retain their normal bars;
existing armor air bars retain precedence. The gauge is visual only and
does not authorize any item transfer or change server-side storage.

A separate optional `item_energy_gauge` profile writes `assets/moddedmc/moddedmc/item_energy_gauges.json`.
It retains signed long capacities without changing the legacy catalog. Missing charge is zero,
malformed non-long data suppresses the bar and tooltip, and valid charge is clamped to the declared
capacity for display only. Zero charge has a visible empty red bar; the width is rounded from
13 times the fraction and color follows the red–yellow–green hue. The gray tooltip groups long
stored/capacity in white, uses an infinity mark for the maximum long, and truncates the floating-point percentage. As in the source profile, a value extremely close to
an enormous capacity may round to 100% in that calculation; the stored/capacity text remains exact.
A caller that does not require energy omits the declaration; disabled and unrelated items retain
normal presentation. Older companions ignore the independent catalog.

## Alternate item-display poses

Fixed transient item displays may also carry `moddedmc:item_display_alternative`
in their custom data (see the [ABI contract](MOD-ABI.md#item-display-alternatives-moddedmcitem_display_alternatives-v1)).
The namespaced preference `example:custom_pose` uses the same client settings
file `config/example-client.properties`, with `custom_pose=false` selecting
the alternate pose. Missing settings use the server's default presentation.
The selection replaces only the extracted render transform and model context;
the entity and its item stack remain unchanged.

## Conditional item tooltips

Items with `moddedmc:lore_before_dye` set to true in `minecraft:custom_data`
display their lore before an adjacent vanilla dye row. The companion keeps
the original color text, including the RGB value in advanced tooltips.
Hidden dye rows stay hidden.

Content may put a compound named `moddedmc:conditional_tooltip` in an
item's `minecraft:custom_data`. Version 1 declares `namespace`, `option`,
and up to 16 `rows`. The companion reads the boolean option from
`config/<namespace>-client.properties` on first use in each client process;
an absent option defaults to enabled. On negotiated servers only, it inserts
the rows after the item name without modifying gameplay components.

Rows are either `{type:"text",key:"example.tooltip",color:"blue"}`
(localized component) or
`{type:"effect",id:"minecraft:speed",duration:400,amplifier:0}`
(native effect name, duration in ticks, and zero-based amplifier).
Custom effect rows use their standard translation key and require a
`category` of beneficial, neutral, or harmful. An optional `indent:1b`
prefixes an effect line with a space. Set `attributes:1b` on the enclosing
compound to append native effect attribute modifiers. Malformed declarations
are ignored; the component is presentational, not authoritative for effects.
Server-side configuration can omit the declaration entirely.

## Held ingredient presentation

A staged-use item may attach `moddedmc:held_ingredient` (version 1) to its
`minecraft:custom_data`. `body_model` is the active body item model, normally a
pack-declared display part with the released active-use display transforms.
`ingredient_key`, `flip_timestamp_key` and `flipped_key` name the synchronized
custom-data fields for the serialized ingredient, flip start and flip parity.
`started_at` and `duration` are world tick values; `flip_ticks` is the flip
duration and `bar_color` is the RGB progress-bar color.

The companion draws the ingredient as another baked item layer outside GUI
context, centered at X/Z 0.5 in the body model's uncentered block coordinates.
The descriptor controls `ingredient_y`, `ingredient_scale`, `ingredient_rotation`,
`flip_degrees`, `hop_height`, `body_pitch`, `body_pivot_z`, `body_depth`,
`arm_pitch` and `arm_amplitude`. All values are bounded. Missing models fall
back to the ordinary item renderer. The server owns ingredient conservation,
timing and cancellation; the presentation never transfers items.

## Pack-declared block sound volume

A mod can supply `assets/<namespace>/moddedmc/sound_volumes.json`, an object
mapping local control names to arrays of fully qualified sound IDs, for example
`{"machine_noise":["example:machine.loop"]}`. The companion loads the active
resource packs on resource reload. Each control is namespaced by its catalog.
In the client's `config/moddedmc-sound-volumes.properties`, set
`example\:machine_noise=0.4` (escape the colon for Java properties syntax).
Reload resources to apply changes. Values must be finite and between 0 and 1;
missing or invalid settings use 1. The setting replaces the packet volume
before vanilla sound mixing and only affects the Blocks category on negotiated
connections. Both positional and entity-attached packets are covered. Duplicate
sound IDs within one catalog invalidate that catalog; if different namespaces
declare the same sound, the lexically first catalog wins. Pack authors should
avoid overlapping sound IDs across mods.

For Saint's Dragons, the server runs the Rust `.mmc` and players use our 26.4.1 companion. The upstream 0.9.88 Fabric JAR targets Minecraft 1.20.1 and expects its Java-side registries and networking.

## Configuration negotiation

The Java configuration custom payload channel is `moddedmc:negotiate`. Integers are unsigned and big-endian. The host sends an empty challenge followed by a vanilla configuration ping. A companion replies to the challenge with a two-byte protocol version and four-byte capability mask. The server answers with its version and the intersection of client capabilities and features used by the running pack. Malformed hello lengths and incompatible protocol versions are ignored.

| Protocol 1 flag | Meaning and extra bytes in the server answer |
| --- | --- |
| `0x00000001` | Hashed assets. Follow the six-byte header with 32 raw SHA-256 bytes for the manifest and 20 raw SHA-1 bytes tying the manifest to the vanilla ZIP offer. |
| `0x00000002` | Player actions. No extra configuration bytes; the companion requests the versioned key catalog in play. See [the ABI and wire format](MOD-ABI.md#player-actions-moddedmcplayer_actions-v1). |
| `0x00000004` | Moving block use. No extra configuration bytes. The companion uses the verified trapdoor catalog and the player-action session in play. |
| `0x00000008` | ZIP assets. Follow the header with 20 raw SHA-1 bytes tying the companion catalogs to the vanilla ZIP offer. Mutually exclusive with hashed assets. |
| `0x00000010` | Global pre-use ray. No extra configuration bytes. Advertised when a native mod subscribes or registers an equippable block item. The companion wraps a physical right-click in `moddedmc:player_actions` payloads `01 0b 01` (begin) and `01 0b 00` (end), and sends a native main-hand use packet on an empty-hand air miss. The server still validates every native ray; gesture boundaries prevent duplicate dispatch and native fallback after a handler or a successful equippable block placement consumes the click. |
| `0x00000040` | Registered custom status-effect projection. The companion requests a snapshot on play join with `moddedmc:custom_effects` payload `01 00`; the host sends versioned JSON snapshots to that player at one-second intervals. Each effect includes its namespaced ID, duration ticks, amplifier, ambient, particle and icon visibility flags. The client uses `effect.<namespace>.<path>` localization and `assets/<namespace>/textures/mob_effect/<path>.png` from the accepted server pack, expires entries locally and replaces the complete list on each snapshot. An independent `01 01` request opts in to tracked-entity snapshots on `moddedmc:entity_effects`; old servers ignore it and old clients never receive this channel. Each version-1 JSON message contains `entity` (runtime ID), `uuid`, and a complete `effects` list (`id`, `duration`, `amplifier`) for that tracked living entity. Empty lists clear previous state. The host refreshes affected entities and sends only to actual subscribed tracking players; the client requires the current entity instance and UUID, expires finite effects and a 45-tick refresh lease, and clears on world changes and disconnect. Messages are bounded to 65,536 bytes and 128 effects. |
| `0x00000200` | Extended entity leases. No extra configuration bytes. Advertised by companions that retain `moddedmc:mob_presentation` and `moddedmc:actor_use_prediction` leases for 600 ticks, allowing the host to refresh unchanged tracked entries every 450 ticks instead of the 45-tick cadence kept for older 60-tick companions. |
| `0x00000400` | Compact chunk-and-light batches. No extra configuration bytes. The engine sends Play chunks on `moddedmc:compact_chunk`; the companion decodes them into vanilla `ClientboundLevelChunkWithLightPacket` instances. Granted only when the client also advertises `0x00002000` (`LOGICAL_BLOCK_MODELS`), so older builds that reused `0x0400` for logical models never receive compact chunks. V4 uses shared-dictionary 106-context adaptive range coding, intra-chunk 6-neighbor BFS light prediction and vertical biome deduplication; v5 is negotiated separately. |
| `0x00000800` | Play-state streaming compression. No extra configuration bytes. Immediately after `SAcknowledgeFinishConfig`, server-to-client Play frames (`VarInt(len) + packet`) are compressed through a single persistent 32 KiB raw DEFLATE stream sync-flushed per tick instead of per-packet zlib framing. |
| `0x00001000` | Compact entity animations. No extra configuration bytes. The server elides grounded resting velocity updates and repeats of constant-velocity `move_entity_pos` deltas (up to 120 ticks), emitting a zero delta or non-linear update when motion changes; the companion continues repeating the last constant linear delta locally. Constant-angular-velocity `BlockDisplay` and `ItemDisplay` rotations are also offloaded once via `moddedmc:display_spin` (v1: 49-byte start/refresh with axis, rad/tick, start quaternion and translation; 9-byte stop) so per-tick `set_entity_data` transform updates are elided while the companion extrapolates the rotation continuously at frame rate. |
| `0x00002000` | Logical block models. No extra configuration bytes. The companion loads `assets/moddedmc/moddedmc/logical_block_models.json` and resolves overflow static block models from `moddedmc:logical_shapes` state IDs. Packs that use these models require an updated companion. An earlier build advertised `0x00000400` for this feature, which caused the engine to send unreadable terrain. |
| `0x00004000` | Stable mob identity. Send a registered species ID when the viewer starts tracking the carrier. |
| `0x00008000` | Distant terrain LODs. No extra configuration bytes. Enables hierarchical clipmap LOD streaming up to 2,048 chunks over `moddedmc:distant_lod_request` (C2S) and `moddedmc:distant_lod_tile` (S2C). |
| `0x00010000` | Compact chunk payload v5. No extra configuration bytes and no change to negotiation protocol 1. The client must also advertise `0x00000400` and `0x00002000`. V5 uses the same `moddedmc:compact_chunk` channel and chunk/light framing as v4, with an adaptive binary range coder. Without this bit, peers that negotiate compact chunks keep v4; without compact chunk negotiation they use vanilla chunk packets. |
| `0x00020000` | Game-connection pack transfer. Requires hashed assets. Uses the same manifest and ZIP offer; no new negotiation bytes. Independent of compact chunk V5. |
| `0x00100000` | Optional cold archive slices. Requires game-connection pack transfer and a bounded current ZIP. After the existing hashed offer, append the ZIP size as a big-endian positive u32 (maximum 64 MiB). Existing clients and HTTP offers retain the old format. |

The ping orders the exchange before the pack offer or known packs. When any mod is loaded, a client that has not supplied a valid hello by the ping's reply is disconnected with installation instructions. Bedrock clients cannot complete the Java exchange and are also disconnected. Servers with no loaded mods still permit vanilla clients. On servers without a challenge the companion sends nothing. Every connection currently uses the stock block, item and display representation. The headless scenario bot responds to the same challenge by default; set `MODDEDMC_BOT_COMPANION=0` to test a vanilla client, or set a nonzero protocol version to require a negotiation response.

## Asset delivery

The host uses the generated stock pack's file list. A manifest contains `pack_version` (the stock ZIP's SHA-256) and `assets` (objects with `path`, `sha256` and `size` in bytes). Hashes in JSON and URLs are lowercase hex. Only referenced files from the generated pack are served. The hashed asset route keeps one buffered reader and parsed central directory for that immutable ZIP; it decodes each requested entry on demand and does not retain a second in-memory copy of the pack. Create textures are read from the owner's local JAR at startup.

The game status JSON advertises `moddedmc: {"protocol": 1, "pack_url": "...", "manifest_sha256": "..."}` when a catalog exists. Replace `{host}` in the URL with the game handshake host, bracketed for IPv6. Fetch `manifest-<sha256>.json` and `assets/<sha256>` relative to the ZIP URL. All three routes use the same pack listener. When `MODDEDMC_PACK_URL` points to a proxy, forward the manifest and blob routes alongside the ZIP. The status request and pack routes need no device-agent access.

The companion caches `<gameDir>/moddedmc/manifest-<sha256>.json` and `<gameDir>/moddedmc/assets/<sha256>`. It verifies hashes and lengths before using cache entries or publishing replacements. In current source builds, hashed manifests are limited to 24 MiB and 120,000 paths, individual assets to 8 MiB, and the sum of asset sizes to 256 MiB. The companion uses verified blobs to assemble the pack locally on vanilla's pack download worker, after vanilla's pack consent. An invalid or missing blob that cannot be repaired fails the required pack load.

When hashed delivery is unavailable (for example, the pack exceeds the manifest limits), the host can negotiate ZIP assets with a supporting companion instead. Minecraft downloads and verifies the ordinary resource-pack ZIP; the companion loads its catalogs from that same verified file only when its offered SHA-1 matches the negotiated hash. The host prefers hashed assets when both sides support them. Clients without the ZIP capability retain the previous negotiation behavior.

On a ZIP cache miss, the companion requests gzip over HTTP. Minecraft checks the decoded size and SHA-1 and uses its normal download cache. The host builds the gzip file on the first request, shares it across viewers and verifies it against the ZIP before reusing it after restart.

The companion keeps at most 512 MiB of cached manifests, blobs and old assembled packs after each download attempt, evicting the least recently used files. Newly assembled ZIPs use Minecraft's download directory and are retained while the resource pack manager references them (up to a separate 512 MiB); they are released after removal or cancellation. When Minecraft opens its download queue, the companion removes its abandoned ZIPs and temporary pack files from earlier runs while leaving active and vanilla downloads alone. Player action key bindings and categories are rebuilt for each server catalog and removed on disconnect; customized keys persist by action ID.

An untargeted pressed-only player action can use `moddedmc:active_use_attack/<item_model>` as its default key. The companion consumes the existing, rebindable Attack click before vanilla input handling only while the player actively uses the specified non-vanilla item model outside a screen. No new key or packet type is introduced. The server callback must independently validate the current using hand, stack, timer, and any action cooldown before applying a change. Bindings are cleared when the catalog changes or the connection closes.

## Resource packs through a single game tunnel

One Playit Minecraft Java tunnel is sufficient for the current matching host and Companion **when the generated pack fits the game's asset limits**. No second public tunnel, pack hosting account or extra networking client is required. Start the server, share its game address and matching Companion JAR, and have the player accept the required resource pack. Reconnecting may reuse verified cached assets. These instructions describe the current implementation, not every previously published installer or arbitrary older Companion. The [single-port transport tests](https://github.com/devmogged/moddedMC-rust/pull/4127) used isolated game TCP with HTTP refused; they did not validate the public Playit relay.

The default host still binds a local HTTP listener, normally on the Java game port plus one. Leave that port available locally; you do not need to expose it to a public relay for game delivery. The host chooses the transport during negotiation:

| Host configuration | Behavior for a compatible client |
| --- | --- |
| `MODDEDMC_PACK_TRANSPORT` unset or `auto`, with no `MODDEDMC_PACK_URL` | Prefer game-connection delivery when both peers support it and a hashed catalog is available. |
| `MODDEDMC_PACK_URL` set, with default/automatic selection | Use the advertised HTTP endpoint. A blank value also disables automatic game delivery but is not a valid URL; **unset** an unwanted override. |
| `MODDEDMC_PACK_TRANSPORT=http` | Use ordinary HTTP. The pack URL must be reachable from the player's network. |
| `MODDEDMC_PACK_TRANSPORT=game` | Enable game transport even with a configured URL, but only for peers and catalogs that support it. Others still need the HTTP path. |

If a player can connect but cannot load the pack, first verify that their Fabric Companion matches the running host, the player's required-pack prompt was accepted, and the game transport was not disabled by an HTTP override. An older Companion may be rejected if it lacks other capabilities required by this server. If it can negotiate but lacks game transfer, or the pack cannot form a supported hashed catalog, provide a reachable valid URL serving the ZIP, manifest and blobs as applicable. Follow the [asset delivery](#asset-delivery) rules; do not advertise a Playit hostname plus an arbitrary adjacent port.

The server starts transfer only after Minecraft reports that the player accepted the pending pack. The configuration channel `moddedmc:game_pack` takes a big-endian request ID (u32), object kind (u8: 0 for manifest, 1 for asset), and the 32-byte digest. Replies carry the same ID, total object size (i32; -1 if unavailable), byte offset (u32), and up to 64 KiB of data. Only the current manifest and its indexed assets are served. Companion verifies the content before publishing it in its usual cache; reconnecting with an unchanged verified pack does not request it again.

The game transport permits 16 in-flight objects and up to 8 MiB of declared assets per window. Clients may send an initial burst of 16 requests and then at most 128 per second on average; no login packet limit is relaxed. Both ends cap a cold transfer at 20 minutes. During a fetch, stalled content is cut off after 20 seconds: only actual payload bytes, not empty frames or repeat acceptance, can count as progress. A server frame write or read preparation is separately bounded to 18 seconds. When no object is being sent, a negotiated client has up to 90 seconds after consent to check its cache. Once the host sends bytes for a previously unseen object, the client may take up to five minutes to verify retained files and assemble the ZIP on disk. Requesting the same object again under a new request ID, an empty or refused reply, and repeating acceptance do not extend this allowance. Neither disk allowance extends the 20-minute total. Minecraft's subsequent pack reload has its own bounded phase. Content limits remain 120,000 catalog paths, 256 MiB of uncompressed pack entries, a 24 MiB manifest, and 8 MiB per asset. For larger packs or very slow links, use a reachable HTTP endpoint rather than expecting an unbounded game download. The optional 64 MiB cold ZIP slice path below is only available when a valid hashed catalog exists; it does not add game-connection delivery for a manifest-unavailable pack. An earlier [33-package BUJA run](https://github.com/devmogged/moddedMC-rust/issues/3067#issuecomment-7598117291) exceeded the catalog limit at that time and used normal HTTP ZIP fallback. That receipt does not establish whether the current full pack fits the newer limits.

Concurrent players share identical in-flight objects. The host releases the archive reader before sending to a player and limits decoded object storage to 32 MiB of heap across joins. Additional live objects temporarily use private files beside the generated pack; the last reader releases its file. A client assembling already-received objects from disk does not spend its network-stall budget, but the total session deadline still applies.

A mutually supported archive-slice offer may use the same game channel on a truly cold cache only, for an offered ZIP of at most 64 MiB, when at least 1,024 distinct expected blobs are absent and the offered ZIP is no more than twice their total uncompressed size. An existing verified assembly, any expected cached blob (even one needing repair), or an unavailable optional extension retains the original path. The fixed 41-byte slice request is the existing ID, kind 2, the exact manifest ZIP SHA-256, and a big-endian u32 slice index. Each index names its one 4 MiB-aligned immutable range; the final range is shorter. It cannot name arbitrary offsets or a different archive. The optional bit enables the companion's archive selection; the existing base game-pack consent and its limits remain the server's authority for the exact offered content, including these ranges. Only one range is requested at a time, using the same 64 KiB frames, 128-request/s budget, heap/window and session limits. Range identity is stable across wire IDs, so repeated ranges never extend the disk allowance.

The cache worker writes ranges to a private temporary archive, verifies the complete size and exact offered SHA-256 and SHA-1, and then checks every ZIP entry against the verified manifest's exact path set, size and SHA-256 before atomically publishing the pack. Only individually verified digest-named blob entries are retained for future changed catalogs; there is no path extraction and no alternate download on a bad archive. Failed or disconnected partial archives are discarded. All existing resource-pack consent, HTTP and bounded cache lifetime behavior still applies.

For a local acceptance run, stage the checked-in synthetic counter fixture with `scripts/stage-game-pack-witness.py`. Allow the game's normal pack prompt and run `tests/client/game-pack-one-port.txt` for the cold and warm joins. Its one-tunnel-pack directive verifies that the fixed loopback HTTP address refuses connections. The client checks that it received that exact address and rendered the translation on both joins; compare the server's per-join request and byte counters separately to prove cache reuse.

## Vanilla boat acceleration (version 1)

The play channel `moddedmc:boat_acceleration` sends 25 bytes. It carries the
u8 version (1), the i32 boat entity ID, its 16-byte UUID, and an f32 factor
between 0.05 and 1, in network byte order. The local player must be the boat's
controller. The companion scales the forward, reverse and turn-in-place paddle
acceleration constants. Steering and the vanilla movement packet are unchanged.
A lease expires after 16 client ticks, on dismount or on disconnect.

## Held mounted view (version 1)

Play messages on `moddedmc:mounted_view` carry a u8 version (1), i32 vehicle
entity ID, UUID, three f32 mount-local offsets, f32 relative yaw, f32 pitch,
f32 distance along the look vector, and a u8 length followed by a namespaced
player-action ID. Numeric fields are big-endian and the ID is at most 128 ASCII
bytes. The offset components are bounded by ?32 blocks, yaw by ?180 degrees,
pitch by ?90 degrees and distance by ?8 blocks. The companion interpolates the
mount transform, clips the short camera displacement at visual block shapes,
and applies the view only while the declared binding is held and both vehicle
identifiers still match. The lease expires after 12 client ticks.

A pointer-capable companion sends `[1, 12]` on `moddedmc:player_actions`
after negotiating actions. For a registered mounted-pointer binding, the
host then sends the same view lease with version byte 2. The companion
captures mouse movement and wheel input only while that binding is held,
the mount matches and no screen or overlay is active. It aggregates movement
to one frame per client tick. A pointer frame on `moddedmc:player_actions`
contains `[1, 13]`, the i32 mount ID, 16-byte UUID, two network-order f32
deltas bounded to ?1024, and an i8 wheel direction from ?1 to 1. The host
requires a matching lease sent within 500 ms and rate-limits input.

### Block state indicators without optional artwork

A port can supply `assets/<namespace>/moddedmc/block_model_fallbacks.json`
in its resources. Map model paths within that namespace to vanilla block
model IDs, for example `{"block/lamp/lit": "minecraft:block/glowstone"}`.
The pack builder applies this to block states, their display bodies and the
default block item. It uses the fallback only when the port ships no matching
model and the namespace has no local asset JAR. A broken installed release
stays visible to the normal missing-art checks.

Keep the map to at most 4,096 entries and both strings to 256 bytes each.
Verify the packaged port alone and again with its local release art.

## Private meshes (versions 1 and 2)

The play channel `moddedmc:private_mesh` carries a viewer-only presentation
lease. No entity is spawned, tracked or saved. The host sends it only to the
selected player; the companion requires a negotiated connection and a matching
current dimension. The packet uses big-endian fields:

- u8 version (1 or 2), u16 key byte length and namespaced ASCII key, u16 dimension
  byte length and namespaced ASCII dimension, u8 TTL in client ticks (0–40).
- TTL zero ends the packet and removes that key. Otherwise: u8 flags (bit 0 =
  first person only), u16 texture ID length and namespaced ASCII texture ID,
  u32 ARGB, three f64 world-origin coordinates, u16 quad count (1–128), then
  four vertices per quad, each five f32 values (local x/y/z, u/v).

All identifiers are at most 256 bytes, coordinates are finite, local coordinates
and UVs are within ±256, degenerate faces are rejected, and the packet is at most
11,200 bytes. The texture must exist in the accepted client resources.
The client retains at most eight leases, replacing a matching key on refresh.
It clears leases on level change/disconnect, expires them without a new packet,
and suppresses first-person-only geometry when the camera is in third person.
Callers should refresh changed geometry or renew a lease before expiry rather
than publish unchanged geometry every frame. See the generic
[`moddedmc:private_mesh` ABI](MOD-ABI.md#version-1-tables).

Version 2 keeps the same packet length and fields, extending flags with bit 1
for world light, bit 2 for continuous one-tick interpolation, and bit 3 for
paired strip endpoint light (requires bit 1). The v1 decoder contract remains
unchanged. The companion samples loaded world light at the rendered vertex
or endpoint center, shares samples across quads in the frame, and uses the
actual interpolated geometry. Unknown flags are rejected. Geometry stays
viewer-private and an omitted interpolation bit or incompatible layout snaps.
The interpolation starts at the currently displayed geometry rather than the
previous target, so early updates do not jump backwards. A repeated identical
lease refresh does not restart the transition.

## Managed inventory presentation (version 1)

The `moddedmc:native_screen` play channel begins with an unsigned version byte
(1) and opcode. A companion advertises support with `[1,0]` on join. The
server opens and synchronizes a native chest menu first. Opcode 1 attaches a
JSON object with `menu` (native sync ID), `token` (unique view ID),
`layout` and `state`. Opcode 3 replaces `state` on the same menu and token.
The companion keeps the native menu, stack identities, cursor and revision.

Layout contains pixel `width`, `height`, an `inventory` array of player X, Y
and hotbar Y, and `slots` with numeric `index`, `role`, `x` and `y`.
Roles 0 through 9 are storage, input, result, control, cursor control,
head, chest, legs, feet and display. Omitted slots are hidden. State contains
plain `text`, `progress` (-1 or a percentage), and a `disabled` bit mask of
control slots. Server packets carry at most 8 KiB.

The companion sends opcode 2 for a control click with a big-endian u64 token,
u32 sequence starting at one, and u8 native slot. The host consumes increasing
sequences only for the player's current valid view and enforces the declared
control and cursor policies. Item moves use ordinary container packets.
Clients without this channel receive the original native chest window and
can invoke existing controls through ordinary clicks.

Opcode 5 adds a search field to the current native chest. Its JSON object
contains `menu`, `token`, initial `input` and `limit` in UTF-16 units (1 to 256).
The client retains the exact menu and forwards ordinary mouse and slot
actions. It submits changes after three quiet client ticks or immediately
on Enter. Right-clicking the field clears it. Inventory and hotbar bindings
are suppressed while editing. Escape closes the screen.

Both search edits and the managed presentation's Apply button send opcode 4
with a big-endian u64 token, u32 increasing sequence and up to 768 bytes of
UTF-8 for search or 150 bytes for Apply. The server rejects control characters,
stale views, invalid UTF-8 and text over the view's limit. A newer edit
during event dispatch replaces the older one.

## Pack inventory screens (version 1)

A mod opens an existing managed inventory menu with the title
`moddedmc:screen/<namespace>:<id>`. The companion recognizes this only on a negotiated
connection and loads `assets/<namespace>/moddedmc/screens.json` from the accepted pack.
The host includes this catalog for registered content namespaces and copies the
referenced PNG from the mod assets (or the owner's local release JAR). Missing
or invalid layouts close the marked menu with a client message.

Each catalog entry is keyed by the screen path and declares:

- `version` (1), `title`, `width`, `height`, `texture` (namespace-relative PNG path),
  `textureWidth`, `textureHeight`; the panel is centered and the atlas starts at (0, 0).
- `containerSlots` (9–54, multiple of nine), `stateSlot` (a reserved,
  non-transferable slot), `slots` (objects with native `index`, `x`, `y`, optional
  `hideWhen` state key). Unlisted container slots are hidden. The existing 36
  player slots follow the declared `inventory` origin (`x`, `y`, `hotbarY`),
  with 18-pixel spacing.
- A slot can name an 18?18 atlas as its `frame`. The companion draws it around
  the active slot. An optional `emptyHint` shows up to 256 characters of plain
  gray text when the pointer is inside the active, empty slot's 16 by 16 area.
  Set `scrollCount` only on a server-owned sample that
  handles right-click to increment and shift-right-click to decrement.
  Each vertical wheel event on a nonempty sample sends one of those native
  clicks within the 1?64 range. The server validates the click and its count.
- `layers` (atlas source `u`, `v`, destination `x`, `y`, `width`, `height`).
  Optional `visibleWhen` gates a layer; optional `fill` clips it from the bottom
  to a state value measured in pixels. Set `horizontal` to fill from the left instead.
  Set `emptySlot` to draw the layer only when the named container slot has no item.
- `buttons` (same rectangles, plus `hoverV`, `pressedV`, `slot`, `label` and
  optional `enabledWhen`). Each is backed by a reserved native menu control slot.
  Left-click goes through the existing pickup action; the server remains authoritative.
  Normally buttons require an empty carried stack. A control in the declared
  `stateSlot` may opt into a nonempty cursor with `cursorWhen`, a bounded state
  key that must be nonzero. Only advertise that state when the server supports
  the corresponding managed cursor action, and authorize only the exact opened
  view and control bit. This does not change transfer or custody of the stack.
  Optional `labelKey` uses a translation key for the button's accessible label;
  absent translations fall back to the literal `label`.
  A button may name an additional `atlas` declared in the layout's `atlases` map.
  Each atlas declares a namespace-relative PNG `texture` and its `width` and `height`.
  Use `visibleWhen` to hide the whole control and `hoverU` for a horizontal
  highlight. A textured button can overlay an `icon` at `u`, `v` in the same
  atlas. An optional `when` flag selects `activeU`, `activeV` on that icon.
  The companion draws the string at `textKey` centered in the button with
  optional ARGB `textColor`. All frames must fit the atlas.
- `labels` (literal `text`, `x`, `y`, ARGB integer `color`). All coordinates
  are relative to the panel. Set `centered` to center the text around `x`.
  The same centering works for `stateLabels` that read a string by `key`.
  Set `titleStyle.hidden` when the panel artwork supplies its own heading.
- A managed panel can declare one `numberField` with `x`, `y`, `width` and
  `height` in place of a recipe book. The field appears when the server attaches
  `native_screen::search_input` with a digit string and length limit. It accepts
  ASCII digits, submits after three idle ticks and flushes on Enter, click
  outside the field or close. The server must validate the submitted string,
  including the empty case, and recheck the view and target before a write.

State is an NBT compound named `moddedmc:screen_state` in the
reserved stack's `minecraft:custom_data`. Missing keys read as zero. A managed
menu can refresh that stack using its existing shared inventory mutation API.
No ABI fields, extra packets, custom client item registries or mod-specific Java
code are needed. The client retains native slot IDs and inventory handling.
The server must deny ordinary transfer of all unlisted slots and control stacks,
and validate every action independently of presentation state.
When the only stale projection is an existing `moddedmc:screen_state` compound
in a nontransferable, non-control native-sized slot, the managed handler refreshes
that marker before processing a click. Item identity, count, all other components,
access permissions and the backing transaction preimage remain exact.

An optional `preview` declares a rig item model, clipped rectangle and pixel
scale. Its state supplies the live carrier's integer `entity` ID and hex
`uuid` (without hyphens); both must match the loaded entity. Optional
`vitals` entries define health and armor atlas rectangles and value positions.
Health follows the carrier and armor follows the first four equipment slots.
The reserved preview marker must not be transferable or persisted as equipment.

The Saint's Dragons Crucible uses the 0.9.88 GUI atlas and coordinates, including
the charge gauge, processing panel, progress strips, locked grid and control
button. Package using `scripts/pack-saints-dragons.ps1` with the released JAR.
## Standalone pack screens (version 2)

Version 2 entries in the same screen catalog declare a background, named
atlases, tab hitboxes, scrollable lists, state-bound labels/layers, paged
text with section links, optional text input, and server-action controls.
The Codex uses the released 393×214 book and tab/icon textures; its ally
controls accept a player name, and refresh and removal use server-owned records.
Optional `previews`
entries declare a selected-row field and a clipped rectangle (`x`, `y`,
`width`, `height`, optional `tab`). The field contains a rig item-model ID
(`rig`), a named rig `texture`, pixel `scale`, and `offsetX`/`offsetY`.
The selected row ID may be a UUID without hyphens: a loaded matching carrier
uses its display clip, otherwise the preview uses a static pose. Preview
animation and rider-seat sampling are isolated from world rendering.
Layers can supply `frames` (atlas names) and `frameTicks` to cycle their
textures. Paged section objects can expose item IDs under the optional pages
`itemField`; the client draws vanilla or server Creative catalog stacks and
their display names.

An optional `dialogue` descriptor defines a text field, delay and character
interval in milliseconds, slide duration, optional voice sound ID and interval,
and speaker entity field and camera duration. The client reveals Unicode code
points on its monotonic clock, gates choices and input until the line is shown,
and lets a click or advance key skip the reveal. The optional arrow atlas
rectangle and normal/ellipsis fade timings replace single continuation choices.
The server's token and action checks are
unchanged.

An optional `form` declares named text fields, a scrollable choice, and the
state field holding its submit action. The server supplies the initial values
using the field names. The companion sends one JSON object as the action's text,
with the selected choice encoded as its zero-based index. Declare the submit
action in `free_text_actions` and validate each value before committing the edit.
The elevator contact uses this to save both floor names and the door setting
together. Layouts may crop their background with `backgroundU`, `backgroundV`,
`backgroundWidth` and `backgroundHeight`, and crop named atlases with `u`, `v`,
`textureWidth` and `textureHeight`. Forms can draw up to four item model icons
from the loaded pack, each with a `model` ID, `x`, `y` and square `size`.

An optional additive version-2 `itemGrids` array declares up to four
standalone visual stock/order panels. Each entry takes a unique state
`source`, optional `tab`, and `x`, `y`, `columns`, `rows`, with 18-pixel cells
(maximum 256 visible cells) and a 9-pixel scroll gutter immediately to the
right. An optional `search:{x,y,width,height}` adds a local filter. These
interactive regions must fit and not overlap each other or existing
interactive controls. Dialogues, forms, books, range boards and map plots are
unchanged; they do not share this grid variant.

The named state field is an array of up to 512 rows, subject to the existing
256 KiB open-state limit and action allowlist. A row has:

- `item`: its namespaced saved logical item ID;
- `carrier` and `model`: for a custom ID, the actual vanilla client carrier
  and item-model resource ID; for ordinary vanilla items, carrier defaults to
  the item itself and the model is optional;
- `stack`: lower-case hex of one exact, uncompressed saved ItemStack NBT
  compound (up to 16 KiB, including its logical id, count and components);
- `count`: an independent nonnegative signed-64-bit decimal stock/order
  amount, not a native inventory stack count;
- optional `label` and `category`: bounded local search terms;
- optional `action`: the server's opaque row action ID, unique among the
  current screen's actionable rows. Omitting it makes the row read-only.

The client decodes each display stack with the live registry, preserving
its exact component data and using one visual item with the independent
quantity overlay. Different component-bearing rows of the same item never
collapse into one row. The tooltip is the actual decoded stack tooltip.
Malformed or unreadable row data disables the grid actions without changing
native inventories. Search filters the provided rows locally by logical ID,
label/category and displayed name; it does not discover more server stock.
The gutter scrolls rows locally (wheel or click). If `wheelAdjust` is true,
the wheel over an actionable item instead submits a quantity gesture.

Click and wheel gestures use one of eight fixed strings:
`click-left`, `click-right`, `click-shift-left`, `click-shift-right`,
`wheel-up`, `wheel-down`, `wheel-shift-up`, `wheel-shift-down`.
The server declares each actionable opaque row ID as text-enabled in
`actions` and lists it in the optional `grid_actions` array (not in
`free_text_actions` or as the screen's `close_action`). The host admits only these fixed gesture strings with
the current one-use session token. The host refuses ordinary direct, close,
upload or variable-text actions whose callback paths could alias a grid gesture.
The host separately advertises its approved grid IDs in `gridActions`; a grid
with an unadmitted row action does not become interactive. It does not accept a client quantity,
item ID or inventory edit as an adjustment. The mod still resolves and
validates its opaque row, ownership/session and exact quantity/payment.
The companion waits for the server reply before another action; local
selection/search/scroll never edits inventory state. Both sides need the matching grid-capable build. Existing version-2 text
screens work unchanged; a pack supporting old companions should provide a
conventional text-only fallback for users without this grid.

An optional `rangeBoard: true` selects a hold-and-release numeric board. Its
named atlases supply `outer`, `bar_bg`, `bar`, `label`, `milestone`, all eight
`frame_*` pieces, and `cursor_left`, `cursor`, `cursor_right`. The optional
`rangeSound` resource ID supplies local selection feedback. State specifies
`title`, `action`, `target` (block XYZ), `face` (vanilla direction ID),
`row_labels`, `min`, `max`, `step`, `row`, `value`, `milestone` (in steps),
`suffix`, `signed` and `nonzero`. The companion opens after five ticks of
holding use on the matching target; release submits the selected zero-based
row and integer value as space-separated text. Pointer and wheel movement
only preview values locally, with Shift selecting milestone increments.
Dismissal cancels the token. The server must validate the target, session,
row and value before committing. A conventional list layout in the same
entry provides the compatibility fallback for older companions.

## Pack wave overlays (version 3)

A version 3 entry in the screen catalog declares `titlePrefix`, optional
`titleKey` for a translated title with the remaining suffix as its argument, a namespace
relative `texture`, `width`, `height`, `textureHeight`, `fillV`, and a
per-game-tick `smoothing` coefficient. On negotiated connections a matching
leased vanilla boss bar is drawn using the pack atlas and interpolated progress.
Removing the lease decays its progress to zero; other boss bars retain their
vanilla rendering. The Saint's Dragons pack stages the released swarm bar.

The optional play channel `moddedmc:pack_screen` uses a two-byte version/opcode
prefix: `[1,0]` advertises support; `[1,1]` opens a screen with UTF-8 JSON
`{id,state,token,replyTo}`; `[1,2]` submits `{token,action,text}`;
`[1,3]` dismisses the current screen with `{token}`.
The host accepts at most 256 KiB of open state and 1 KiB per click. A click
must match the connection's current one-use token and server-provided action
allowlist; text is restricted to 64 slash-free ASCII characters unless the
action is explicitly listed in `free_text_actions` (128 UTF-16 units, no
control characters; the callback must consume the entire suffix). Replies identify
the preceding token so a closed or replaced screen is not reopened.
The mod uses the existing menu callback ABI: a reserved
`moddedmc:pack_screen` button carries JSON `{id,state,actions}` in its
tooltip, where action IDs map to booleans indicating whether text is accepted.
An optional `free_text_actions` array names existing text-enabled actions.
An optional `grid_actions` array names text-enabled opaque item-grid actions
that accept only the eight fixed gesture strings above; the two sets must be disjoint.
An optional `close_action` names a server-selected menu callback for dismissal.
A close consumes only the current token and invokes that action once, without
client-supplied action or text. A reply arriving after dismissal is itself
dismissed so the mod does not retain a session for an invisible screen.
The host removes this marker from fallback dialogs. Validated text is appended
to the action ID after a slash; the receiving mod must still check ownership,
input semantics, and live state.

A standalone layout can declare a top-down `plot` with a field name and a
rectangle defined by `x`, `y`, `width` and `height`. The state field holds up
to 512 ordered integer coordinate pairs. The companion fits the path to the
rectangle at a uniform scale. The layout may omit its background texture to
use the built-in panel. A list can declare `copyField` to copy a row's bounded
string into the local clipboard when clicked. Recruits uses both options
for its patrol editor and shares at most three waypoints per copied segment.

## Owner play test

1. Start a scratch pack server with `create.mmc` and your local Create JAR. Install the companion JAR into a Fabric 26.4.1 instance named **moddedMC** in your launcher.
2. Open that launcher. Select **moddedMC** and press **Play**. Open **Multiplayer** and add the server. Join it and accept the required pack if asked. Expect Create items and placed gears to appear. Check `logs/latest.log` in the instance for `active capabilities 3` and `Loaded verified moddedMC asset pack`.
3. Disconnect. Keep the game port reachable and block only the pack HTTP port from the test client. Rejoin from the prepared instance. Expect the same models and verified asset log using only the existing cache. Restore the pack HTTP route afterward.
4. Join the same server from a stock 26.4.1 installation. Expect a disconnect naming the moddedMC companion and how to obtain it. Then join a moddedMC server with no loaded mods from the stock installation and expect a normal join. Join an ordinary 26.4.1 server from **moddedMC** and expect a normal join with no companion negotiation log for that connection.

## Animated displays

With [GeckoLib 5.5.7](https://modrinth.com/mod/geckolib/version/5.5.7) and Fabric API installed alongside the companion, an item display can render a textured, animated GeckoLib rig. The display's position, transform and light still come from Minecraft. Each display has its own animation playback.

For an item model ID `example:hinge`, add `assets/example/moddedmc/rigs/hinge.json` to a client resource pack.

```json
{
  "geometry": "example:hinge",
  "animations": "example:hinge",
  "texture": "example:textures/entity/hinge.png",
  "clip": "animation.hinge.swing"
}
```

The geometry and animation IDs resolve to `assets/example/geckolib/models/hinge.geo.json` and `assets/example/geckolib/animations/hinge.animation.json`. The texture uses its full resource path. The default clip comes from the descriptor. A server can select another clip in the same animation file by setting the string `moddedmc:rig_clip` in the display item's `minecraft:custom_data`. An unknown clip uses the default. Without GeckoLib or a valid rig, the client renders the regular item model.

Animation `sound_effects` keyframes play locally on the same GeckoLib controller clock as the bones. An effect such as `"click"` resolves in the animation resource's namespace; an explicit ID such as `"minecraft:block.lever.click"` keeps its namespace. The sound is positional and is not played in standalone previews. Mods should leave gameplay sounds on the server and avoid also declaring those cues as local keyframes. The Saints Dragons port preserves the original dragon profiles' server-owned action and vocal sounds while playing Ivy's client animation cues locally.

Optional `scale`, `y_offset` and `yaw_offset` fields adjust the rig relative to the item display. `transition_ticks` (0–20, default 3) controls the animation controller's blending duration. `hide_parts` lists item model IDs used only by the multipart stock model. The companion suppresses those IDs while the replacement rig's resources are available.

A rig can declare an ordered `controllers` array with up to 16 entries, such as
`[{"name":"movement"},{"name":"attack","transition_ticks":1}]`. Each entry has
a unique name and an optional transition length in ticks (0–20, default 3).
Set the `moddedmc:rig_clips` compound in the display item's `minecraft:custom_data`
to map controller names to clip strings. Each controller plays its selected
clip independently. Later controllers override the rotations, positions and
scales they key, while earlier controllers retain the other transforms. Missing
or unknown clips stop their controller. An empty compound stops every controller.
Omit the compound to play the legacy `moddedmc:rig_clip` or the rig's default.

An optional `textures` object maps names to full texture resource IDs. The server can set `moddedmc:rig_texture` in the display stack's `minecraft:custom_data` to select one of those names. An unknown name or unavailable texture uses the descriptor's default `texture`.

`moddedmc:rig_overlay` selects a second, translucent texture from that same
map. The overlay uses the rig's current pose and light. An empty or unknown
name clears the layer. Hidden rigs and GUI previews omit it.

Optional `preview_geometry` references a separate posed GeckoLib geometry for
an unloaded or stored rig in a standalone screen. The pack includes this
geometry with the ordinary rig resources.

An optional `rider_seats` array describes passenger seats in passenger-list order. Each entry requires a `bone` name; optional `x`, `y`, `z` are bone-local offsets in model pixels, `height` is an additional world-space vertical offset in blocks, and `max_age` limits a sample's age in client ticks (default: unlimited). The server associates the body display with its living carrier by setting the integer `moddedmc:rig_mount` in the display stack's `minecraft:custom_data` to the carrier's network entity ID. Missing or negative IDs, missing bones, unloaded displays and expired samples leave normal passenger positioning intact. The companion samples the animated bone with the display's actual transform and updates both rider positioning and interpolated rendering; server mounting and collision remain authoritative.

A seat can also declare `rider_transform` with `x`, `y`, `z` in bone-local blocks and `yaw` in degrees. This transform attaches the rendered rider to the full animated bone rotation and applies the mount body yaw plus the configured yaw correction. Client tick positioning still uses the rig locator in model pixels. Fixed displays evaluate the seat at the requested render time before camera alignment or rider extraction, including when the display is off screen.

A body display can set `moddedmc:rig_sneak_action` to a registered companion key ID. While that display belongs to the local player's vehicle and the player is its first passenger, the companion combines sneak with that key binding and clears sneak in the vanilla input packet. Saint's Dragons sets this field during dry flight on species that require landing before dismount.

A tracked item display can publish a third-person mount camera. In its synchronized
item custom data, `moddedmc:rig_mount` is the vehicle's network entity ID and
`moddedmc:mounted_camera` is a compound with `version` (1), `mount_uuid` (32
lowercase hexadecimal digits), `driver` (the rider's network ID, or -1), and
finite `min_zoom`, `initial_zoom` and `max_zoom` (ordered, from 1 to 32).
The companion checks both vehicle identifiers against the local rider's current
mount. The camera centers horizontally on that mount in third person and
scales the vanilla, collision-clipped distance by `max(0.25, zoom - 4)`.
Entering the driver's seat can switch first person to third-person back.
Leaving the seat restores the previous view if it is still third-person back.
The scroll wheel changes zoom within the supplied bounds while mounted in
third person. A new mount starts at its supplied initial zoom.

An optional `report_bone` names an animated bone whose world position is sent by the local first rider at most once per client tick. The negotiated player-actions channel uses version 1, opcode 6, signed big-endian entity ID, one-byte ASCII name length (1–64), name, then three big-endian doubles. The server validates the reporting player, tracked carrier, rate, coordinates and freshness before exposing the position to mods; the mod supplies the fallback and any tighter bounds. Reports do not move entities by themselves.

An `.mmc` can supply the descriptor and its referenced files under `assets/`. The host finds rigs for registered standalone item model IDs and adds the descriptor and its geometry, animations and texture to the generated server resource pack. This uses the same pack acceptance and hashed asset cache as stock models.

### Alex's Mobs release assets

The original Alex's Mobs 1.22.9 uses Citadel Java models rather than GeckoLib
geometry. Its original audio and model data can be staged separately from the Rust port:

```powershell
scripts/pack-alexs-mobs.ps1
```

Run this locally only with assets you have permission to distribute to the
players on your server. Full staging copies the original namespaced audio,
textures, models, particles, dictionary pages and translations into the local
pack input. The wrapper also copies the released English dictionary entries
into server-readable resources so the native index can open their paginated
prose without a client-side Java book implementation. It generates modern item definition descriptors for ordinary
generated and handheld item models, leaving predicate and builtin renderer
ports separate. The existing host loaders serve supported definitions and
their dependencies. Without `--all-assets`, only the selected sound, particle,
banner and optional mob-model assets are staged. Neither mode commits release
assets or bundles the original JAR. With the matching source checkout, the tool
also extracts exact cuboids, local pivots, parent links, UV offsets, mirror
flags, four release textures, and explicit Citadel animation keyframes. It
rejects unsupported constructor or keyframe statements rather than silently
dropping them. Omit `--source` to skip the Citadel model extraction.

The host includes `assets/<namespace>/moddedmc/mob_models/<mob-path>.json`
for registered mob kinds only, with all referenced entity PNGs. Version 1
preserves the Citadel pixel and radian coordinate convention; parts have
`name`, optional `parent`, `pivot`, `rotation`, and `cubes`, each with
`uv`, `origin`, `size`, `inflate`, and `mirror`. `keyframes` holds named
animation sequences of tick durations and ordered `move`, `rotate`, and
`scale` transforms. A `scale` transform gives the part's absolute X, Y and Z
factors from 0 to 16. Each part can have one scale transform per keyframe,
and a missing scale transform uses `[1, 1, 1]`.
Optional `scale`, `hidden` part names and `variant_textures` map the
source renderer's fixed settings and alternate skins. `variant_hidden` maps
presentation variants to additional hidden part names. Optional `shadow_radius`
sets an absolute world-block radius from 0 to 32 before vanilla computes the
shadow geometry; absence preserves the carrier renderer's normal radius.
Optional ambient_particles selects a particle profile, size_part, size_offset
and spread_offset. The current named part's U scale plus size_offset determines
size; ceil(size) particles spawn uniformly within a cube of width size plus
spread_offset, centered on the living carrier each local entity tick. Both
count and width are bounded to 32.
`hold_final_poses`
lists animations whose last transform remains active until the pose changes.
Optional `loop_poses` is a nonempty list of unique, existing names with
nonempty keyframe sequences. A pose may not be both looped and held-final.
For a loop, the first keyframe interpolates from the last authored transform
(instead of the base pose), making the wrap continuous; the declared tick
durations repeat on the synchronized pose clock until the pose changes.
The renderer and animation sample use the same cycle-relative phase, reducing
whole ticks before float interpolation, while the cumulative elapsed pose age
is unchanged. Without this declaration the finite/held behavior is unchanged.
Optional `base_parts` selects which named parts draw their own cubes in the
base pass (default: all). Up to eight named `materials` specify a declared
entity `texture`, a `mode` (`cutout`, `translucent`, or `emissive`) and a
nonempty list of `parts`. Each pass draws only its selected cubes but still
inherits parent transforms. Hidden parts hide their descendants in every pass.
Parts may additionally contain `faces`: a list of triangles or quads, each
with three or four `[x, y, z, u, v]` vertices in model pixels and normalized
texture coordinates. The 2,048 primitive limit counts both faces and cubes.
An optional nonzero three-axis `face_normal` on a part replaces the calculated
lighting normal of its explicit faces with a normalized model-space vector.
The vertices must still form a nondegenerate face; cubes retain their own normals.
An optional material `uv_scale_part` names the part whose dynamic UV scale
multiplies that pass's texture coordinates.
Translucent materials may specify `vertex_wave` with three-axis `amplitude`
(signed blocks, at most one in magnitude), `phase` (radians, magnitude at
most 16), `speed` (radians per normalized 24,000-tick game-time cycle,
magnitude at most 6000) and boolean `absolute_y`. Each emitted position is
offset by its own sine wave after the part and entity pose transforms; the Y
wave may be made nonnegative before multiplying by amplitude. Normals, UVs,
light and tint are preserved. This permits bounded animated gel materials
without loading arbitrary resource-pack shader code.
An optional `scatter` definition repeats one existing root leaf part with
`part`, name `prefix`, one-based `first` index, `limit` (1–512),
three-axis `frequency` and `phase` (finite within ±16). The expanded
instance names must not collide with authored parts and the repeated geometry
cannot exceed 2,048 primitives per pass. The companion reuses the template's
baked geometry in each material that selects it. Only the server's public
scatter descriptor determines the active range and transforms.
The companion bakes
native model parts, replaces the carrier's body submission and suppresses
carrier-specific render layers only when the exact live mob has a valid model.
The normal carrier remains the fallback. Explicit keyframes interpolate using
the synchronized pose age. Procedural locomotion, juvenile
scaling and source-specific animation triggers remain to be ported.

### Registered mob identity

When both sides negotiate `0x00004000`, the host sends `moddedmc:mob_identity`
after the spawn and metadata packets for each tracked registered mob. The
payload is at most 32,768 bytes. It contains version 1 (one byte), a big-endian
signed 32-bit entity ID, 16 UUID bytes and the ASCII namespaced species ID
in the remaining bytes. Only registered non-vanilla IDs are valid.

The companion attaches the ID to the matching live carrier instance.
`MobPresentation.registryIdentity` can identify the species even when it has
no animation. The identity expires with that instance. Earlier servers and
companions still use the transient presentation or the carrier type.
The identity alone supplies no model, pose or animation.

### Native mob presentation state

The play channel `moddedmc:mob_presentation` carries a UTF-8 JSON object up to
32,768 bytes: `version` (1), `entity` (network ID), `uuid`, `kind` (registered
mob ID), `pose`, `variant`, and `age` (elapsed server ticks since the pose or
variant changed, saturated at u32 maximum), and optional `overlay`. A model's
`overlay_textures` map selects from its declared textures to draw a second
layer on the current pose. Its optional `overlay_mode` is `translucent`
(the existing default) or `cutout` (the stock entity cutout render type).
An explicit mode requires at least one declared overlay texture; unsupported
modes or non-string values reject that model definition. This does not change
base material, visibility, geometry, attachments or pose age. Overlay changes
retain the pose age.
An optional `overlay_attachments` map selects up to eight baked display parts
per overlay name (up to 64 names). Each entry names an existing `bone`, a
`model` item ID under `moddedmc/parts/`, a `translation` in bone-local blocks
(each component within ±4), and XYZ `rotation` in degrees (within ±360).
The part uses its authored block origin and inherits the full sampled ancestor
pose, visibility and scale. The overlay selector can select attachments without
selecting a texture; clearing it removes the parts without restarting animation.
Optional `equipment_anchors` is a nonempty array of up to two entries for
living custom models. Each entry contains a unique `slot` (`mainhand` or
`offhand`), an existing `bone`, a bone-local block `translation` (each
component within ±4), and XYZ `rotation` in degrees (within ±360).
For example, an anchor can place the actual main-hand stack at a bone named
`right_hand`:
```json
{"equipment_anchors":[{"slot":"mainhand","bone":"right_hand",
  "translation":[0,0,0],"rotation":[0,0,0]}]}
```
The native tracked stack and its existing component-dependent item model
are resolved during that living carrier's render-state extraction; empty
hands emit nothing. The main/offhand slot selects the stack, and the
carrier's actual dominant arm selects its corresponding third-person left
or right item-display context. The authored attachment inherits the
sampled animated bone and visible ancestors (including scale), without
the baked-display-part origin offset. This draws each declared hand once
on the visible base custom frame, not in overlay/material passes or on
scattered copies. It does not enable the suppressed vanilla carrier
layers, reconstruct items from presentation packets, attach armor, or
render equipment for nonliving actors. Without the declaration, existing
custom-model and overlay-attachment behavior is unchanged.
Optional `parts` holds a complete map of up to 64 named transforms. Each
entry has three-component `translation` (pixels), `rotation` (radians),
`scale` (0 to 16), optional two-component `uv_scale` (0 to 16, default
`[1, 1]`), and boolean `visible`. Translation and rotation are
finite and bounded to ±4096. These offsets and scale multipliers apply
after the authored pose; visibility overrides its default for that part.
Unmentioned parts retain the authored pose. Consecutive samples interpolate
over one client tick; a first or replayed sample is applied immediately.
An optional `scatter` object carries `part`, inclusive one-based u32
`first` and `last` indices, `previous_last`, `seed`, `ticks`, merge
`progress` (0–1), `spread` and `bob` (0–16), row-major nine-component
`basis`, three-component `origin` (each entry within ±256), and
`scale` (0–16). The seeded offsets and periodic motion are transformed by
the basis and origin. Consecutive samples of the same template and seed
interpolate over one client tick. The descriptor is constant size regardless
of instance count; the authored render limit bounds the emitted geometry.
The optional `actor` object is version 1 of the named nonliving interaction
actor's visual profile: `orientation` is `motion` or fixed world `upright`,
`material` is `cutout` or `translucent`, and `argb` is an exact unsigned
32-bit packed tint (cutout requires alpha 255). Missing actor style preserves
the current motion-derived yaw/pitch, opaque white and cutout. Upright fixes
both render rotations to world axes; it does not alter the actor's motion.
Translucent submission uses the same authored pose, texture and model with the
specified tint/opacity. Invisible glowing outline remains the original
outline pass. A style-only change preserves pose age. The mod, not this
channel, maintains any saved semantic phase and reasserts it after load.

The host sends changed state,
replays to newly tracking players, and refreshes unchanged entries every 450
ticks for companions that negotiate capability `0x00000200` (or every 45 ticks
for older companions). The companion matches the live entity ID and UUID before
returning state to a renderer, expires state after 600 ticks without refresh
(60 ticks on older companions), and clears the catalog on disconnect or
dimension change. Stock clients ignore the
channel. No Java source model or animation code is transferred by it.

### Carrier dimensions

The play channel `moddedmc:entity_dimensions` sends the effective dimensions
of a mob registered with `mob_geometry` after its spawn packet and when its
size changes. Version 1 is 33 bytes in network byte order. It contains a u8
version, an i32 network entity ID, the two u64 halves of its UUID, and f32
width, height and eye height. All dimensions are in blocks and already
include the server's age and attribute scaling.

The negotiated companion applies each update to the living entity with that
ID and UUID and rebuilds its bounding box immediately. The dimensions follow
the entity's lifetime and apply to picking, interaction reach and the hitbox
debug view. A carrier still uses its usual attachment points.

### Worn armor

A pack may supply `assets/<namespace>/moddedmc/armor.json`, an object keyed by armor set.
Each entry can declare `version: 1`. Existing entries without a version use v1.
Each set lists exactly four `items` (the item-model IDs sent on the wire, in head,
chest, legs and feet order) and one or more full resource IDs in `textures`.
For a standard humanoid model, optional `inner_texture` selects the leggings
texture and `frame_ms` sets the outer texture's frame interval (default 150).
For a GeckoLib model, `geometry` and `animations` refer to the same resource
paths as display rigs. The companion attaches the armor segments to the
vanilla humanoid model's current pose and renders only the equipped slot.
The default head bone is `armorHead`; `head_bone` can override it.
An optional `glow` is a separate emissive texture. `glide` and `flap` identify
animation clips, `flap_sound` identifies the entity-bound boost sound used to
trigger the flap on its wearer, and `dive` maps bone names to rotation
deltas in degrees. Flight animations require the complete set and fall-flying.
A single equipped item can use `item_parts` without geometry. A chest item may also define
`textures` for its outer chest armor and `inner_texture` for a thinner chest
layer under it. The chest stack's equippable component must declare an asset ID
so vanilla includes it in the render state.
Put `minecraft:air` in its three unused slots. Each part references a pack
item model from `display_parts.json` and accepts a humanoid `bone` (body,
head, left_arm, right_arm, left_leg or right_leg), an `offset` in blocks,
`yaw` in degrees, and a `pivot` and `spin_x` in degrees per tick for
rotation around the model's X axis. Parts follow the chosen bone in the
humanoid's pose. The default bone is body.
An optional ordered list of `tint_keys` (up to four namespaced custom-data
integer keys) supplies the worn stack's first present RGB color to the part's
`minecraft:dye` item tint. Otherwise the model's tint default is used.

An optional `air_bar` object displays the remaining air on the item stack.

An armor entry with an `air_bar` may list up to 64 native item-model IDs in `powered_tools`. When the local player wears charged compatible armor, the listed tool shows the mean rounded air-bar width and the color of the armor with the least remaining air. When its user has no charged armor, the tool uses its normal durability bar.
It reads `data_key` from the stack's custom data and uses the `base` capacity
plus `per_level` for each level of `enchantment`. `color` is an RGB integer.

The host collects these referenced resources into the generated pack. Missing
geometry or GeckoLib leaves the vanilla armor layer intact.

Saint's Dragons 0.9.88 supplies GeckoLib geometry for Dragonlord and Blood
Tempest; Draconian uses the vanilla humanoid model with four released outer
texture frames and a static inner texture. Nulljaw's cloak is a dragon ability,
not a wearable set. No armor glowmask is present in that release.

### Local FOV and moving audio (version 1)

`moddedmc:local_fov` sends a version byte, signed big-endian i32 player
entity ID, f32 scale and u16 tick duration. Apply the scale to the local
first-person world camera only. Zero duration clears it. Expiry, player
replacement, death, world change and disconnect also clear it.

`moddedmc:mount_hint` sends a version byte (1), a signed big-endian i32 mount
entity ID, an unsigned big-endian u16 duration and up to 128 bytes of plain
UTF-8. The companion clears the line on dismount, world change, death,
disconnect or lease expiry. Duration zero clears it immediately.

`moddedmc:mount_choices` starts with version byte 1, signed big-endian i32
mount entity ID, unsigned big-endian u16 duration, and u8 row count (0–8).
Each row has u8 model identifier length (1–128), big-endian u32 item count
(0–99999), u8 selected flag (0 or 1), and the identifier's ASCII bytes.
At most one row is selected. Empty rows or duration zero clear the lease.
The companion binds the display to the current mount and world; while the
mounted pointer is active, an all-zero stock display leaves scrolling to
ordinary controls.

`moddedmc:entity_audio` sends JSON version 1. A start pairs an entity ID and
UUID, sound key, category, pitch, volume, duration, loop flag and playback
UUID with the next matching native entity-sound packet. A stop names
the entity and sound key. An update supplies the entity and playback
identity, remaining duration, pitch and volume with `update: true`. The
companion applies it to a matching instance without retriggering playback.
Active loops and records replay the current lease when a player starts
tracking the entity. The companion follows the matched entity until the
lease expires, the entity leaves or the world changes.

### Procedural arc displays

An item display can also supply `moddedmc:arc` in its item's `minecraft:custom_data`.
This is a compound with float `x`, `y`, `z` (end minus start in blocks; the display
is placed at the midpoint), integer `lifetime` (1–200 client ticks), integer
`seed`, float `scale` (0.1–2), and numeric `grow` (zero for flicker/fade,
nonzero for grow/flash/retract). The `layers` list contains up to four lists
of seven floats in [0,1]: scale multiplier, width factor, jitter factor, red,
green, blue, alpha. The companion renders seven seeded segments per layer as
crossed lightning ribbons. The normal item is hidden and the server removes
the transient display at expiration. This path does not require GeckoLib.

The same display path accepts `moddedmc:ribbon`, with float segment offsets
`x`, `y`, `z`, integer `lifetime` (1–200), numeric `flat` (one plane
instead of two crossed planes), and up to four layer compounds. Each layer
specifies a full resource texture prefix without `.png`, integer `frames`
(1–64; numbered from zero when greater than one), float half-width `width`
in blocks (0–32), float `alpha`, optional float RGB tint `r`, `g`, `b`
in [0,1], and integer `repeats` (1–64). Textures are distributed through
the registered item's model dependencies. The server owns the display lease.

An item display can supply `moddedmc:oriented_ring` with a full texture identifier
(including `.png`), float `yaw` and `pitch` in radians, positive float `scale`
(at most 32), and integer `lifetime` (1–200 client ticks). It renders a
double-sided oriented quad with the SonicRing expansion/retraction and smooth
alpha curves. The server owns the display lease, as for ribbons.

For a GeckoLib body rig, numeric `moddedmc:rig_hidden` in custom data
suppresses the body geometry while retaining animated rider-seat sampling.
Optional rig definition `equipment_layers` lists up to two texture identifiers
in saddle, chest order. The item's numeric `moddedmc:rig_equipment` bitmask
selects the corresponding overlays (1 = saddle, 2 = chest). They use the same
animated geometry as the body.

## Item display parts

A mod can put an object mapping part paths to block or item models in `assets/<namespace>/moddedmc/display_parts.json`. For example, `{"hinge/arm": "example:block/hinge_arm"}` supplies the item model `example:moddedmc/parts/hinge/arm`. Put that ID in a vanilla item's `minecraft:item_model` component and show it with the existing item display interface. The generated resource pack includes the referenced model and textures. This works in stock clients and requires no additional registry entries.

### Textured display meshes

An item display can replace its item geometry with a pack-defined mesh, without GeckoLib.
For item model `example:moddedmc/parts/hinge/arm`, ship
`assets/example/moddedmc/meshes/moddedmc/parts/hinge/arm.json`:

```json
{
  "version": 1,
  "layers": [{
    "texture": "example:textures/block/arm.png",
    "full_bright": true,
    "rotation": {"axis": "y", "pivot": [0.5,0,0.5], "degrees_per_tick": 12},
    "uv_scroll": [0.125,0],
    "quads": [[[0,0,0,0,1], [1,0,0,1,1], [1,1,0,1,0], [0,1,0,0,0]]]
  }]
}
```

Each quad contains four ordered vertices, each `[x,y,z,u,v]`. Positions are in
display-local blocks and UVs are normalized texture coordinates. Winding determines
the face normal. Layers select a full PNG resource ID and optionally full brightness
(default false). Optional `blend` selects `cutout` (the default), `translucent` or
`additive` for transparent materials and emissive glow. The display's ordinary
transform and light apply. The host copies
descriptors and textures for declared display parts, standalone items and generated
block overlays. The client reloads definitions with the pack and ignores invalid or
missing resources. Limits are 2 MiB per descriptor, 32 layers and 8192 quads.
Optional layer rotation uses a local positive X, Y or Z axis (`"x"`, `"y"`, `"z"`),
a pivot in display-local blocks (each component within ±256), and signed degrees
per tick (within ±360). Optional `uv_scroll` supplies signed U and V texture
repeats per tick (within ±1); use a repeating standalone texture. Both sample
the display's client age including partial ticks; they require no server animation
packets and restart when the display is recreated. Each layer can animate separately.
Mods can select different mesh descriptors by changing the item model. A transient
display stack may also carry `moddedmc:mounted_mesh` in `minecraft:custom_data`,
with the runtime `mount` entity ID and the alternate `model` resource ID. Only a
first-person viewer actually riding that entity selects the alternate mesh; all
other viewers use the original mesh. Missing alternate definitions fall back to
the original. Both models must be included in the generated pack. The same display
transform and lighting apply to either model.

Mesh item stacks may also carry `moddedmc:display_glyphs` in their custom data:
a list of up to 16 local luminous text elements. Each compound contains literal
`text` (up to eight code points), `x`, `y`, `z` (local block coordinates, ±4),
`scale` (positive, at most 0.5 blocks per font pixel), `height` (baseline offset
in font pixels, ±16), optional `roll` (degrees, ±360), and `bright` and `dark`
24-bit RGB colors. The front and rear electrodes render at full brightness with
a small deterministic flicker and a recessed shadow. Invalid lists are ignored;
the mesh still renders. These are world-space glyphs, not camera-facing labels
or dynamic text components.

For release assets supplied as a textured triangle or quad OBJ, a `display_parts.json`
entry may instead be an object with `obj` (a fully qualified `models/*.obj`
asset ID) and `textures` (OBJ `usemtl` names mapped to full PNG resource IDs).
The host converts the explicit asset to the same bounded mesh format, preserving
vertex coordinates, winding and normalized UVs (flipping V from OBJ convention).
Only positive vertex/UV indices and triangle or quad faces are accepted; a triangle
repeats its final vertex for the quad submission. Unsupported or
missing geometry is reported and uses an empty item fallback. No arbitrary OBJ
loader runs on the client. Item and tag visibility rules apply before mesh submission.

### Fluid volumes

For a tank or open vessel, a transient item display can carry
`moddedmc:fluid_box` in its item's `minecraft:custom_data`. The compound contains
positive `height` (at most one block), `depth` (half the Z extent, at most 0.5),
and up to 16 ordered, non-overlapping `segments`. Each segment contains local
`x0` and `x1` in [-0.5, 0.5], a block-atlas `sprite` resource identifier,
and RGB `color`; optional `water_tint`, `emissive`, and vanilla
`potion_contents` set the material tint and lighting. The ordinary display
transform places the vessel geometry. Its top and side faces use the animated
block atlas and translucent rendering. Invalid descriptors are hidden, and
segments with absent sprites are not replaced by a carrier model.

Registered native fluid sprites already have an atlas entry. Virtual fluids
can supply `assets/<namespace>/moddedmc/fluid_sprites.json`, an array of
namespace-owned texture IDs without the PNG suffix. The host includes each
texture and its animation metadata, using `block/moddedmc/fluid/<path>` as
the atlas alias for paths outside `block/`. This requires no additional
registry entries or ABI changes.

Transient item displays for open vessels may set the boolean
`moddedmc:display_light_above` in custom data to sample the actual world
light one block above their anchor (including attenuated light from the four
adjacent cells) rather than inside an opaque wire carrier.
This is not a full-bright override and remains responsive to world lighting.

Transformed item-display parts sharing an anchor may instead supply
`moddedmc:display_light_offset` as an NBT int array of three block offsets
relative to their anchor. The companion samples the loaded target cell each
frame (each offset is bounded to 1024 blocks); otherwise it retains the
normal display lighting. This lets a curved track's pieces use their own
segment light without moving their primary-endpoint ownership.

## Scaffolding shapes

The verified pack can include `assets/moddedmc/moddedmc/scaffolding.json`. Each wire state ID maps to a bottom flag, the placed block item's model identifier, and an optional map of base texture identifiers to connected texture sheet sizes. The connected texture is the base identifier with `_connected` appended. Sheets with two tiles per side apply to horizontal faces and eight-tile sheets apply to vertical faces. The host uses dedicated trapdoor states for this content. The companion uses the flag to select the standing collision and outline shapes, and the model identifier to show the full placement outline when the player holds the matching block. The mapping belongs to the current connection and is released at disconnect.

The verified pack can include `assets/moddedmc/moddedmc/sliding_door_shapes.json`. Each numerical door wire-state ID maps to collision and outline boxes in block-local units. Each box lists minimum X, Y and Z followed by maximum X, Y and Z. Coordinates can span from -1 to 2 for doors that extend into adjacent blocks. An empty box list keeps the wire state's vanilla shape and still makes that state eligible for mounted use. The companion applies those boxes only to the listed door states and checks neighboring cells for a selection hit. The mapping belongs to the current connection.

## Use on Note Block carriers

On a negotiated pre-use server, the companion reads the verified server pack's
Note Block variants. A non-default state with a mod model may be a rendering
carrier rather than a playable Note Block. The client skips only that carrier's
vanilla tuning prediction, so normal item use can fall through to the offhand.
The server still receives the main-hand request first and decides which use
consumes the click. Vanilla note models and other carrier families are unchanged.

## Trapdoor shapes and textures

The verified pack can include `assets/moddedmc/moddedmc/trapdoors.json`, an array of trapdoor carrier state IDs. The companion uses these IDs to let the server handle hand toggles and to hide the shared faces of matching trapdoors. The carrier's `powered` value selects the trapdoor material. The server keeps redstone power separately.

The optional `assets/moddedmc/moddedmc/trapdoor-textures.json` lists base texture identifiers with 8 by 8 connected sheets embedded in the pack. The companion uses the `_connected` version of the sprite on matching trapdoor quads. Closed trapdoors connect according to their placement half. Open trapdoors use their hinge axes and directions.

When moving block use was negotiated, a use click on a trapdoor display sends the display entity ID as one signed big-endian 32-bit integer on the play channel `moddedmc:block_display_use`. The companion uses the interpolated block transform and clips against the vanilla crosshair hit. The server reconstructs the ray from the player's current eye position, look direction and block reach. The owning mod checks the same contraption's block shapes and applies the state change.

## Local measurement tools

A registered item can opt into client-local Manhattan measurement by shipping
`assets/<namespace>/moddedmc/measurement_tools/<item>.json`. For example:

```json
{
  "version": 1,
  "anchor_key": "example:bounds_pos",
  "unset_y": -999,
  "max_distance": 48,
  "model_prefix": "example:item/measure_"
}
```

The named custom-data component key contains an integer array of exactly three
block coordinates; the configured Y sentinel means unbound. The host includes
the models named by the prefix followed by each integer from zero through the
maximum (1–128), and generates corresponding item definitions. Both identifiers
must belong to the item's namespace. Only registered items with a complete
model family receive the descriptor in the verified pack.

The companion uses the actual client block pick, including effective interaction
reach, noncolliding outlines and entity occlusion. It selects the main-hand
tool before the offhand tool, renders the inclusive distance and the joined
X/Y/Z outline, and locally substitutes the model for the capped raw distance.
Air, misses, entities and unbound items fall back to their normal presentation.
The capped label has a plus suffix and the outline still spans the actual endpoints.

Version 2 counts both endpoints before applying the cap. Its model indices run
from one through `max_distance` and wrap back to one on longer readings. The
default cap is `max_distance`. A positive integer `<item>.maxCountingRange` in
`config/<namespace>-client.properties` overrides the cap without changing the
model cycle. Missing, invalid or nonpositive settings use the default.

Players can set `<item>.highlightColor=r,g,b,a` in their local
`config/<namespace>-client.properties`, using four values between zero and one.
The default is the normal black outline at 40 percent opacity. Invalid values
fall back to the default, and non-measurement block outlines are unaffected.
The calculation uses the current dimension and stack on every frame. No packets,
inventory mutation, world entities or mod ABI extensions are needed; the
nonlocal item model remains unchanged.

## Server Mods Creative tab

A Creative player using the companion sees **Server Mods** when the connected server supplies a catalog. Entries carry the item names, models, and components sent by the server during normal play. Taking a stack uses the normal Creative inventory action. The server checks the player's game mode.

A pack can include `assets/<namespace>/moddedmc/creative.json` with a JSON array of item paths in display order. For example, `["bucket_of_moop", "dragonlord_sword"]` lists those two registered items within that namespace. The host includes registered block items too, skips missing and repeated entries, and orders namespaces alphabetically. Display models and other internal items stay out of the tab unless listed. An owned standalone item marked with the optional `moddedmc:items.hide_from_creative` operation is always omitted from this catalog, including listed component variants; its model, registration and command access are unaffected.

The host puts a versioned, bounded stack catalog in the verified resource pack. The companion uses it for the current connection and clears it on disconnect. Players can also obtain items through normal gameplay and commands.

To list distinct stacks for one item, mix paths and objects in the same array. Each object supplies a local item path and either or both of `minecraft:custom_data` and `minecraft:custom_model_data`. The server controls the item model and count. For example, this lists a plain item and a second version with a marker and a model flag.

```json
[
  "token",
  {
    "item": "token",
    "components": {
      "minecraft:custom_data": {"demo_variant": "green"},
      "minecraft:custom_model_data": {"flags": [true]}
    }
  }
]
```

Keep each file within 512 KiB and each patch within 16 KiB. Custom data is an object with up to eight levels of nesting. Use signed 64-bit integers or smaller, and omit missing values instead of writing `null`. The host skips invalid entries, unregistered items and duplicate stacks. Use a template marker for fresh entities or containers. Assign a unique identity on use so copies taken from Creative stay independent.

## C5 extension

### Logical block shapes

Capability bit 32 negotiates position-specific logical block shapes.
The verified pack's `assets/moddedmc/moddedmc/logical_block_shapes.json`
contains a deduplicated `shapes` array of outline/collision definitions and
a `states` object mapping logical state IDs to [wire carrier ID, shape index].
Empty collision lists are distinct from nonempty selection outlines. This
extends the existing full-cube carrier fallback without reserving wire IDs.
An optional `player_collision` list overrides collision only for a real
player entity's movement context at the same logical state and wire carrier.
An empty list means pass-through for that context; absent means the normal
collision. Non-player, context-free, support, visual and selection queries
retain their previous shapes. Older companions ignore the optional list.
An optional `hidden_carriers` object maps logical wall states to their wire
carrier IDs. Native wall overlays replace terrain quads only at matching
logical positions; vanilla walls, collision and waterlogging are unchanged.
The companion invalidates the affected terrain section when that mapping
changes, including a native-to-vanilla replacement on the same wire state.

The optional `assets/moddedmc/moddedmc/dark_carriers.json` lists reserved
wire state IDs whose vanilla emission would make an unlit native block glow.
The companion removes that emission floor for the session. Actual block light
still comes from the world, including brighter states sharing a carrier. The
server sends changed light sections to nearby viewers when native lighting
differs from the carrier, including across chunk boundaries.

When static custom block states overflow the stock carrier pool, the pack also
includes `assets/moddedmc/moddedmc/logical_block_models.json` with a
deduplicated `models` array of `[model_id, x, y, uvlock]` entries and a `states`
object mapping logical state IDs to `[wire_carrier_id, model_index]`. The
companion registers and bakes those models during `ModelManager` reload, swaps
the baked `BlockStateModel` during chunk section meshing whenever the position's
logical state matches its carrier, and invalidates affected sections when
`moddedmc:logical_shapes` updates arrive. No display entities are spawned for
these blocks.

Play channel `moddedmc:logical_shapes` uses big-endian version 1:
u8 version, u8 mode (0 section replacement, 1 section delta), i32 section
X/Y/Z, u16 count (0..4096), then count pairs of u16 local index and u32
logical state ID (0 deletes a mapping). The local index is x | z << 4 |
y << 8. Initial nonempty logical sections are encoded under the same read
lock as the vanilla block palettes, cached with the vanilla chunk, and sent
after the corresponding chunk. Subsequent block updates send logical deltas
even when two states project to the same carrier. Chunk load/unload and
dimension/connection changes invalidate mappings. Shape queries also check
the actual carrier before applying a logical shape.

Capability bit 128, negotiated with bit 32, allows version 2 replacements.
Version 2 uses the same header and carries count records of u16 start
index, u16 run length and u32 logical state ID. Runs cover consecutive
positions in the same local index order. A replacement clears positions not
covered by a run. The server can still use version 1 for sparse replacements,
and all deltas use version 1. Clients negotiating only bit 32 receive version 1.

The selection and collision overrides are deliberately separate. The optional
player list predicts one registered server shape; server-side contextual
collision remains authoritative and the logical state packets are unchanged.

Add renderer capabilities to the configuration answer and carry the negotiated flags into play. Send versioned per-pack definitions and connection-local slot mappings. Keep the stock carrier path until a connection has accepted the relevant definitions. Kinetic rendering needs position, axis, signed RPM and a tick reference. Animated displays already use the item model ID and the server resource pack for rig delivery.

## Named player statistics

Opening Statistics requests the current player's registered named counters on
`moddedmc:named_statistics`. The request is one version byte (1). The response
starts with that byte and contains a UTF-8 JSON object mapping resource IDs
to nonnegative counts, up to 256 KiB including the version. The companion
adds the counters to General and uses `stat.<namespace>.<path>` translations
with the resource IDs as fallbacks. Vanilla statistics use their own packet.

## Block entity resident presentation

A block entity snapshot can include a `residents` array with up to two public
villager appearances. Each entry has namespaced `type` and `profession` IDs
and boolean `baby` and `zombified` fields. The companion positions
non-interactive vanilla villager models above the block and discards them
with the rest of the projection on chunk unload, dimension change or clear.

A `timed_model` snapshot can project a bounded pack-baked model at the cell
center. It contains the item-model ID `model`, a string `incarnation` for the
live block entity, integer `remaining` and `lifetime` ticks (lifetime 1–12000),
and bounded `amplitude` and `frequency` for the scale oscillation. The scale is
`(remaining - partialTick - amplitude * sin((gameTime + partialTick) * frequency)) / lifetime`.
The renderer uses at most 64 quads from one baked item layer and skips
nonpositive scales. `cloud: true` selects environment cloud color, full-bright
cloud face shading, cloud particles and rain drips. The projection is discarded
when the cell changes, the chunk unloads or the snapshot is cleared. The host
owns the countdown and the underlying block collision and selection shape.

A block entity snapshot may opt in to a **positional sound-event lease** with
`positional_loop`. This is separate from the legacy grouped `ambient_loop`
and from player-scoped music. The exact version-1 object fields are:

```json
{"positional_loop":{"version":1,"incarnation":"example-1","renewal":0,"active":true,"sound":"example:ambient_motor","gain":0.5,"pitch":1.0,"fade_in_ticks":10,"fade_out_ticks":10,"lease_ticks":40}}
```

The producer supplies a public alphanumeric/underscore/hyphen incarnation
(1–64 characters, unique to this live block entity), an integer renewal
counter/token (0–4294967295), a boolean `active`, a canonical fully namespaced
sound-event ID (at most 128 characters), finite gain in (0, 1], pitch in
[0.5, 2], integer fade durations in 0–1200 client ticks, and an integer lease
duration in 1–1200 client ticks. The existing host sends only changed
snapshots to an already watching client; change `renewal` before expiration
even when the sound, power and all other properties stay the same.
Renewal resets only the remaining lease, not the voice or progress of a
fade. The counter is a dirty-snapshot token, not a transport sequence number.

One voice belongs to each loaded position, with the snapshot's block kind,
exact observed stock carrier state and producer incarnation. The optional
effect has a separate 64-cell admission limit. Additional cells are ignored
until room is available. The normal client sound manager receives a looping
block-category event at the actual cell center with non-relative, linear
distance attenuation. The client ticks each admitted gain independently from
zero to its declared gain. A valid `active:false` update with the same
identity and sound profile fades from the current gain to zero and stops
that voice; reversal during a fade starts from the current gain. Zero
duration is immediate. A changed sound profile replaces the old voice, and
a missing or malformed descriptor in an otherwise valid snapshot, expired
leases, unloaded chunks, carrier mismatch, snapshot clear, disconnect and
level changes stop only the positional effect immediately. A malformed whole
packet is ignored by the existing envelope decoder, so the lease still
expires. A paused client does not advance fades or expiry, but still checks
source validity.

The producer must change its incarnation on replacement even if the new
block has an indistinguishable stock carrier. No stale voice transfers to
a different observed carrier, even for a valid subsequent snapshot; therefore
smooth power-state changes across different carriers are not established by
this seam. Power selection and the duration of the renewal are mod-owned.
The snapshot field and heartbeat are excluded from ordinary display and
grouped-audio comparisons. This is only the generic #2168 code path:
actual client event availability, audible attenuation/fades, a native
mod producer, and in-game reload/reconnect remain separate acceptance.
An unchanged live lease does not try to recreate a voice lost externally
by the sound manager (for example, during a resource reload). Re-admission
of a source starts a new voice; no automatic sound-manager retry is claimed.

A block entity snapshot can also contain a `range_outline` for client-local
held-item visibility, independently of the normal block model. Its version 1
fields are `incarnation` (a public 1–64 character alphanumeric/underscore/hyphen
identity token stable for this live block entity), `held_items` (1–16 distinct,
fully namespaced item/model identifiers),
`fade_ticks` (integer 1–40), and `boxes` (1–2 entries). Each box contains six
finite block-relative `bounds` coordinates `[minX,minY,minZ,maxX,maxY,maxZ]`
within ±128, with strictly increasing bounds, and an unsigned packed
`argb` integer with nonzero alpha. For example:

```json
{"range_outline":{"version":1,"incarnation":"example-1","held_items":["example:meter"],"fade_ticks":5,"boxes":[{"bounds":[-2,-1,-3,3,2,4],"argb":4278255360},{"bounds":[-3,-1,-4,4,2,5],"argb":1073807104}]}}
```

Either actual local hand may reveal the boxes. For native items, the predicate
matches the displayed item-model ID, otherwise the stock item registry ID,
as with the existing display-visibility catalog. This is a visual-only
predicate, not payment, gameplay or authorization. The separate fade for each
cell advances on client ticks and interpolates by the render fraction; each
box retains its own declared RGB and multiplies its alpha by the fade. A
same carrier/kind/incarnation bound/color update with the same predicate and duration preserves
the fade, and new bounds are used immediately. Invalid/missing descriptors
remove only this effect; ordinary block presentation is unchanged. Existing
snapshot clear, carrier change, chunk unload, connection and level lifecycle
discard the projection. An indistinguishable same-kind, same-carrier replacement cannot
be detected instantly from stock state alone; the producer must retire or change
its public incarnation token on replacement. There are at most 512 tracked cells and two boxes per
cell; extra new cells are ignored until room is available. The stock
depth-tested line submission is used; no client input or server request is sent.

This is a generic outline prerequisite, not the complete #2156 behavior:
powered static-model translation, mod-owned range calculations and actual
isolated graphical acceptance remain separate.

Managed stock menus may publish a pack screen with a plain title through
`inventory_menu::layout_title`. A missing layout falls back to the stock
screen. A layout without a hidden state slot uses `stateSlot: -1`.

A server can advertise scoped actions with the `moddedmc:mount_control`
binding. An item display identifies the mount by entity ID and UUID and
routes the controlling passenger's use key and optional scroll actions.
The companion stops routing when the rider dismounts, changes worlds or
opens another screen. The server validates the controlling seat for
every action. Scroll detents use the same action rate limit as key presses.
The chase and sight camera modes show a fading control guide with the
player's actual key names. The sight mode hides first-person hands while
aiming.

The invisible mount can carry its own scope instead of spawning another
display. A scope with `moddedmc:mount_scroll_mode: "always"` and registered
up/down actions captures each nonzero wheel detent without holding use.
Detents stay ordered and only the rider in the controlling seat sees the
instruments. The Create cab samples live speed and direction and keeps the
authoritative throttle on the train. Players can supply the original
`create:textures/gui/widgets.png` in a local resource pack; the public
pack uses its own fallback shapes and does not redistribute that texture.

## Patterned cloth on item displays

A banner display can carry `moddedmc:patterned_cloth` in the item's
`minecraft:custom_data`. The stored banner's color and patterns supply the
textures. Omit `stage` for a staff flag. `wind` is an integer from 0 to 20
and `rain` is a boolean. The companion bends the flag along connected strips
and the display transform controls its heading. `stage` from 1 to 4 exposes
that many rows of a curved sail banner. Both faces retain their pattern UVs.
Without the metadata, the display uses the usual banner item renderer.

A rig descriptor can also supply a `cloth` object. Set `model` in the banner
display's metadata to its namespaced ID. The definition has `version: 1`,
an `id` relative to the descriptor's namespace, a `y_offset` in blocks, and
ordered `parts`. Part `parent` is an earlier array index or `-1` for the root.
An `offset` uses model pixels and a `rotation` uses radians in Z-Y-X order.
A part can add a `strip` with its plane axis, rectangle in model pixels,
normalized banner UV origin and first visible reefing stage. Staff parts can
set `wind_pivot` to apply `wind_yaw` from the display metadata in degrees, and
`bend_weight` to apply a share of the flag wave. The display uses the ship
rig's heading and position. An unavailable cloth model uses the ordinary
banner item renderer.

## Distant terrain LODs (version 1)

When capability `0x00008000` is negotiated, the companion requests distant
terrain clipmap tiles up to 2,048 chunks on `moddedmc:distant_lod_request`
(C2S: 1-byte version `1`, big-endian u16 desired distance in chunks `0..=2048`,
1-byte desired minimum cell width in blocks `4|8|16`). The host clamps requests
against the world's `distant_lod` preset (`off`, `eco`, `balanced`, `ultra`,
with optional per-knob overrides in `world` config), samples tiles off-tick on
a bounded worker pool, and streams compressed `32x32` column tiles on
`moddedmc:distant_lod_tile`:

- Opcode `1` (tile): u8 version (`1`), u8 opcode (`1`), u16 + UTF-8 dimension
  ID, u8 clipmap level (`0..=7`, cell width `4 << level` blocks), big-endian
  i32 `tile_x`, i32 `tile_z`, u16 server near view distance, u32 compressed
  length, and raw-DEFLATE tile payload (2D-predicted zigzag varint height
  deltas followed by five `1024`-byte planes: `water_depth`, `R`, `G`, `B`,
  `flags`).
- Opcode `2` (clear): u8 version (`1`), u8 opcode (`2`), u16 + UTF-8 dimension
  ID.

The companion decodes and meshes tiles off-thread into static GPU buffers and
renders them between the sky and vanilla terrain passes using a dedicated
Reverse-Z depth buffer and an extended far plane (up to 48 km). Players can
press `F8` to cycle distant render distance (`0` through `2048` chunks),
`Shift+F8` to cycle detail (`Eco`, `Balanced`, `Ultra`), or edit
`config/moddedmc-distant-lod.properties`.
