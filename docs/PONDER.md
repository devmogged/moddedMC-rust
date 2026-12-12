# Ponder scenes

Ponder is the guided machine-tutorial player that Create and its add-ons ship (hold `W` over an item's
tooltip). moddedMC plays the same scenes in the companion, from data. A mod ships storyboards as
resources; the host compiles them into the stock resource pack; the companion plays them in a screen.
The connected world is never touched.

## Authoring (mod resources)

A storyboard is `assets/<namespace>/ponder/<scene>.json` in the mod's resources. It names the items that
open it and a schematic, then lists timed steps. Transcribe each step from the release's Java scene
(`PonderScenes`, `*Ponder` classes) in order; one Java instruction is one step.

```json
{
  "items": ["createaddition:electric_motor"],
  "title": "createaddition.ponder.electric_motor.header",
  "schematic": "createaddition:electric_motor",
  "base_plate": {"x": 0, "z": 0, "size": 5},
  "scale": 1.0,
  "offset_y": 0,
  "steps": [
    {"op": "show_base_plate"},
    {"op": "idle", "ticks": 10},
    {"op": "show_section", "from": [2, 1, 2], "to": [2, 1, 2], "dir": "down"},
    {"op": "kinetic_speed", "from": [2, 1, 2], "to": [4, 1, 2], "rpm": 32},
    {"op": "text", "ticks": 60, "key": "createaddition.ponder.electric_motor.text_1",
     "point": [2.5, 1.5, 2.5], "place_near": true, "color": "green", "keyframe": true}
  ]
}
```

- `schematic` resolves to `assets/<namespace>/ponder/<path>.nbt`, a vanilla structure file, the same
  files the Java release ships. Block states inside it use the mod's own ids and properties.
- `items` lists item ids. Several storyboards may share an item; the player offers them in file order,
  or by an optional integer `order`.
- Text is a translation key in the mod's language files. Ponder's own keys are
  `<namespace>.ponder.<scene>.header` and `<namespace>.ponder.<scene>.text_<n>` (n counts the scene's
  `showText` calls from 1), and release jars ship them in `lang/en_us.json`. A step may give a literal
  `text` instead of `key` when the release has no key.
- `offset_y` shifts the whole scene vertically, like `scene.setSceneOffsetY`.
- Kinetic blocks start at the speed saved in the schematic's block entity (`Speed`), like the release.

### Steps

