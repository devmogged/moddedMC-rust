# Client gaps recorded by the ports

The Fabric companion lives in [companion/](../companion/). Its [protocol and
resource formats](COMPANION.md) are shared by every pack. The status below
describes the port code and fixtures. Renderer acceptance requires a graphical
run against the port's configured assets.

| Port | Client behavior in the status docs | State and remaining dependency |
| --- | --- | --- |
| [Small Ships](../mods/small-ships/PORT-STATUS.md) | Vanilla boat acceleration, helm camera, cannon aim camera, HUD and wind particles, ship animation, shields and banners | The vanilla boat controller consumes a versioned acceleration lease. Helm auto-perspective and zoom use a versioned rig profile with licensed local assets. The rebindable cannon aim action uses a viewer-only deck or gunner camera. Exact cannon mouse capture and trajectory, wind HUD, rig animation channels and heraldry still require synchronized state and graphics verification. |
| [Sophisticated Backpacks](../mods/sophisticated-backpacks/PARITY.md) | Worn rendering, separate body and trim colors, displayed inventory item, placed appearance and native screen controls | The generic armor catalog projects all six worn tiers with fallback geometry and synchronized colors. The item-display setting still needs a worn-slot projection of the selected archived stack. Screen layout and release asset comparisons remain open. |
| [Epic Knights](../mods/epic-knights/README.md) | Lance entity-click timing, lance and ranged-weapon animations, laceration icon | The generic targeted action records the lance's five-tick window. The server retains the collision and damage path. Model poses need animation/stack-state definitions. The laceration icon needs a custom-effect projection. |
| [Musket Mod](../mods/musketmod/PORT-STATUS.md) | Scope zoom and input, client-local aim preference, projectile particles and material audio, mob charging/holding, cocking and model predicates | The source scope changes both FOV and how use and attack are routed. It needs a scoped-input contract alongside FOV, with crosshair-independent use and synchronized loaded state. Poses and projectile-local effects need their state and asset descriptions. |
| [Alex's Mobs](../mods/alexs-mobs/PARITY.md) | Species models and poses, variant materials/camouflage, held items and segments, armor and special-item effects, echo sprite and banner/shield patterns | Existing mob models and animations can project species with available definitions and assets. Dynamic attachments, banners and projectile effects need data or presentation hooks. Species-specific animation parity depends on release assets and state producers. |
| [Easy Villagers](../mods/easy-villagers/INTEGRATION.md) | Original trade-cycle screen and machine controls, villager station animations and presentation | Server-managed menus and pack-declared sounds cover parts of this. Cycle controls and station visuals still need descriptor and state wiring. |
| [Recruits](../mods/recruits/INTEGRATION.md) | Route editor, route item/map, group/formation widgets, original unit models and UI | The server owns routes and groups. The editor and widgets need the live state routed through managed screens, and the route item needs map data. Unit models require asset and presentation definitions. |
| [Siege Weapons](../mods/siege-weapons/PARITY.md) | Original models and animation, HUD/menu, wheel range input, trajectory, smoke/wheel effects, sounds and identity | Generic controls and models cover parts of the interface. Range and trajectory need the current authorized weapon pose and shot parameters, and exact assets require local licensing. |
| [Lootr](../mods/lootr/README.md) | Chest claim markers and local visual settings, Pottery Sherd display, custom statistic presentation | Viewer-specific markers need a tracking-aware state producer. Native custom statistics already have server counters. Their client presentation remains open. |
| [Compasses](../mods/compasses/HOST-PARITY.md) | Needle appearance and animation | The compass location component has a generic projection. Verify the live needle against the selected destination on a graphical client. |
| [Saint's Dragons](P2-DRAGONS-PARITY.md) | Dragon rigs, rider/armor layers and camera, animated effects and audio | The companion has shared rig, mount, armor and effects render paths. Full species and equipment coverage still depends on published visual state, available assets and real-client checks. |
| [Create add-ons](ws/create-addons.md) and [Create Addition](../mods/createaddition/README.md) | Machine render and animation parity, HUD/UI, client-local ambience | The coordinated client fixtures in the add-on ledger track existing projections and remaining release comparisons. |
| [Legendary Monsters](../mods/legendary-monsters/INTEGRATION.md) | Custom models, animation and release appearance | The Soul Candle has a companion fixture. The remaining monsters need their per-kind state, model assets and real-client checks. |

## Graphical checks for the changed paths

- Small Ships: on the same water course, compare a vanilla boat with slowdown
  enabled and disabled. Repeat with a second rider and a chest boat. Confirm
  the driver changes speed after config reload, and that a custom ship and a
  newly joined vanilla server use their own controls. On a ship with the
  optional rigs, check helm auto-perspective, passenger view, wheel bounds,
  wall clipping, and camera restoration on dismount. Hold the Aim ship cannon
  binding from the helm and a gunner seat. Check the view anchors, then
  release the binding and confirm the normal view returns.
- Epic Knights: with a lowered lance, aim at a mounted target within reach and
  press attack before the charge crosses its hitbox. Check the hand swing,
  single impact and a possible dismount. Repeat past five ticks, while on
  cooldown, while blocked by terrain, and with the same root mount. Try an
  ordinary block attack and an unrelated held item.
- Sophisticated Backpacks: run the [worn backpack fixture](../tests/client/sophisticated-backpacks-worn.txt).
  Inspect the baseline, dyed leather and netherite captures for shape, both
  colors, buckle changes and removal.