| `op` | Fields | Java equivalent |
| --- | --- | --- |
| `show_base_plate` | | `scene.showBasePlate()` |
| `idle` | `ticks` | `scene.idle(n)` / `idleSeconds` |
| `keyframe` | | `scene.addKeyframe()` |
| `show_section` / `hide_section` | `from`, `to`, `dir` (`up`/`down`/`north`/...), optional `fade_ticks` | `world.showSection(select, dir)` |
| `set_block` | `pos`, `state` (mod state string), optional `particles` | `world.setBlock` / `replaceBlocks` |
| `destroy_block` | `pos` | `world.destroyBlock` |
| `kinetic_speed` | `from`, `to`, and `rpm` (signed) or `multiply` | `world.setKineticSpeed` / `modifyKineticSpeed` |
| `text` | `ticks`, `key` or `text`, optional `point` [x,y,z], `place_near`, `color`, `keyframe` | `overlay.showText(...)` |
| `outline` | `from`, `to` (blocks) or `box` [x1,y1,z1,x2,y2,z2] (exact), `color`, `ticks`, optional `slot` | `overlay.showOutline` / `chaseBoundingBoxOutline` (same `slot` replaces the previous box) |
| `filter_slot` | `point`, `dir`, `ticks` | `overlay.showFilterSlotInput` with the inset, expansion and fade of the face outline |
| `controls` | `point`, `pointing`, `ticks`, optional `action` (`left`/`right`/`scroll`), `item`, `sneak` | `overlay.showControls(...)` |
| `move_section` | `from`, `to`, `offset` [x,y,z], `ticks` | `world.moveSection` |
| `rotate_section` | `from`, `to`, `degrees` [x,y,z], `ticks`, optional `pivot` [x,y,z] (default: section center) | `world.rotateSection`: additive angle at constant speed about the pivot |
| `rotate_bearing` | `pos`, `degrees`, `ticks` | `world.rotateBearing` |
| `toggle_redstone` | `from`, `to` | `world.toggleRedstonePower` (flips `powered` and `lit`, and swaps `power` between 0 and 15, for the cells' state at that step) |
| `pipe_change` | `pos`, `state` | fluid pipe connection changes; same as `set_block` |
| `block_entity_data` | `from`, `to`, `data` | `world.modifyBlockEntityNBT`; updates kinetic speed and the named inputs of bound part animations |
| `animate_parts` | `pos`, `motion`, `parts`, optional `orientation` [x,y,z,w], `initial` data, `static_overlay`, and `tick_before_instructions` | Bind scene-local animated item models to a block's center and section pose; `static_overlay` keeps the base display from rotating |
| `animate_cuboid` | `pos`, `center` relative to the block origin, `size` and per-unit `growth` vectors, `value_delta` data key, `decay`, `maximum`, and packed `argb` | Draw a translucent cuboid. Each visible block tick subtracts decay and clamps the value to the maximum before applying any storyboard deltas. Positive values add growth to the base dimensions. |
| `orient_parts` / `clear_parts` | `pos`, optional `orientation` [x,y,z,w] | Change the bound parts' orientation without resetting their motion, or remove the binding |
| `scene_entity` | `id`, `action` (spawn, hurt, remove). Spawn takes `entity` (minecraft:creeper) and `pos`. Hurt takes `yaw`. | Tick and render a vanilla entity against the local schematic. |
| `scene_particles` | `particle`, `pos`, `velocity`, `count`, `ticks` | Emit the given number of vanilla cloud or glow particles per tick. Moving particles and their atlas animation are local to playback. |
| `show_item` | `pos`, `item` (item model id), optional `dir`, `ticks` | `world.createItemOnBeltLike` (the item lands on the block's top) |
| `bind_arm` / `instruct_arm` | `pos`, input/output point lists with coordinates and approach direction; instruction has `phase`, `index`, optional held `item` | Mechanical Arm selection and transfer animation |
| `bind_deployer` / `move_deployer` | `pos`, `facing`, `axis_along_first`, optional held `item`; movement has `distance`, `ticks` | Deployer hand and held-tool motion |
| `slot_item` | `pos`, `slot`, optional `item` (omit to clear), `offset`, `angles`, `scale` | A virtual item on a machine or depot |
| `belt_item` | `action`, `id`; create has `item`, `count`, `path`, optional `saw` with `pos`, `duration`, `outputs`; stall/change/remove actions update the virtual item | Belt transport and saw processing |
| `bind_packager` / `packager` | `pos`, `facing`; action `create`, `unpack` or `clear` and optional package `item` | Packager tray and package animation |
| `factory_panel` | `pos`, `slot`, `facing`, `face`; action `filter`, `connect` or `count` | Factory gauge filters and ingredient links |
| `link_effect` | `pos`, `facing`, `face` | Stock-link bulb pulse and 16-frame WiFi sprite |
| `super_glue` | `from`, optional `to`, `ticks` | `effects.superGlue` / glue outline |
| `wire` | `from`, `to` (blocks), `material` (wire texture basename), optional `from_point`/`to_point` [x,y,z] connector tips, optional `texture` (defaults to `textures/wire/<material>.png` in the scene namespace), `connected` (false removes it) | Saved links draw only when both sockets are visible, follow the same section poses as their blocks, and default to 24 crossed-strip sections. Set `curve` to `"catenary"` for sampled strips with alternating texture halves. The `max_length` and `sections_per_block` default to 16 and 10. |
| `rotate_camera` | `degrees` | `scene.rotateCameraY` |
| `indicator` | `pos`, `kind` (`rotation_direction` / `rotation_speed`) | `effects.rotationDirectionIndicator` / `rotationSpeedIndicator` |

Selections are inclusive block boxes in schematic coordinates. Unknown ops are skipped with one log line,
so a storyboard can use a newer op before every client understands it.

Part bindings describe at most 16 named models per block. Each part has `name`, `model`, and
optional `active_model`, `offset`, `travel`, `degrees`, `pivot`, `orientation` [x,y,z,w], `phase`, and a pair of RGB integers
`start_color` / `end_color`. Vectors are relative to the unrotated block center; offsets are in
blocks. The model is rotated about its pivot, translated by offset plus extension times travel,
then oriented and transformed with its section. The optional colors supply custom-model-data
tint index zero. Destruction discards the binding; same-position state changes preserve it.
Set `tick_before_instructions` when the virtual block entity ticks before scripted data changes.

The motion object selects a profile.

- `pulse`: `enabled` and `speed` name data keys; `amplitude`, `rate`, `minimum_speed`,
  `speed_divisor` set the sinusoidal scale. Per-part phase offsets are in animation ticks.
- `chase`: `value` names the target data key; `maximum` normalizes it and `factor` sets the
  exponential per-tick chase. Interpolated progress drives degrees and tint.
- `timer`: `timer` and `distance` name data keys; `ramp` and `timeout` define the connected
  interval. A virtual timer holds at the connected threshold; progress squared times distance
  divided by two is the extension. The active model is selected while connected.
- `bearing`: `degrees` describes each part's rotation per complete turn of `rotate_bearing`.
  Set `kinetic: true` on a part to use the underlying kinetic spin instead (for the input shaft).
  Use `static_overlay: true` for a fixed housing; the parts still follow their respective angles.
- `flap` takes a signed `impulse` data key and exponential `decay` per tick. Each part's `phase` is
  its oscillation frequency, and its `degrees` gives the maximum swing about its pivot.

## Host compilation

At pack build the host reads every `ponder/*.json` in the loaded mods' asset roots, loads its schematic,
and resolves each palette state to what a vanilla client can draw: the carrier block state (whose model
the pack already replaces with the mod's model) and, for blocks with a rotating part, the overlay item
model and its orientation. It writes `assets/<namespace>/moddedmc/ponder/<scene>.json` and one index,
`assets/moddedmc/moddedmc/ponder_index.json`, mapping item ids to scene ids. A storyboard whose schematic
or states don't resolve is left out with one warning naming the file. Storyboard-only add-ons
need not register items in their own namespace. The index includes registered custom item names
as catalog label fallbacks when client translations are absent. Optional `tags` list scene category ids;
`group` has an id, translation key `title` and integer `order`. Optional `textures` lists
the namespaced PNG paths needed by scene effects; the host resolves them from loaded release assets.

## Companion player

The companion reads the index on resource reload. A hovered item with scenes shows `Hold [W] to Ponder`;
holding the key opens the player. The player renders the schematic with the pack's block models, spins
kinetic overlays at their speed, plays the steps on a 20 Hz timeline, and offers pause, replay, keyframe
skip, scene picker (when an item has several) and back. Without the companion nothing changes.

Controls: drag to turn the camera, Space pauses, R replays, Left/Right (or A/D) switch scenes, a click on
the timeline jumps to the keyframe before that point, Esc returns to the previous screen.
T or the Tags label opens the current scene's category browser, including its item groups.
Rotation indicators orbit the block in its spin direction, colored by speed level.

`tests/client/ponder-electric-motor.txt` opens the Crafts & Additions Electric Motor scene in the real
client and captures the tooltip and three points of the scene.
