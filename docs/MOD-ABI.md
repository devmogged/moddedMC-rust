# Mods

## Read-only machine recipe catalogue
`<owner>:machine_recipe_view` version 1 is an optional process-lifetime named service. Publish it through `services::machine_recipe_view` from the same current resource generation the machine executes. A row describes one ordinary input item or a set of ordinary alternatives, nominal processing time, and independent item result counts and chances. Component-gated inputs and component-patched products are not representable and must not be reduced to item IDs.

Stock Companion negotiates the separate versioned `moddedmc:machine_recipes` channel only when recipes are enabled and a provider is installed. It exposes inspection, not recipe transfer, inventory actions, or JEI registration. A reopened guide reads the current datapack generation.

Version 2 of the named catalogue describes independent required groups of
plain item or measured fluid alternatives, typed products, and the machine's
heat requirement. The optional native-cooking projection selects an ordinary
live cooking family and its fixed time scale; the guide resolves the first
actual recipe per input and honors the same active replacements, tag members
and blocked vanilla rows. Custom or component-patched recipes not represented
by these descriptors are omitted, not approximated. An independent Companion
feature bit keeps version 1 available with older clients and hosts. Both
formats retain the existing rate, row and packet bounds.

## Retained native source states

The optional `moddedmc:fluid_world` v1 suffix registers exact already staged dry and wet states of one owned entityless block with a canonical still fluid. The native server owns the real bucket event, exact state compare, result and placement effects. A wet state reports its actual source to loaded fluid queries without replacing its block identity or receiving an independent inventory payment. This registration does not authorize archive or network automation.

## For server owners

Put compatible `.mmc` files in your server folder's `mods/` and start the server.

```
myserver/
  mods/
    wayshrine.mmc     a Rust mod
```

- **`.mmc`**: a moddedMC mod. One file holds builds for every platform the author packed; the server picks the one for your machine. It loads in milliseconds.
- **Fabric `.jar` conversion (source checkout only):** The desktop app accepts `.mmc` files, and the released server does not include the converter. Converting a new JAR requires the [source checkout and converter toolchain](../recompiler/README.md) on the server machine. With that setup, the server converts supported JARs on first start and caches the result in `mods/.cache/`. Most Fabric mods use Mixin and cannot be converted; the server logs why it skipped a JAR.
- To remove a mod, delete its file, delete its line from `<world>/moddedmc/mods.txt` and restart. The server refuses to open a world whose recorded mods did not all load, so a missing or broken mod can't silently drop its content. Removing a mod through the app does this after taking a snapshot. `mods/.cache/` can be deleted at any time; it is rebuilt.
- A mod's own files live in `config/<mod id>/`. Fabric mods use `config/` as on a Fabric server.
- The server log shows each mod it loaded (`moddedmc: loaded wayshrine 0.2.0 from mods\wayshrine.mmc`) and why any mod was skipped. One broken mod never stops the others or the server.

The mod ABI is **1**. A mod can run on any ABI 1 server that provides its required interfaces. Mods are trusted code: only install mods you trust, as with any Minecraft server plugin.

## For mod authors (Rust)

A mod is a `cdylib` crate that depends on `moddedmc-api` (in `api/`) and implements `moddedmc_api::Mod`.

```toml
[lib]
crate-type = ["cdylib"]

[dependencies]
moddedmc-api = { path = "../../api" }
```

```rust
use moddedmc_api::{Command, Mod, RegistrationError, Registry};

struct Hello;

impl Mod for Hello {
    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        registry.add_command("hello", "Says hello", 0)
    }

    fn command(&self, _tag: u64, command: Command<'_>) -> i32 {
        command.reply("Hello!");
        1
    }
}

moddedmc_api::export_mod!(Hello);
```

Build and pack it:

```powershell
scripts\pack-mod.ps1 -Crate hello    # -> target\mods\hello.mmc, ready for mods/
```

What the SDK offers:

| | |
| --- | --- |
| `Mod::start` | Before worlds load. Require your interfaces here. |
| `Mod::register` | Once, on the first server tick: `add_block_entity`, `add_block`, `add_command`. |
| `Mod::tick` | Due block entities of one dimension; `set_state(index, bytes)` saves a new state. |
| `Mod::use_block`, `place_block`, `break_block` | A player used, placed or broke one of your blocks. |
| `Mod::command` | One of your commands ran. `reply` answers the player or the console. |
| `Mod::menu_click` | A player picked a button of a menu (`Player::show_menu`). Every mod sees every click: check the action id is yours. |
| `Player` | `name`, `dimension`, `position`, `send_message`, `action_bar`, `give_block`, `teleport`, `show_menu`. Valid only during the call that handed it to you; store the name, not the player. |
| free functions | `info`, `warn`, `error` (server log), `data_dir()` (`config/<id>/`), `tick_count()`, `dimensions()`. |

The Rust SDK's [guide reader](../api/src/guide.rs) builds these menus from
an entry list. Pass the player's current unlocks to `guide::Book::menu` on
every action, including page turns. It reads local UTF-8 paragraphs from
`<book id>/<entry path>.0.bin` through the resources interface and uses the
mod's fallback if the local text is unavailable. No guide state crosses the ABI.

The companion's standalone pack screens also use `Player::show_menu` and
`Mod::menu_click` without changing their ABI. The reserved
`moddedmc:pack_screen` marker and its JSON tooltip are documented in
[Companion standalone screens](COMPANION.md#standalone-pack-screens-version-2).
The optional screen `close_action` is dispatched through the same callback on
a token-validated dismissal; no new ABI fields are required.
Treat all callbacks as untrusted input and validate ownership and live state.

Rules:

- The mod id is the package name (or `export_mod!(M, id = "...")`): lowercase letters, digits, `_`, `-`, `.`. It names the data folder. Block ids are `namespace:path` and may use any namespace except `minecraft`.
- Calls can come from several threads at once, so the mod type must be `Send + Sync`.
- A panic is caught by the SDK, logged, and treated as "did nothing". It never crashes the server.
- Block entity state is opaque bytes, at most 64 KiB, saved with the chunk. Bump `state_version` when its layout changes; the server will not hand old-layout state to the new code.
- You do not need the server's source, compiler version or build to build a mod. Any Rust toolchain that builds `api/` works.

`mods/counter` (a ticking block) and `mods/wayshrine` (blocks, a menu, teleport, saved data) are complete examples.

## The ABI

The contract between the server and a mod library is plain C: `#[repr(C)]` structs and `extern "C"` functions, defined in [`api/src/abi.rs`](../api/src/abi.rs). Any language that can build a shared library with C exports can implement it; the Rust SDK is one wrapper over it.

A mod library exports three symbols:

| Symbol | Type | |
| --- | --- | --- |
| `MODDEDMC_ABI` | `u32` | Major ABI version. The server refuses a library whose version differs. |
| `MODDEDMC_ID` | `Str` | The mod id. Read before the mod starts, so the server can create its data folder. |
| `moddedmc_mod` | `extern "C" fn(&'static HostApi) -> *const ModApi` | Starts the mod. Returns null to refuse (wrong host, failed start). |

`HostApi` is the server's table of functions (log, registration, player actions, ticks, dimensions); `ModApi` is the mod's table of callbacks. Both live until the process exits.

Ownership and lifetimes:

- `Str` is a borrowed pointer and length, valid only for the call it is passed in, unless documented as static (mod id and version, data folder, dimension names).
- A `PlayerRef` is valid only during the call that passed it. Null means "no player".
- Bytes going back to the server (new states, messages) go through a `Sink`; the server copies them before `put` returns.
- Neither side frees memory the other allocated. Each library has its own allocator and standard library; that is fine because nothing allocated crosses.

Versioning:

- `ABI_VERSION` changes only for breaking changes (a changed signature, a removed function, different meaning). Old mods then need a rebuild.
- New host functions and new mod callbacks are appended to the end of their table, and `size` (the table's byte size) grows. The SDK reads the original ABI 1 prefix on any ABI 1 host. A mod that requires an unavailable extension refuses to start.

## Interfaces

`HostApi::get_interface(name, version)` returns a process-lifetime table for the exact namespaced name and version, or null. Each table is `#[repr(C)]`, begins with its byte size (`usize`), and uses C ABI functions. Append fields without changing existing offsets or behavior. A breaking change gets a new interface version, and the host can serve both versions.

### Interface index

<!-- interface-index:start -->
Generated from `api/src/abi.rs` by `python scripts/abi-index.py`; do not edit by hand.
Calls are the functions in the newest version's table.

| Interface | Versions | Calls |
| --- | --- | --- |
| `moddedmc:actor_controls` | v1 | `submit`, `input` |
| [moddedmc:actor_hopper](#actor-hopper-automation-moddedmcactor_hopper-v1-and-v2) | v1, v2 | `slots`, `stack`, `accepts` |
| [moddedmc:actor_item_return](#actor-item-return-moddedmcactor_item_return-v1) | v1 | `settle`, `retire_to_ground` |
| `moddedmc:actor_leashes` | v1 | `holder`, `attach`, `attach_fence`, `detach`, `fence_actors`, `bind_fence_mobs`, `attach_fence_exact`, `on_shear` |
| [moddedmc:actor_projectile_contact](#actor-projectile-contacts-moddedmcactor_projectile_contact-v1) | v1 | `block`, `entity`, `sweep` |
| [moddedmc:actor_rider_transaction](#native-actor-rider-transactions-moddedmcactor_rider_transaction-v1) | v1 | `compare` |
| [moddedmc:actor_tool_mining](#actor-owned-tool-mining-moddedmcactor_tool_mining-v1) | v1 | `inspect`, `mine` |
| `moddedmc:actor_transaction` | v1, v2, v3 | `compare_publish` |
| [moddedmc:admitted_cell_placement](#explicit-admitted-cell-placement-moddedmcadmitted_cell_placement) | v1, v2, v3 | `place_plain` |
| [moddedmc:anvil_recipes](#anvil-recipes-moddedmcanvil_recipes-v1) | v1 | `register` |
| [moddedmc:anvil_rules](#anvil-rules-moddedmcanvil_rules) | v1 | `repair_material`, `prevent_wear` |
| [moddedmc:archive_bucket](#funded-vanilla-bucket-cells-moddedmcarchive_bucket-v1) | v1, v2 | `compare_source` |
| [moddedmc:archive_drops](#moddedmcarchive_drops) | v1, v2, v3 | `spawn_with_held` |
| `moddedmc:archive_item_transfer` | v1, v2, v3, v4, v5, v6 | `compare_levels`, `compare_points` |
| [moddedmc:archived_cell_transition](#archived-cell-transitions-moddedmcarchived_cell_transition-v1-and-v2) | v1, v2, v3, v4 | `compare_owned_cell` |
| [moddedmc:armor_set_fire_immunity](#armor-set-fire-immunity-moddedmcarmor_set_fire_immunity-v1) | v1 | `qualify` |
| [moddedmc:armor_stands](#armor-stand-defaults-moddedmcarmor_stands-v1) | v1 | `enable_arms` |
| [moddedmc:arrow_ammo](#arrow-ammunition-moddedmcarrow_ammo-v1) | v1 | `bind`, `bind_post_hit` |
| [moddedmc:arrow_recovery](#controlled-arrow-recovery-moddedmcarrow_recovery-v1) | v1 | `step_recoverable_arrow` |
| `moddedmc:atomic_give` | v1, v2, v3, v4, v5 | `give_mob_or_drop` |
| [moddedmc:attribute_modifiers](#named-attributes-moddedmcattribute_modifiers-v1) | v1 | `set`, `remove` |
| [moddedmc:block_break_output](#grouped-block-removal-moddedmcblock_break_output-v1) | v1 | `break_cells`, `on_non_player_break` |
| [moddedmc:block_break_progress](#block-break-progress-moddedmcblock_break_progress) | v1 | `allocate`, `set_stage` |
| `moddedmc:block_displays` | v1 | `spawn`, `update`, `set_state`, `remove` |
| [moddedmc:block_entity_presentation](#block-entity-presentation-moddedmcblock_entity_presentation-v1) | v1 | `publish` |
| `moddedmc:block_fire` | v1 | `set` |
| `moddedmc:block_light` | v1 | `set_emission` |
| `moddedmc:block_output` | v1 | `item` |
| [moddedmc:block_path](#block-pathfinding-moddedmcblock_path-v1) | v1 | `inspect` |
| `moddedmc:block_physics` | v1 | `set`, `set_landing_damage_multiplier`, `set_state_predicates`, `set_connection_overrides`, `set_sound_profile`, `set_falling`, `on_step`, `set_mining_experience`, `set_landing_bounce`, `on_piston_block_entity_policy`, `on_piston_connection_policy`, `set_falling_with_entity`, `on_land`, `piston_motion`, `set_stateless_falling`, `start_stateless_fall`, `can_fall_through` |
| `moddedmc:block_placement` | v1, v2 | `set_double_height` |
| [moddedmc:block_replacement_selection](#block-replacement-selection-moddedmcblock_replacement_selection) | v1 | `select` |
| [moddedmc:block_selection_shape](#block-selection-boxes-moddedmcblock_selection_shape-v1) | v1 | `read` |
| [moddedmc:block_state_properties](#block-state-properties-moddedmcblock_state_properties-v1) | v1 | `read` |
| [moddedmc:block_ticks](#scheduled-native-block-ticks-moddedmcblock_ticks-v1) | v1 | `register`, `schedule`, `register_neighbor`, `schedule_with_priority` |
| `moddedmc:block_world` | v1 | `read`, `write`, `command_world`, `read_entity`, `write_entity`, `rotate`, `has_neighbor_signal`, `destroy`, `face_sturdy`, `collision_shape`, `describe_state`, `fluid_id`, `read_block_entity`, `restore_block_entity`, `block_drops`, `day_time`, `destroy_speed`, `can_survive`, `block_item`, `dimension_id`, `is_thundering`, `best_neighbor_signal`, `raw_brightness`, `apply_block_transformer`, `redstone_conductor`, `block_drops_with_player_actor`, `write_with_neighbor_shapes`, `chest_blocked`, `content_entity_snapshot`, `compare_content_entity`, `game_time`, `compare_replace_content_entity`, `in_biome`, `surface_height`, `can_see_sky`, `set_weather`, `raycast`, `weather_state`, `set_weather_state`, `signal`, `update_neighbors`, `compare_state`, `lightning_interact`, `block_solid`, `monster_spawn_dark`, `playing_jukebox_nearby`, `set_door_open`, `block_movement_properties`, `sky_light`, `sky_darken`, `blast_resistance`, `tnt_explosion`, `fall_block`, `filtered_outline`, `biome_water_color`, `mob_explosion_from`, `bonemeal`, `has_structure_piece_at`, `set_biome_section`, `safe_landing_y`, `block_solid_render`, `break_block_as_entity`, `compare_content_entity_archive`, `compare_replace_content_entity_archive`, `write_entity_archive`, `has_named_structure_piece_at`, `difficulty`, `sea_level`, `block_can_occlude`, `safe_landing_y_loaded`, `lectern_book_snapshot`, `compare_lectern_book`, `structure_bounds_at`, `compare_transition`, `update_comparator_output`, `outline`, `native_block_metadata_snapshot`, `compare_native_block_metadata`, `native_sign_line_snapshot`, `compare_native_sign_line`, `place_block_item`, `place_block_item_journaled`, `place_block_item_plan_journaled`, `min_y`, `safe_landing_near_loaded`, `random_int`, `random_double`, `can_transform_block`, `support_face_shape`, `center_support`, `can_support_center`, `harvest_replant`, `random_float`, `random_gaussian`, `outline_with_fluids`, `raining_at`, `fall_block_upward`, `clip_colliders`, `harvest_beehive`, `noise_column_top`, `generation_seed`, `surface_map_colors`, `replace_for_entity`, `snowing_at`, `ring_bell`, `entity_ticking`, `state_light_emission`, `bottle_full_beehive` |
| [moddedmc:boat_physics](#passive-boat-movement-moddedmcboat_physics-v1) | v1 | `step` |
| [moddedmc:borrowed_camera](#borrowed-java-camera-moddedmcborrowed_camera-v1) | v1 | `begin`, `movement_keys`, `end` |
| [moddedmc:brewing](#native-brewing-moddedmcbrewing-v1) | v1, v2 | `vanilla_result` |
| [moddedmc:campfire_inputs](#native-campfire-cooking-input-moddedmccampfire_inputs-v1) | v1 | `matches`, `accepts`, `insert` |
| [moddedmc:carried_item_ticks](#carried-item-ticks-moddedmccarried_item_ticks-v1) | v1 | `register` |
| [moddedmc:catalogue_panel](#searchable-catalogue-panels-moddedmccatalogue_panel-v1) | v1 | `available`, `show` |
| [moddedmc:checked_saved_data](#checked-saved-data-moddedmcchecked_saved_data-v1) | v1 | `write`, `commit_menu` |
| `moddedmc:chunk_tickets` | v1 | `acquire`, `release`, `count` |
| `moddedmc:chunks` | v1 | `is_generated`, `ensure_generated`, `saved_regions`, `region_status`, `generate_full`, `trim_saved` |
| [moddedmc:client_presentation](#companion-presentation-moddedmcclient_presentation-v1) | v1 | `set_fov`, `set_mob_overlay`, `update_moving_audio`, `set_mount_hint`, `set_mount_choices` |
| `moddedmc:commands` | v1 | `add`, `integer`, `feedback`, `string`, `select`, `online_player`, `failure`, `add_branches`, `float`, `add_tree`, `uuid`, `cached_player_uuid`, `origin`, `cached_player_name` |
| `moddedmc:compostability` | v1 | `register` |
| [moddedmc:connectionless_player](#connectionless-player-moddedmcconnectionless_player-v1) | v1 | `create`, `release`, `perform` |
| `moddedmc:container_archive_insert` | v1, v2, v3 | `checkpointable`, `extract` |
| `moddedmc:container_archive_stacked_insert` | v1 | `insert_stacked` |
| `moddedmc:container_conversion` | v1 | `register`, `extended_families`, `register_ignoring_world_border`, `queue_loaded`, `convert_populated`, `queue_populated` |
| [moddedmc:container_item_plans](#pure-container-item-plans-moddedmccontainer_item_plans-v1) | v1, v2, v3 | `register_capacity`, `capacity` |
| `moddedmc:container_loot` | v1 | `generate`, `register_pools`, `register_context_pools`, `item_block_state`, `integer_state`, `roll_block`, `roll_entity`, `register_tables`, `register_weighted_entry`, `table_exists`, `table_ids`, `unlocks`, `first_stack`, `register_result_transform`, `roll_with_luck`, `register_entity_pools`, `generate_ambient` |
| `moddedmc:container_mob_extract` | v1 | `extract` |
| `moddedmc:container_transfer` | v1, v2 | `transfer` |
| `moddedmc:containers` | v1 | `slots`, `stack`, `slot_limit`, `insert`, `insert_stacked`, `extract`, `furnace_heat`, `page`, `open_chest_for`, `player_may_access`, `has_handler` |
| `moddedmc:content` | v1 | `add_block`, `state`, `on_tick`, `on_replaced`, `set_comparator_output`, `on_random_tick`, `set_block_material`, `trigger_bred_animals`, `set_beacon_color`, `on_native_block_loot`, `on_neighbor_shape`, `set_model_tint`, `set_glass_render`, `on_can_survive`, `set_state_shapes`, `set_block_itemless`, `allow_sneak_use`, `on_comparator_output`, `set_model_position_noise_tint`, `on_tick_with_external_nbt`, `on_clone_item`, `set_block_entityless`, `set_potted_plant`, `set_state_map_color`, `set_axe_stripped`, `set_sign_pair`, `on_content_block_loot`, `on_active_entity_tick_end`, `set_multipart_model`, `trigger_bred_entities`, `set_collision_envelope`, `set_sign_text_color`, `skip_tick_events`, `set_client_player_collision` |
| [moddedmc:content_inventory_transfer](#content-inventory-transfers-moddedmccontent_inventory_transfer-v1-v2) | v1, v2 | `withdraw_result` |
| `moddedmc:crafting` | v1 | `match_recipe`, `remainder`, `enumerate_recipes`, `current_choices`, `select_recipe`, `enable_result_cycle`, `current_machine_choices`, `select_machine_recipe`, `finish_recipe`, `stonecutting_results`, `smithing_result`, `cooking_recipe`, `cooking_fuel`, `anvil`, `match_placement`, `smithing_ingredient`, `match_selected_placement`, `discover_recipe`, `finish_packaged_recipe`, `smithing_menu_ingredient`, `register_native_serializer`, `recipe_catalog`, `register_native_serializer_exact`, `menu_context`, `select_recipe_id`, `register_fallback_serializer`, `cooking_experience_by_id`, `register_paid_recipe`, `register_matched_paid_recipe` |
| [moddedmc:cross_world_player_pair_slots](#cross-world-paired-player-slots-moddedmccross_world_player_pair_slots-v1) | v1 | `compare` |
| [moddedmc:custom_breeding](#custom-breeding-moddedmccustom_breeding-v1) | v1 | `enable`, `finish_pair` |
| [moddedmc:death_inventories](#death-inventories-moddedmcdeath_inventories-v1) | v1 | `provide`, `on_drops` |
| [moddedmc:dimension_destinations](#dimension-destinations-moddedmcdimension_destinations-v1) | v1 | `destination`, `personal_respawn` |
| `moddedmc:dimension_travel` | v1, v2, v3, v4, v5, v6, v7, v8, v9, v10 | `journaled_dimension_followers` |
| [moddedmc:dispense_mobs](#dispenser-mob-publication-moddedmcdispense_mobs-v1) | v1 | `register` |
| [moddedmc:dispense_target](#dispenser-target-interception-moddedmcdispense_target-v1) | v1 | `register` |
| `moddedmc:displays` | v1 | `spawn_item`, `update`, `set_item`, `remove` |
| [moddedmc:dragon_fight_drops](#dragon-fight-drops-moddedmcdragon_fight_drops-v1) | v1 | `add` |
| [moddedmc:effect_breathing](#effect-breathing-policy-moddedmceffect_breathing-v1) | v1 | `configure`, `state`, `set_signed_air` |
| `moddedmc:effects` | v1 | `play_sound`, `particles`, `play_entity_sound`, `particles_with_options`, `on_effect`, `boss_bar`, `remove_boss_bar`, `loop_music`, `stop_music`, `block_animation`, `start_entity_audio`, `stop_entity_audio`, `set_entity_silent`, `active_effects`, `fall_distance`, `entity_chatter`, `add_effect_with_flags`, `has_effect`, `camera_impulse`, `screen_shake`, `debug_overlay`, `debug_allowed`, `debug_ground_path`, `debug_goals`, `mob_experience_reward`, `experience_orb_value`, `arrow_lifecycle`, `player_afterimage`, `custom_explosion`, `register_custom_effect`, `effect_instance`, `emit_game_event`, `mob_sounds`, `play_player_sound`, `mob_explosion`, `teams_allow_damage`, `projectile_left_owner`, `projectile_can_hit`, `ignite_at`, `absorb_experience_orb`, `custom_explosion_with_fire`, `spawn_visual_lightning`, `custom_particles`, `pvp_allowed`, `can_harm_player`, `experience_orb_snapshot`, `debit_experience_orb`, `item_stack_particles`, `block_explosion`, `enable_full_hunger_food_use`, `natural_regeneration`, `set_food_exhaustion`, `boat_acceleration`, `mounted_view`, `play_block_break_sound`, `status_effect_in_tag`, `private_custom_particle`, `offer_mounted_use`, `teams_allow_collision`, `queue_mob_explosion`, `mob_sound_profile`, `tracked_boss_bar`, `alternate_mob_sounds`, `entity_explosion_keep`, `play_block_hit_sound`, `held_item_animation`, `custom_effect_policy`, `set_living_health`, `spawn_registered_cloud`, `fluid_transparent_mob_explosion`, `fluid_transparent_mob_explosion_sound`, `spawn_registered_cloud_group` |
| `moddedmc:enchantments` | v1 | `snapshot`, `item_enchantability`, `add_enchantment_support`, `add_enchantment_tag_rule`, `apply_tagged` |
| [moddedmc:energy_world](#world-energy-plans-moddedmcenergy_world-v1) | v1 | `plan` |
| [moddedmc:entities](#native-guard-disrupting-hit-moddedmcentities-v1-suffix) | v1 | `on_entity_inside`, `view`, `type_id`, `change`, `id`, `with_entity`, `flags`, `move_by`, `set_position`, `body`, `reset_fall_distance`, `add_effect`, `step_height`, `set_step_height`, `entities_in`, `has_indirect_passenger`, `data`, `set_data`, `may_build`, `spawn_carrier`, `discard`, `start_riding`, `stop_riding`, `vehicle`, `entities_matching`, `as_player`, `with_player_context`, `hurt`, `has_scoreboard_tag`, `players`, `age`, `hurt_by`, `remove_effect`, `attribute_value`, `ticks_frozen`, `set_ticks_frozen`, `spawn_projectile`, `projectile_owner`, `can_freeze`, `shulker_bullet_target`, `player_inventory_item`, `player_inventory_stack`, `player_fall_flying`, `set_player_fall_flying`, `player_flight_boost`, `player_selected_slot`, `can_move_by`, `player_item_cooldown`, `player_damage_held_item`, `player_reset_attack`, `is_attackable`, `broadcast_event`, `remove_all_effects`, `set_custom_name`, `player_fall_state`, `game_events`, `on_item_destroyed`, `mob_geometry`, `mob_spawn_clear`, `eye_height`, `with_entity_uuid`, `set_incoming_damage`, `collision_box_clear`, `set_pitch`, `air_supply`, `set_air_supply`, `navigation_state`, `is_projectile`, `on_damage_accepted`, `drop_damage_loot`, `previous_position`, `on_damage_observed`, `on_damage_rejected`, `perception_state`, `water_contact`, `on_item_loss`, `player_activity`, `on_item_explosion_immunity`, `entity_horizontal_collision`, `entity_in_wall`, `teleport_with_passengers`, `discard_journaled`, `compare_data_archive`, `is_arthropod`, `display_name`, `on_ground_spawn_position`, `clean_grounded_arrows`, `on_hurt_cooldown`, `discard_villager`, `burning_raid_banner`, `is_pickable`, `player_permission_level`, `player_is_listed_operator`, `player_has_named_permission`, `entity_vertical_collision`, `trace_motion`, `seat_occupant`, `controlling_passenger`, `is_animal`, `is_enemy`, `is_crouching`, `world_random_int`, `combat_random_int`, `combat_random_float`, `combat_random_gaussian`, `dominant_arm`, `is_equine`, `equine_control`, `notify_arrow_hit`, `is_simulated_player`, `launch_from_vehicle`, `item_frame`, `damage_blocking_item`, `registry_id`, `opaque_data`, `set_opaque_data`, `set_mob_dimensions`, `fluid_depths`, `previous_yaw`, `projectile_owner_uuid`, `set_mob_collision_disabled`, `reset_player_floating_ticks`, `player_has_item_prefix`, `fire_immune`, `set_player_look`, `try_start_player_glide`, `incoming_hit_region`, `hurt_by_disabling_shield` |
| `moddedmc:entity_container_mob_extract` | v1 | `slots`, `stack`, `extract` |
| [moddedmc:entity_loot](#entity-loot-moddedmcentity_loot-v1) | v1 | `roll_at`, `roll_gift` |
| [moddedmc:equine_swimming](#equine-swimming-moddedmcequine_swimming-v1) | v1 | `set_lift` |
| [moddedmc:equipment](#worn-and-held-equipment-moddedmcequipment-v1) | v1 | `on_worn_hurt`, `on_weapon_hit`, `worn_armor`, `on_successful_weapon_hit`, `living_armor`, `stack_slot`, `stack_prevents_armor_change`, `living_held_item`, `living_held_stack`, `set_living_equipment`, `start_living_use`, `stop_living_use`, `swing_living_arm`, `living_use_state`, `on_spawn_equipment`, `roll_spawn_equipment`, `on_vanilla_spawn`, `living_use_details`, `on_blocking_hit`, `attack_strength`, `damage_after_absorb`, `on_blocking_hurt`, `on_causing_weapon_hurt`, `blocking_use_duration`, `player_attack_aimed`, `player_stack_cooldown`, `damage_active_shield`, `on_death_drop`, `regional_difficulty`, `on_blocking_hit_with_damage`, `on_equipment_drop`, `on_equipment_conversion`, `inherit_max_health`, `disable_active_shield`, `record_held_item_use`, `powder_snow_boot_marker`, `on_player_equipment_admission`, `living_slot_stack`, `wear_armor_slot` |
| `moddedmc:equipped_archive_transaction` | v1 | `compare`, `compare_item_use` |
| [moddedmc:fish_buckets](#fish-buckets-moddedmcfish_buckets-v1) | v1, v2 | `bind_native`, `air_supply` |
| [moddedmc:fluid_reactions](#resident-fluid-reactions-moddedmcfluid_reactions-v1) | v1, v2 | `register_by_state` |
| [moddedmc:fluid_stock_view](#exact-loaded-fluid-stock-moddedmcfluid_stock_view-v1) | v1, v2 | `variants` |
| `moddedmc:fluid_world` | v1 | `inspect`, `schedule_tick`, `would_regenerate_source`, `water_evaporates` |
| `moddedmc:ground_archive_spawn` | v1 | `spawn` |
| `moddedmc:ground_container_insert` | v1 | `native`, `custom` |
| `moddedmc:ground_entities` | v1 | `query`, `pickup_delay`, `take_items`, `on_void`, `on_tick_below`, `on_item_tick` |
| [moddedmc:ground_item_cells](#ground-item-pickup-across-cells-moddedmcground_item_cells-v1) | v1, v2, v3 | `debit_archive`, `debit_contact_archive` |
| `moddedmc:ground_item_outputs` | v1 | `replace` |
| [moddedmc:guarded_archive_transfer](#guarded-native-archive-transfers-moddedmcguarded_archive_transfer-v1--v2) | v1, v2 | `compare_pair` |
| [moddedmc:guarded_item_debit](#guarded-native-item-consumption-moddedmcguarded_item_debit-v1) | v1, v2 | `compare_archive` |
| [moddedmc:held_face_pattern](#held-face-patterns-moddedmcheld_face_pattern-v1) | v1 | `replace` |
| [moddedmc:held_map_waypoint](#held-native-map-waypoints-moddedmcheld_map_waypoint-v1) | v1 | `toggle` |
| [moddedmc:hotbar_placement](#hotbar-placement-moddedmchotbar_placement) | v1 | `is_block_item`, `place` |
| `moddedmc:interaction` | v1 | `on_use_on_block`, `stack_count`, `stack_shrink`, `stack_data`, `set_stack_data`, `cooldown`, `on_use_block`, `stack_read`, `stack_write`, `give`, `on_player_will_destroy`, `on_redstone`, `on_vanilla_use_on_block`, `place_held_block`, `on_item_use`, `item_use_animation`, `action_bar`, `on_use_mob`, `on_melee_damage`, `on_use_item`, `on_player_placed`, `add_exhaustion`, `player_sneaking`, `stack_set_lodestone`, `on_brewed_potion`, `on_pre_use_on_block`, `on_player_destroyed`, `on_use_actor`, `on_player_block_permission`, `on_bonemeal`, `on_pre_mine`, `on_pre_attack`, `compare_hand_block`, `stack_write_journaled`, `compare_hand_entity`, `on_use_living`, `on_block_item_placed`, `on_item_use_stages`, `on_block_attack_start`, `on_pre_use_living`, `on_pre_use_ray`, `on_global_block_permission`, `on_explosion_blocks`, `on_item_use_control`, `compare_hand_block_state`, `on_recipe_taken`, `on_explosion_resistance`, `on_recipe_permission`, `on_recipe_dropped`, `start_held_block_use`, `held_block_use_ticks`, `on_entity_block_placement`, `on_player_mined_loot`, `capture_mob`, `exchange_at_use_ray`, `capture_target_mob`, `restore_held_mob`, `block_use_hand_side`, `block_use_allowed`, `entity_use_hit`, `on_player_melee_action`, `settle_growth_at_use_ray` |
| [moddedmc:inventory_menu](#inventory-menus-moddedmcinventory_menu-v1) | v1 | `register`, `open`, `restore_matching` |
| [moddedmc:inventory_menu_experience](#managed-inventory-experience-moddedmcinventory_menu_experience-v1) | v1, v2 | `commit_content` |
| [moddedmc:inventory_menu_hotbar_actions](#managed-hotbar-controls-moddedmcinventory_menu_hotbar_actions-v1) | v1 | `allow`, `action_hotbar` |
| [moddedmc:inventory_menu_managed_catalogue](#managed-catalogue-controls-moddedmcinventory_menu_managed_catalogue-v1) | v1 | `allow` |
| [moddedmc:inventory_menu_recovery](#managed-wide-capacity-recovery-moddedmcinventory_menu_recovery-v1) | v1 | `open`, `mutate` |
| [moddedmc:inventory_menu_return](#managed-workstation-returns-moddedmcinventory_menu_return-v1-v2) | v1, v2 | `open_dropping` |
| [moddedmc:inventory_menu_return_slot](#workstation-return-slot-moddedmcinventory_menu_return_slot-v1) | v1 | `slot` |
| [moddedmc:item_custody_audit](#save-wide-item-custody-moddedmcitem_custody_audit-v1) | v1, v2 | `clear_external` |
| [moddedmc:item_defaults](#item-defaults-moddedmcitem_defaults-v1) | v1 | `add_item` |
| [moddedmc:item_display_alternatives](#item-display-alternatives-moddedmcitem_display_alternatives-v1) | v1 | `decorate` |
| `moddedmc:item_input` | v1 | `add`, `add_output`, `add_output_candidates`, `add_output_view`, `add_hopper_transfer`, `add_hopper_entity_output`, `add_stack_access` |
| `moddedmc:item_inspection` | v1 | `food`, `hunger`, `tool`, `potion_effects` |
| `moddedmc:item_stacks` | v1 | `entity_stack`, `set_entity_stack`, `spawn`, `info`, `component` |
| `moddedmc:item_transfer_hooks` | v1 | `on_pickup`, `on_block_pick` |
| `moddedmc:items` | v1 | `add_item`, `item_durability`, `crafting_remainder`, `ranged_profile`, `item_gauge`, `item_wear_gauge` |
| `moddedmc:journaled_container_extract` | v1 | `register`, `extract` |
| `moddedmc:journaled_container_insert` | v1 | `register`, `insert` |
| `moddedmc:journaled_ground_take` | v1 | `take_one` |
| [moddedmc:journaled_projectile_launch](#moddedmcjournaled_projectile_launch) | v1, v2, v3 | `consume_hand_with_display` |
| [moddedmc:jukebox_records](#native-jukebox-record-exchange-moddedmcjukebox_records-v1) | v1 | `inspect`, `compare` |
| [moddedmc:juvenile_retention](#juvenile-retention-moddedmcjuvenile_retention-v1) | v1 | `enable`, `retain` |
| `moddedmc:lifecycle` | v1 | `on_stopping`, `on_player_join`, `send_component`, `on_config_reload`, `on_started` |
| `moddedmc:lightning` | v1 | `dimension_flags`, `rods`, `spawn`, `on_first_strike` |
| [moddedmc:linked_fluid_transfer](#linked-native-fluid-transfer-moddedmclinked_fluid_transfer-v1-v2) | v1, v2, v3, v4, v5, v6 | `compare_machine_source_cohort` |
| [moddedmc:linked_inventory_transfer](#linked-inventory-transfers-moddedmclinked_inventory_transfer-v1) | v1 |  |
| [moddedmc:linked_item_actions](#linked-item-actions-moddedmclinked_item_actions-v1) | v1, v2 | `collect_provider` |
| [moddedmc:linked_item_transfer](#linked-item-transfers-moddedmclinked_item_transfer-v1) | v1 | `compare` |
| [moddedmc:linked_overflow_debit](#linked-overflow-debit-moddedmclinked_overflow_debit-v1) | v1 | `compare` |
| [moddedmc:living_death](#living-death-observers-moddedmcliving_death-v1-v2) | v1, v2 | `charged_creeper_head` |
| [moddedmc:living_falls](#living-falls-moddedmcliving_falls-v1) | v1 | `register` |
| [moddedmc:living_knockback](#living-knockback-moddedmcliving_knockback-v1) | v1 | `on_strength` |
| `moddedmc:loaded_cell_replace` | v1 | `replace` |
| `moddedmc:loaded_volume` | v1, v2, v3 | `inspect`, `inspect_rotated`, `block_collisions` |
| `moddedmc:loaded_worlds` | v1 | `with_world` |
| [moddedmc:machine_fireworks](#paid-machine-fireworks-moddedmcmachine_fireworks-v1) | v1 | `place`, `mounted` |
| [moddedmc:managed_mob_transactions](#moddedmcmanaged_mob_transactions) | v1, v2 | `pick_up_one`, `settle_cell` |
| [moddedmc:managed_recipe_book](#managed-recipe-book-moddedmcmanaged_recipe_book-v1) | v1 | `attach` |
| [moddedmc:managed_recipe_transfer](#managed-crafting-transfers-moddedmcmanaged_recipe_transfer-v1) | v1 | `attach` |
| [moddedmc:menu_layout](#menu-layout-moddedmcmenu_layout-v1) | v1 | `show` |
| [moddedmc:merchant_offers](#native-merchant-offers-moddedmcmerchant_offers-v1) | v1 | `count`, `accept_use` |
| [moddedmc:merchant_screen](#transactional-merchant-screen-moddedmcmerchant_screen-v1) | v1 | `open` |
| [moddedmc:mining_overflow](#mining-overflow-moddedmcmining_overflow-v1) | v1 | `register` |
| [moddedmc:mixed_fluid_transfer](#retained-fluid-provider-plans-moddedmcmixed_fluid_transfer-v7) | v1, v2, v3, v4, v5, v6, v7 | `quote_retained`, `compare_retained` |
| [moddedmc:mixed_item_batch](#mixed-processing-inputs-moddedmcmixed_item_batch-v1) | v1 | `compare` |
| `moddedmc:mixed_item_transfer` | v1, v2, v3, v4, v5, v6 | `compare_adjacent_archive_debit` |
| `moddedmc:mob_ai` | v1 | `add_goal`, `replace_goals`, `walk_to`, `stop`, `navigating`, `look_at`, `set_target`, `target`, `on_hurt`, `last_hurt_by`, `attack`, `damage_source`, `on_hurt_final`, `on_heal`, `on_armor_wear`, `add_vanilla_tempt`, `add_navigation_goal`, `add_random_swimming`, `add_vanilla_goal`, `strafe`, `set_aggressive`, `can_see`, `add_spawn_goal`, `prepare_horse`, `navigation_score`, `navigation_reaches`, `add_vanilla_avoid`, `start_target_goal`, `configure_navigator`, `navigation_route`, `follow_navigation_route`, `random_ground_position`, `attack_equipped`, `clear_retaliation`, `remember_attacker`, `set_sprinting`, `sample_land_pos`, `land_teleport_clear`, `walk_target_value`, `move_control_target`, `add_vanilla_target`, `idle_ticks`, `set_navigator`, `navigation_waypoint`, `set_aquatic_control`, `request_jump`, `prepare_pack_animal`, `set_flight_control`, `move_control_has_wanted`, `set_climbing`, `random_ground_away`, `active_wooden_door`, `random_ground_toward`, `eye_visibility` |
| [moddedmc:mob_containers](#mob-containers-moddedmcmob_containers-v1) | v1 | `capture`, `release` |
| [moddedmc:mob_death_rules](#mob-death-rules-moddedmcmob_death_rules-v1) | v1 | `vexes_die_with_owner`, `guaranteed_villager_infection` |
| [moddedmc:mob_goals](#native-goals-for-registered-mobs-moddedmcmob_goals-v1-and-v2) | v1, v2, v3 | `add` |
| [moddedmc:mob_hand_transaction](#mob-and-hand-transactions-moddedmcmob_hand_transaction-v1) | v1 | `compare`, `compare_entity` |
| [moddedmc:mob_health](#direct-mob-health-moddedmcmob_health-v1) | v1 | `set_health`, `set_attribute_base`, `set_death_animation_ticks` |
| [moddedmc:mob_lifecycle](#mob-lifecycle-moddedmcmob_lifecycle-v1) | v1 | `configure`, `age`, `name`, `attribute_base` |
| [moddedmc:mob_loot](#mob-loot-moddedmcmob_loot-v1) | v1 | `suppress`, `select_default`, `killer_looting_bonus`, `append_death`, `defer_death_drops`, `prepare_delayed_items`, `on_kill`, `set_immediate_death_drop_flags`, `finish_barter`, `drop_paid_stack`, `release_deferred_item` |
| [moddedmc:mob_presentation](#mob-presentation-moddedmcmob_presentation-v1) | v1 | `set`, `set_parts`, `set_scatter` |
| [moddedmc:mob_replacement](#journaled-mob-replacement-moddedmcmob_replacement-v1) | v1 | `replace`, `restore`, `purchase` |
| [moddedmc:mob_steering](#mob-steering-moddedmcmob_steering-v1) | v1, v2, v3 | `ground` |
| [moddedmc:mob_storage](#mob-storage-moddedmcmob_storage-v1) | v1, v2 | `storable_mob`, `restore_archive` |
| `moddedmc:mob_target_veto` | v1 | `register`, `register_active_filter` |
| `moddedmc:mobs` | v1 | `add_mob`, `spawn`, `kind`, `state`, `set_state`, `on_death`, `uuid`, `by_uuid`, `health`, `heal`, `passengers`, `tame_effect`, `set_no_gravity`, `set_on_fire`, `reset_hurt_cooldown`, `player_input`, `game_mode`, `message`, `make_persistent`, `add_spawn`, `open_trades`, `award_advancement`, `kill_credit`, `player_sleeping`, `award_experience`, `award_stat`, `boolean_gamerule`, `last_hurt_mob`, `last_hurt_by_mob`, `on_merchant_close`, `pet_owner`, `team`, `allied`, `set_seat_offset`, `set_dismount_offsets`, `rig_bone_position`, `active_raid`, `raid_member`, `spawn_controlled_projectile`, `step_controlled_projectile`, `hurt_from`, `on_projectile_impact`, `step_effect_projectile`, `power_beam_wires`, `set_multipart_regions`, `on_spawned`, `replace_trade_offers`, `movement_collided`, `step_controlled_projectile_hit`, `age`, `set_age`, `love_ticks`, `set_love_ticks`, `is_breeding_food`, `villager_workstation`, `villager_ensure_offers`, `villager_advance_career`, `villager_cycle_offers`, `villager_saved_update`, `add_breeding_goal`, `feed_breeding`, `set_egg_lay_table`, `on_bred`, `step_controlled_projectile_contact`, `on_death_tick`, `take_riding_jump`, `set_ground_side_dismount`, `compare_state_archive`, `on_death_drops_journaled`, `start_bed_sleep`, `stop_bed_sleep`, `mob_sleeping`, `on_villager_work`, `register_criterion_trigger`, `fire_criterion_trigger`, `death_source`, `register_custom_stat`, `custom_stat`, `increment_custom_stat`, `on_advancement_completed`, `spawn_conversion`, `add_carrier_breeding_goal`, `configure_stable_seats`, `mount_stable_seat`, `stable_passenger_seat`, `mob_clicked_hit`, `step_effect_projectile_contact`, `projectile_knockback`, `try_random_teleport`, `try_cure_zombie_villager`, `apply_instant_effect`, `spawn_falling_block`, `ready_for_shearing`, `tame_status`, `on_spawn_context`, `spawn_with_reason`, `configure_raider_patrol`, `raid_wave_leader`, `close_to_village`, `villager_poi`, `set_villager_alarm`, `raid_environment_allows_start`, `configure_raider_patrol_state`, `step_controlled_projectile_with_margin`, `controlled_projectile_block_callback`, `controlled_projectile_may_interact`, `previous_projectile_hit`, `workstation_profession`, `cycle_current_villager_offers`, `spawn_pool_weight`, `native_angry`, `update_native_pet`, `remember_attacker`, `set_rider_offset`, `leash_holder`, `ordered_to_sit`, `controlling_passenger`, `can_spawn_falling_block`, `biome_spawn_entries`, `biome_spawner_position` |
| [moddedmc:mounted_native_dispensing](#mounted-native-dispenser-outputs-moddedmcmounted_native_dispensing-v1) | v1, v2 | `is_spawn_egg`, `spawn_egg` |
| `moddedmc:multi_entity_cas` | v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13 | `allow_menu_offhand`, `action_menu_offhand`, `compare_menu_offhand_debit` |
| [moddedmc:named_natural_spawns](#named-natural-spawn-populations-moddedmcnamed_natural_spawns-v1) | v1 | `add` |
| [moddedmc:named_projectiles](#named-projectiles-moddedmcnamed_projectiles-v1) | v1, v2, v3 | `register_physical`, `assign` |
| [moddedmc:native_actor_identity](#native-actor-identity-moddedmcnative_actor_identity-v1) | v1 | `bind` |
| [moddedmc:native_block_rules](#native-block-rules-moddedmcnative_block_rules) | v1 | `support`, `sponge_limits` |
| [moddedmc:native_container_deposit](#native-container-deposit-moddedmcnative_container_deposit-v1) | v1 | `deposit` |
| [moddedmc:native_container_withdraw](#native-container-withdrawal-moddedmcnative_container_withdraw-v1) | v1, v2, v3, v4 | `withdraw_to_remote_inventory`, `place_from_container` |
| [moddedmc:native_entities](#persistent-nonliving-actors-moddedmcnative_entities-v1) | v1 | `register`, `spawn`, `data`, `set_data` |
| [moddedmc:native_inventory_transfer](#native-inventory-transfer-moddedmcnative_inventory_transfer-v1-v2-v3) | v1, v2, v3, v4, v5, v6, v7, v8, v9, v10, v11, v12, v13, v14, v15, v16, v17, v18, v19, v20, v21, v22 | `fill_player_network_bucket_provider` |
| [moddedmc:native_item_use](#ordinary-native-item-use-moddedmcnative_item_use-v1) | v1 | `on_use`, `exchange` |
| [moddedmc:native_minecarts](#native-minecart-variants-moddedmcnative_minecarts-v1) | v1 | `register`, `place`, `enable_block_use`, `register_straight_rail`, `register_pre_destroy`, `settle_mounted_cells`, `register_portable`, `place_portable`, `furnace_state`, `refill_furnace`, `on_cart_click`, `coupled_cart`, `move_coupled_cart`, `settle_mounted_pair`, `register_portable_family`, `enable_portable_dispenser`, `configure_portable_survival` |
| [moddedmc:native_mob_lifecycle](#native-mob-lifecycle-moddedmcnative_mob_lifecycle-v1) | v1 | `on_tick`, `hatch`, `variant`, `opposite_hand`, `consume_opposite_hand` |
| [moddedmc:native_screen](#textured-managed-screens-moddedmcnative_screen-v2) | v1, v2, v3 | `tree_available`, `tree` |
| [moddedmc:native_screen_search](#managed-inventory-search-moddedmcnative_screen_search-v1) | v1, v2, v3, v4, v5 | `attach_physical` |
| [moddedmc:native_screen_slot_style](#managed-slot-style-moddedmcnative_screen_slot_style-v1) | v1 | `attach` |
| [moddedmc:native_screen_text](#managed-view-text-input-moddedmcnative_screen_text-v1) | v1, v2 | `preview_available`, `attach_preview` |
| [moddedmc:non_player_break_split](#non-player-secondary-split-moddedmcnon_player_break_split-v1) | v1 | `split` |
| [moddedmc:pack_recipe_reload](#reloadable-package-recipes-moddedmcpack_recipe_reload-v1) | v1 | `register` |
| [moddedmc:pig_litters](#pig-litters-moddedmcpig_litters-v1) | v1 | `set_litter` |
| [moddedmc:placed_consumable](#placed-consumables-moddedmcplaced_consumable) | v1, v2, v3 | `finish_archive_cells` |
| [moddedmc:placement_presentation](#placement-presentation-moddedmcplacement_presentation-v1) | v1 | `show` |
| [moddedmc:player_actions](#player-actions-moddedmcplayer_actions-v1) | v1, v2 | `add_hover` |
| [moddedmc:player_block_mining](#committed-player-block-mining-moddedmcplayer_block_mining-v1) | v1 | `observe` |
| [moddedmc:player_block_placements](#committed-player-block-placements-moddedmcplayer_block_placements-v1) | v1 | `observe` |
| [moddedmc:player_break_split](#paid-player-secondary-split-moddedmcplayer_break_split-v1) | v1 | `split` |
| [moddedmc:player_damage](#player-damage-moddedmcplayer_damage-v1) | v1 | `on_pre_damage`, `last_damage_type`, `on_pre_damage_with_source` |
| [moddedmc:player_death](#player-death-drops-moddedmcplayer_death-v1) | v1 | `on_drops` |
| [moddedmc:player_death_with_kept_inventory](#player-death-with-retained-inventory-moddedmcplayer_death_with_kept_inventory-v1) | v1 | `observe` |
| `moddedmc:player_experience` | v1, v2, v3, v4 | `award` |
| `moddedmc:player_food` | v1, v2, v3, v4, v5 | `describe_consumable`, `finish_consumable_archive` |
| [moddedmc:player_hand_wear](#player-hand-wear-moddedmcplayer_hand_wear-v1) | v1 | `damage` |
| `moddedmc:player_item_transaction` | v1 | `compare`, `compare_equipped`, `compare_archive`, `compare_item_use`, `compare_block_drop` |
| [moddedmc:player_pair_slots](#paired-player-slots-moddedmcplayer_pair_slots-v1) | v1 | `compare` |
| `moddedmc:player_stack_data` | v1, v2 | `compare_lodestone_debit` |
| [moddedmc:player_swing](#player-hand-swings-moddedmcplayer_swing-v1) | v1 | `swing` |
| [moddedmc:portal_travel](#portal-travel-moddedmcportal_travel-v1) | v1 | `enter` |
| [moddedmc:private_containers](#moddedmcprivate_containers) | v1 | `register`, `inspect`, `claim_drops` |
| [moddedmc:private_item_frames](#private-item-frames-moddedmcprivate_item_frames-v1) | v1 | `spawn` |
| [moddedmc:private_mesh](#private-mesh-moddedmcprivate_mesh) | v1, v2, v3 | `show` |
| [moddedmc:projectile_state](#controlled-projectile-persistence-moddedmcprojectile_state-v1) | v1 | `register_resume`, `spawn`, `set_state`, `compare_hand` |
| `moddedmc:projectile_world` | v1, v2, v3, v4, v5 | `cell_contact` |
| [moddedmc:recipe_selection](#recipe-selection-moddedmcrecipe_selection-v1) | v1 | `selected_recipe` |
| [moddedmc:registered_brewing](#registered-native-brewing-moddedmcregistered_brewing-v1) | v1 | `result` |
| [moddedmc:remote_view](#remote-entity-view-moddedmcremote_view-v1) | v1 | `begin`, `input`, `end` |
| `moddedmc:resources` | v1 | `list`, `read`, `generation`, `disable_structure_set`, `read_stack`, `disable_pack_item`, `disable_pack_resource`, `packaged_mod_present`, `parse_snbt_compound`, `publish_settings_template`, `settings_template_generation` |
| `moddedmc:saved_chunk_snapshots` | v1 | `request` |
| [moddedmc:saved_data](#save-global-data-moddedmcsaved_data-v1) | v1 | `register_key`, `read`, `write` |
| [moddedmc:scoreboard](#native-scoreboard-moddedmcscoreboard-v1) | v1 | `rows`, `ensure_dummy`, `set_dummy_score`, `online_statistics`, `set_friendly_invisibles`, `team_exists`, `sync_team`, `set_team_member`, `remove_team`, `set_friendly_fire`, `flush` |
| [moddedmc:secondary_block_use](#secondary-block-use-moddedmcsecondary_block_use-v1) | v1 | `use_at` |
| [moddedmc:services](#inter-mod-services-moddedmcservices-v1) | v1 | `publish` |
| [moddedmc:slime_splits](#slime-splits-moddedmcslime_splits-v1v2) | v1, v2 | `magma_on`, `registered_child` |
| [moddedmc:spawn_eggs](#spawn-eggs-moddedmcspawn_eggs-v1) | v1 | `bind`, `spawn` |
| [moddedmc:spawner_ticks](#ordinary-spawner-ticks-moddedmcspawner_ticks-v1) | v1 | `subscribe` |
| [moddedmc:stack_data_capacity](#stack-data-capacity-moddedmcstack_data_capacity-v1) | v1 |  |
| [moddedmc:stack_interactions](#stack-interactions-moddedmcstack_interactions-v1) | v1, v2, v3, v4, v5, v6, v7, v8, v9 | `allow_additional_archive_binding`, `on_archive_feedback` |
| [moddedmc:stack_text](#localized-stack-text-moddedmcstack_text-v1) | v1 | `resolve` |
| [moddedmc:staged_actor_spawn](#moddedmcstaged_actor_spawn) | v1, v2 | `compare_spawn_pair` |
| [moddedmc:state_landing](#exact-state-landings-moddedmcstate_landing-v1) | v1 | `set` |
| [moddedmc:stored_item_placement](#stored-item-placement-moddedmcstored_item_placement-v1) | v1 | `place`, `insert` |
| [moddedmc:structure_cells](#structure-cells-moddedmcstructure_cells-v1) | v1 | `capture`, `transform_state` |
| [moddedmc:structure_mobs](#structure-mobs-moddedmcstructure_mobs-v1) | v1 | `on_load`, `add_spawn` |
| `moddedmc:stuck_movement` | v1 | `apply` |
| `moddedmc:tags` | v1 | `values`, `contains` |
| [moddedmc:temporary_beds](#temporary-beds-moddedmctemporary_beds-v1) | v1 | `safe`, `start`, `occupied`, `wake` |
| [moddedmc:text_localization](#text-localization-moddedmctext_localization-v1) | v1 | `resolve` |
| `moddedmc:vanilla_item_overrides` | v1 | `compost`, `fuel`, `remainder` |
| [moddedmc:vanilla_mob_advancements](#native-mob-advancement-membership-moddedmcvanilla_mob_advancements-v1) | v1 | `set_membership` |
| `moddedmc:villager_reputation` | v1 | `reputation` |
| `moddedmc:villager_trades` | v1 | `register` |
| `moddedmc:volume_contacts` | v1 | `blocks`, `entities` |
| `moddedmc:wandering_trades` | v1 | `register` |
| [moddedmc:weathering_copper](#copper-weathering-moddedmcweathering_copper-v1) | v1 | `register` |
| `moddedmc:world` | v1 | `dimension`, `command_dimension`, `selection_bounds`, `has_online_players` |
| [moddedmc:world_explosion](#moddedmcworld_explosion-v1) | v1, v2, v3 | `exact_cell_without_loot` |
| [moddedmc:world_lifecycle](#world-lifecycle-moddedmcworld_lifecycle-v1) | v1 | `subscribe` |
| [moddedmc:world_mesh](#tracked-world-mesh-moddedmcworld_mesh-v1) | v1, v2 | `publish`, `clear` |
| [moddedmc:world_points](#world-points-of-interest-moddedmcworld_points-v1) | v1 | `points`, `beacon_beam` |
| `moddedmc:worldgen_biomes` | v1 | `register_selector`, `register_surface`, `sample_climate` |
| [moddedmc:worldgen_block_entities](#generation-block-entities-moddedmcworldgen_block_entities-v1) | v1 | `replace_generated`, `spawner_target`, `replace_spawner_target` |
| [moddedmc:worldgen_configured_features](#native-configured-features-moddedmcworldgen_configured_features-v1) | v1 | `register`, `read`, `replace`, `replaceable`, `has_water`, `face_sturdy`, `ocean_floor_height`, `next_int`, `next_float` |
| [moddedmc:worldgen_environment](#generation-environment-moddedmcworldgen_environment-v1) | v1 | `weather`, `is_solid`, `legacy_random`, `region_random`, `next_int`, `next_float`, `bonemeal_plant`, `release_random` |
| `moddedmc:worldgen_features` | v1 | `register`, `read`, `replace`, `surface_height` |
| `moddedmc:worldgen_lookup` | v1 | `biomes`, `noise_biomes`, `height_bounds` |
| [moddedmc:worldgen_piece_chests](#piece-loot-chests-moddedmcworldgen_piece_chests-v1) | v1 | `register` |
| [moddedmc:worldgen_prepared_floors](#prepared-structure-floors-moddedmcworldgen_prepared_floors-v1) | v1 | `register`, `add_piece`, `sample`, `ocean_floor`, `next_int`, `register_raw_terrain`, `add_piece_after_raw` |
| [moddedmc:worldgen_procedural_structures](#native-procedural-structures-moddedmcworldgen_procedural_structures-v1) | v1, v2 | `replace_with_block_entity`, `next_i64` |
| [moddedmc:worldgen_sampling](#generation-sampling-moddedmcworldgen_sampling-v1) | v1 | `create_simplex`, `sample_simplex`, `release_simplex`, `terrain_state` |
| [moddedmc:worldgen_spring_filters](#spring-filters-moddedmcworldgen_spring_filters-v1) | v1 | `exclude` |
| `moddedmc:worldgen_structure_groups` | v1 | `groups` |
| `moddedmc:worldgen_structure_replacements` | v1 | `register` |
| [moddedmc:worldgen_structure_terrain](#structure-terrain-moddedmcworldgen_structure_terrain-v1) | v1 | `sample`, `ocean_floor`, `floor`, `align_floor` |
| `moddedmc:worldgen_structures` | v1 | `structures`, `placements`, `spread_candidate`, `ring_chunks`, `structure_start` |
| [moddedmc:worn_fluid_motion](#worn-fluid-motion-moddedmcworn_fluid_motion-v1) | v1 | `adjust` |
<!-- interface-index:end -->

The Rust SDK checks the host's size before reading `get_interface` and checks the returned table's size before using its functions. Require interfaces in `Mod::start` to refuse startup with a log line naming the missing interface.

### Native scoreboard (`moddedmc:scoreboard` v1)

The table begins with the byte size, then append-only C function pointers. The SDK is
`moddedmc_api::scoreboard::require()`. Operations target the native main-save
scoreboard shared by the normal dimensions. A row is a borrowed UTF-8 holder
name plus a signed 32-bit score. Visitors run synchronously on a copied,
name-sorted snapshot after the scoreboard lock is released. Names may refer to
offline or fake score holders; they are not entity handles.

* `rows` returns -1 if unavailable/invalid, 0 if missing, 1 if found (including
  an empty objective). `ObjectiveRows` exposes those three cases.
* `ensure_dummy` creates a missing dummy objective with the supplied plain-text
  display name, accepts an existing dummy without changing its metadata, and
  rejects a non-dummy objective.
* `set_dummy_score` checks the criterion again under the mutation lock, updates
  only an existing dummy, preserves row metadata and does not broadcast an
  unchanged value.
* `set_friendly_invisibles` (appended at byte 40) changes only the friendly-invisibility flag on an existing team, or all existing teams for an empty name; older hosts still support the original 40-byte scoreboard prefix.
* `team_exists` (48), `sync_team` (56), `set_team_member` (64) and
  `remove_team` (72) extend the table to 80 bytes on 64-bit hosts. Require
  `Scoreboard::require_team_membership()` before using them. Team existence
  returns the same three status codes as `rows`. Synchronization creates a
  missing team or updates its plain-text display name, vanilla color (0–15),
  friendly-fire and friendly-invisibility flags (bits 0–1). It reconciles
  the borrowed array of player holder names, retaining UUID holders for
  independently managed entities and preserving other native team metadata.
  Joining a holder moves it from its previous team; leaving removes it only
  from the specified team. Both leaving and deleting a missing team are
  idempotent. Native scoreboard packets and normal scoreboard persistence
  are used; unchanged membership and metadata do not rebroadcast.
* `set_friendly_fire` (80) extends the table to 88 bytes. Require
  `Scoreboard::require_friendly_fire()` before using it. An empty team name
  selects every existing native team; only the friendly-fire bit is changed.
* `flush` (88) extends the table to 96 bytes. It writes the native scoreboard
  using the server's normal checkpoint path while holding its mutation lock.
  True acknowledges successful persistence; unavailable older hosts return
  false through the SDK. Use it for infrequent cross-store reconciliation,
  not per-tick score updates.
* `online_statistics` reads an existing vanilla statistic by category and ID,
  for example `minecraft:custom` / `minecraft:deaths`, for each online player
  using their scoreboard name. Unknown IDs and unavailable servers fail; zero
  and an empty online set are valid. Updating those rows does not delete offline
  scores. The native world save persists the objective and score rows through
  regular save and graceful shutdown.

`moddedmc:enchantments` v1 is a 40-byte table (64-bit), with
`snapshot(item, ctx, visit)` at offset 8 and `item_enchantability(item)`
at offset 16. The appended `add_enchantment_support(reg, enchantment, item, primary)`
at offset 24 stages admission for an item already registered by the calling mod.
The enchantment must be a known vanilla ID. Support is additive; primary implies
supported, and repeated additions cannot revoke admission. Failed mod registration
publishes nothing. The enchanting table uses primary admission; anvils and
`/enchant` use supported admission. The snapshot visits the merged enchantment registry in network
order (vanilla entries retain their slots, new datapack entries are appended).
Each visit borrows the canonical ID, a 36-byte C metadata value (eight i32
fields followed by u32 flags at offset 32), and the resolved exclusive ID
array. Costs are base plus per-level increment times level minus one; minimum
level is one. The flags are curse (1), treasure (2), discoverable through
`minecraft:in_enchanting_table` (4), supported item (8), and primary item (16).
Item and exclusivity holder sets resolve the effective datapack tags; omitted
primary items inherit supported items. Plain books are eligible for either
item predicate; pass an empty item to omit both predicates. Unknown items,
unloaded or invalid metadata, or an oversized registry fail without visiting
any entries. Item enchantability reads the default item component, returning
zero for known items without it and -1 for unknown items.

SDK: `enchantments::require()`, `snapshot(Some(item_id))` (or `None` to omit
item predicates), `Snapshot::entries`, `get`, `compatible` and
`item_enchantability`. Mods needing admission registration call
`require_admission()` at startup and `add_enchantment_support` during registration.
At byte 32, `add_enchantment_tag_rule(reg, item, enchantment_namespace, tag_prefix, supported_as_primary)`
registers one rule for an item staged by this mod. The effective item tag is
the namespaced prefix (ending in a slash) plus the path of an enchantment in the
given namespace. Membership grants supported and primary admission, and the
optional promotion treats native supported items as primary across all namespaces.
Native enchanting and the metadata snapshot share these rules, including after
datapack reloads. Require the field with `Enchantments::require_tag_rules`.

The original 24-byte read-only prefix remains supported. Compatibility rejects equal IDs and either direction
of the exclusive set; an unknown ID returns None. All copied snapshot data
is read-only with respect to the server. Refresh after datapack reloads.

### Version 1 tables

### Private mesh (`moddedmc:private_mesh`)

`moddedmc:private_mesh` v1 provides a 2-pointer table with
`show(world, player_id, key, texture, origin, argb, ttl, first_person_only, quads, count)`.
It replaces a single viewer's named lease without creating any world entity.
Use a mod-namespaced key and a namespaced resource-pack `textures/...png` ID.
The origin is three world-space doubles; each 80-byte quad contains four
vertices of five floats (origin-relative x/y/z, u/v), with consistent winding.
Coordinates and UVs must be finite and within ±256, the origin must be within
256 blocks of the recipient, and at most 128 quads may be sent per update.
TTL is 1–40 client ticks; zero with no quads clears the key. The companion
retains at most eight concurrent leases, clears them on disconnect/level change,
and rejects packets for a different dimension, even if delivered after a transfer.
It suppresses first-person-only geometry in third person. Geometry is fullbright
and translucent with the supplied ARGB tint; no gameplay or collision is implied.
A true host return means a packet was sent to the named loaded player, not that
the client accepted or rendered it. SDK: `private_mesh::require()`,
`PrivateMeshes::show/clear`, `Mesh` and `Quad`.

`moddedmc:private_mesh` v2 is a separate two-pointer table with the same
limits and arguments except that an eight-bit flags field replaces the v1
first-person boolean. Bit 0 is first-person-only, bit 1 enables world lighting,
bit 2 requests continuous interpolation over one client tick (50 ms), and
bit 3 samples paired strip endpoint midpoints instead of individual vertices
(requires bit 1). Unknown flags are rejected. For crossed strips, vertices
0/1 and 2/3 are the two endpoint pairs; strips sharing these centerlines receive
identical light at each end. Missing chunks yield dark samples, not fullbright.

Version 3 requires one origin-relative double-precision sample position per quad.
All four vertices use that position's current client light. A pair of crossed quads
can share a sample, for example when the released renderer uses the prior section's
sag and the current section's endpoint. Sample coordinates may move with the
geometry during continuous interpolation. Use `private_mesh::require_v3()` for
this contract. The version 3 packet appends three doubles to each quad, leaving
the version 1 and 2 packets unchanged.
Interpolate only continuous updates with identical vertex ordering, UVs,
texture and color. Omit interpolation for discrete placement, snapping to
another target, or a topology change. The companion also snaps automatically
when the layout changes, and renewals of identical geometry preserve the
original interpolation start. V1 is unchanged. SDK:
`private_mesh::require_v2()`, `PrivateMeshesV2::show/clear`, `WORLD_LIGHT`,
`STRIP_LIGHT`, `INTERPOLATE`. Both versions share lease keys and expiry.

### Tracked world mesh (`moddedmc:world_mesh` v1)

`publish(world, key, anchor_a, anchor_b, distance, texture, origin, argb,
lighting, quads, count)` replaces public geometry under a stable mod-namespaced
key in that world. `clear(world, key)` removes it, even if the anchors have
unloaded. Both anchors must be loaded when publishing; the host discards a
descriptor when either anchor unloads. The mod owns gameplay lifetime and must
clear removed geometry and republish restored geometry after chunk loads.
No entities, private leases, collision or persistence are created. A descriptor
is sent to Java viewers within `distance` (1–128 blocks) of either anchor whose
chunk they track and have received. Identical updates do not resend geometry;
new viewers receive it and departing viewers receive an explicit clear.

The origin is world-space; anchors are block coordinates within ±256 per axis
of the origin. Each of at most 128 quads is a 96-byte `WorldMeshQuad`: the
existing 80-byte four-vertex textured quad plus four floats in [0, 1]. Lighting
mode 0 is fullbright; 1 samples world light at each vertex; 2 interpolates
block and sky light independently between the two anchor positions using those
four weights; mode 3 uses maximum block light without sky light (packed `0xff`).
Texture IDs, coordinates and winding have the private mesh
validation limits. No interpolation between descriptor updates is implied.
SDK: `world_mesh::require()`, `WorldMeshes::publish/clear`, `Mesh`, `Quad`.

The companion channel `moddedmc:world_mesh` uses big-endian fields: u8 version
(1), u16-length UTF-8 key, u16-length UTF-8 dimension, u8 operation (0 clear,
1 publish). Clear ends there. Publish appends u16-length UTF-8 texture, u32
ARGB, three f64 origin coordinates, u8 lighting mode, two anchors (six i32
coordinates), u16 quad count, then each quad's twenty f32 vertex components
and four f32 light weights. The receiver must reject invalid/trailing bytes,
unknown operations/modes and wrong dimensions, and clear public state on level
change/disconnect. Public keys are independent of private lease keys and do
not expire with the private lease timer.

Version 2 retains the same tracking, key, clear, anchor, distance and quad
limits. Its `publish` replaces the lighting mode and weighted quad array with
an array of `PrivateMeshQuad` and an equally long array of origin-relative
`[f64; 3]` light positions. Each coordinate must be finite and within ±256;
the four vertices of a quad receive the current client world light at that
single sample. SDK: `world_mesh::require_v2()`, `WorldMeshesV2::publish/clear`,
`SampledMesh`. The v2 wire header uses version 2 and lighting mode 4; each
quad contains twenty f32 vertex components followed by three f64 light sample
coordinates (104 bytes, no weights). A v1 clear removes either version's key.
The v1 table and wire format remain unchanged.

### Placement presentation (`moddedmc:placement_presentation` v1)

`moddedmc:placement_presentation` v1 supplies
`show(world, player_id, key, target, ttl, valid, cue, texture, opacity, pulse)`.
It refreshes a viewer-local target and direction cue without creating a world
entity or transferring placement authority to the client. Use a mod-namespaced
key; target coordinates must be
finite, within world bounds, and within 256 blocks of the recipient. TTL is
1–40 client ticks; zero clears that key. The companion accepts at most eight
leases, rejects updates for another dimension, and clears state on disconnect
or level change. Renewing a key keeps its activation and cue angle; retargeting
does not restart the fade. `valid` advances activation by one per client tick
to ten; false reduces it by two to zero. When `pulse` is true, the opacity
multiplier is `0.55 - 0.2*cos(2*pi*(timeMillis % 2500)/2500)`; when false it is
1. Both modes multiply by `opacity * activation/10`. Opacity must be finite and
within 0–1; the mod supplies its release-specific multiplier so the generic
renderer does not duplicate model tint or scale.
The directional cue uses the player's partial-tick view, alpha squared, a
0.25 angular chase, and sixteen 22.5-degree frames. Cue mode is disabled,
triangle, or a vertically stacked 16-frame texture atlas. A true return means
the target packet was sent to a loaded player; it does not prove client
acceptance or rendering. SDK: `placement_presentation::require()`,
`PlacementPresentation::show/clear`, `Update`, and `Cue`.

| Interface | Function | Contract |
| --- | --- | --- |
| `moddedmc:lightning` | `dimension_flags(world)` | Effective dimension flags: bit 0 skylight, bit 1 ceiling. |
| | `rods(world, center, radius, ctx, visit)` | Visit indexed lightning rod block positions in a spherical radius of 0 through 128 blocks; validate each against loaded state, never load chunks. Unspecified order; false for invalid query. |
| | `spawn(world, position, marker)` | Spawn a real vanilla bolt in a loaded chunk at exact finite coordinates, with full native strike effects. All u64 markers are valid. False if spawn fails. |
| | `on_first_strike(reg, callback)` | Stage one observer per mod. Once per non-cosmetic bolt, after initial rod and copper effects, with borrowed world, exact position, marker presence and marker value. Natural/unmarked bolts have no marker. Later flashes do not dispatch. SDK: `lightning::require()`, `Lightning`. |
| `moddedmc:world` | `dimension(index)` | Static dimension name, or empty past the end. |
| | `command_dimension(source)` | Static dimension name for the current command source. Empty when the source has no world. |
| | `selection_bounds(dimension, out)` | Read the current spawn block and configured border center and target diameter in a loaded dimension. Returns false for unavailable dimensions. No chunk loads. |
| | `has_online_players(count)` | Test a player-count threshold across loaded dimensions without copying player handles. |
| `moddedmc:loaded_worlds` | `with_world(dimension, ctx, visit)` | Resolve a uniquely matched loaded dimension by canonical ID and visit its borrowed content world inline. |
| `moddedmc:chunks` | `is_generated(dimension, x, z, ctx, completed)` | Check whether a chunk is loaded or saved. The callback receives the result. |
| | `trim_saved(dimension, x, z, bounds, ctx, completed)` | Request removal of an inactive saved terrain chunk and its entity record in an empty dimension. Bounds use inclusive inhabited ticks and an optional Unix-seconds write cutoff. A missing timestamp cannot match a cutoff. The completion reports removal and runs once per accepted request. No generation or tickets. |
| | `ensure_generated(dimension, x, z, ctx, completed)` | Skip an existing chunk, otherwise load or generate it. The callback receives true after the operation returns, or false if interrupted. |
| | `saved_regions(dimension, out)` | Appended to chunks v1. List saved terrain region coordinates in the active storage format. Emits little-endian signed 32-bit X/Z pairs. Performs blocking filesystem I/O. Call from a worker. |
| | `region_status(dimension, rx, rz, ctx, completed)` | Asynchronously read one 32?32 terrain region, including staged saves and currently loaded chunks, without generation. The callback receives 1,024 status bytes, indexed by `z * 32 + x` within the region. Values are 0 unknown, 1 absent or empty, 2 partial, and 3 full. An empty buffer means the request was interrupted. |
| | `generate_full(dimension, x, z, ctx, completed)` | Request a full chunk even when a partial chunk exists on disk. The callback reports whether full terrain became available. Require these appended calls with `Chunks::require_region_status`. |
| `moddedmc:chunk_tickets` v1 | `acquire(owner, dimension, x, z, radius, ticking)` | Retain a square of full chunks, radius 0–8 inclusive, with optional ticking. Returns a nonzero opaque lease ID, or zero for invalid coordinates, owner, unavailable dimension or shutdown. Loading is asynchronous; independent overlapping leases are retained until all are released. |
| | `release(owner, id)` / `count(owner)` | Release a matching owner lease (false for unknown ID or wrong owner); count outstanding leases for that owner. Owner is the mod ID. Leases are non-persistent and are cleared on server stop. Mods currently remain loaded until process exit. SDK: `chunks::require_tickets`, RAII `ChunkTicket`. |
| `moddedmc:dimension_travel` v1 | `teleport(entity, dimension, position, yaw, pitch, ctx, completed)` | Submit an exact-dimension transfer, retaining the destination chunk while loading and moving the entity. Reject invalid coordinates, unavailable dimensions, shutdown or a root already riding another entity without invoking the callback. Accepted requests complete once with success or failure. Preserves IDs, UUIDs, passenger links and assigned seats, including mounted players. The host retains the destination chunk, activates saved entities there, runs each player's cancellable travel events, then revalidates the full tree and UUIDs at the tick boundary. A veto, redirected world-change event or stale tree rejects the entire move. Rider dimension-reset packets are queued before destination tracking. Every member receives portal cooldown. Completion reports the result after the world-change notifications. SDK: `entities::require_dimension_travel`. |
| | `guarded_local(player, position, yaw, pitch, expected_points, cost, ctx, validate)` | Appended at offset 16 with a table size of 24 on x64. Try a synchronous move for a connected, unmounted player in their current world after native teleport admission. For a positive cost, the exact experience balance and live read-only callback must both pass before movement and debit. A zero cost needs no XP mutation. The callback may read the destination and permission state but may not invoke experience operations, change the world or block on another mutation. This operation provides live atomicity. SDK `entities::require_guarded_local_travel`. |
| | `guarded_local_hand(player, position, yaw, pitch, expected_points, cost, edit, ctx, validate)` | Appended at offset 24 with a table size of 32 on x64. Adds an exact current main- or offhand stack check and replacement to guarded local travel. Empty replacement clears the hand. Invoke from the serial world tick outside a borrowed item-use callback. The host uses nonblocking hand and inventory gates while settling XP and publishes the hand sync after movement. Live atomicity only. SDK `entities::require_guarded_hand_travel`. |
| | `guarded_dimension(player, dimension, position, yaw, pitch, expected_points, cost, hand, ctx, validate, complete)` | Byte 32 on x64. Submit an asynchronous player transfer to an exact loaded destination world. The host retains the destination chunk, runs cancellable preflight, rejects redirects, then validates the exact live connection and both borrowed worlds before applying movement, points and an optional exact held-stack edit on the transfer queue. A rejected submission retains no context. An accepted submission calls completion once. Successful completion reports the live transfer decision before client synchronization. |
| `moddedmc:dimension_travel` v5 | `journaled_dimension(player, dimension, position, yaw, pitch, expected_points, cost, hand, participants, ctx, validate, complete)` | Same guarded submission and context lifetime as v4. Requires persistent player data. Commits the destination pose, exact inventory and XP in one journal decision before publishing the arrival. The caller may also supply an exact loaded content cell and an owned saved-data archive as participants. This works for same-world and cross-world movement. Restart recovery resolves the journal before player admission. Use `entities::require_journaled_dimension_travel` and `GuardedDimensionTravel::teleport_with_participants`. |
| `moddedmc:dimension_travel` v6 | `journaled_entity_tree(entity, dimension, position, yaw, pitch, cell, ctx, validate, complete)` | Move a persistent non-player root and its passengers between worlds within the same save. The exact root records and optional source content cell share one durable journal decision. The read-only validation callback runs on the transfer queue and borrows the root and both worlds. An accepted request calls completion once. SDK `entities::require_journaled_entity_travel`. |
| `moddedmc:dimension_travel` v7 | `journaled_dimension_slots(player, dimension, position, yaw, pitch, expected_points, cost, hand, participants, slots, count, ctx, validate, complete)` | Extends v5 with up to 41 exact physical player slot edits. The host copies and validates the batch during submission and rejects duplicates, including overlap with a guarded hand edit. Slot changes share the durable arrival decision. SDK `entities::require_journaled_slot_travel` and `ArrivalParticipants::slots`. |
| `moddedmc:dimension_travel` v8 | `journaled_dimension_vitals` | Extends v7 with positive health and food costs. An accepted arrival journals the pose, exact slots, XP, health and food and any supplied content or archive partners. A health debit must leave the player alive. SDK `entities::require_journaled_vitals_travel` and `ArrivalParticipants::vitals`. |
| `moddedmc:dimension_travel` v9 | `journaled_dimension_archives` | Extends v8 with a second exact saved-data archive edit under a distinct registered key. Both archive preimages participate in the same durable arrival decision. SDK `entities::require_journaled_archive_travel` and `ArrivalParticipants::extra_archive`. |
| `moddedmc:saved_chunk_snapshots` v1 | `request(dimension, positions, count, ctx, completed)` | Read 1–256 block positions in one chunk without tickets, generation, publication or block-entity activation. At most 16 requests globally; reject invalid dimension, coordinates, shutdown or saturation without callback. Accepted requests complete exactly once, in input order, on a server runtime thread. Each cell contains its position and status: 0 unknown (unavailable, malformed, unsupported or over budget), 1 missing chunk (absence is not proof of air), 2 present. Present cells contain canonical named-root block-state NBT (`Name`, `Properties`) and complete block-entity NBT if applicable (`id`, coordinates and data). Payloads are borrowed during completion; up to 2 MiB per entity and 4 MiB per batch. Live data supersedes saved data; queued saves are respected. Results are point-in-time observations, not mutation preconditions. SDK: `chunks::require_saved_snapshots()`. |
| `moddedmc:commands` | `add(reg, name, description, op_level, nodes, count)` | Stage a root and its children during registration. The 1 to 320 child nodes name an earlier parent or the root. Nodes are literals, bounded integers or (with the appended extension) quotable strings and single/multiple entity/player selectors. Executable nodes pass a tag to `ModApi::command`. The permission is `<mod id>:command.<name>`, with a default operator level from 0 to 4. |
| | `integer(source, name, out)` | Copy a parsed integer to the caller's output slot. False means the argument was absent. |
| | `feedback(source, text)` | Send command feedback using the source's feedback settings. |
| | `string(source, name, sink)` | Copy a parsed quotable string at sink key 0; false if absent. |
| | `select(source, name, kind, ctx, visit)` | Resolve the selector with Pumpkin's entity/player parser for the specified kind; visit each resolved entity with its world, borrowed entity handle and display name. False on resolution failure; sends the command's native error. |
| | `online_player(source, name, ctx, visit)` | Resolve an online player by name or UUID across dimensions using the same synchronous visitor. False if absent. |
| | `failure(source, text)` | Send a command error to its source. |
| | `add_branches(reg, name, description, op_level, branches, count)` | Appended extension. Same tree and root permission as `add`, but each `CommandBranch` contains the unchanged `CommandNode` plus a minimum native operator level (0 through 4). Zero adds no requirement; nonzero requires that level even if the root permission is explicitly granted. Ancestor requirements still apply, including when parsing, executing and advertising commands. Float nodes (`COMMAND_FLOAT = 7`) encode finite inclusive f32 bounds as IEEE-754 bits in the existing i32 min/max fields. Invalid, reversed or nonfinite bounds are rejected. SDK mods call `require_branches()` at startup before using the extension. |
| | `float(source, name, out)` | Copy a parsed native f32 argument to the caller's output slot; false if absent or the argument has another type. |
| | `add_tree(reg, name, description, op_level, root_executable, root_tag, branches, count)` | Appended at byte 80 on x64. Preserves `add_branches` validation and permissions. An executable root forwards its tag, including tag zero. An executable root can have no branches. Word nodes (`COMMAND_WORD = 8`) use the native single-word parser and share the `string` getter with quotable strings. UUID nodes (`COMMAND_UUID = 9`) accept offline UUIDs using the native UUID parser. Identifier nodes (`COMMAND_IDENTIFIER = 10`) parse unquoted resource identifiers and expose the normalized value through `string`. SDK mods call `require_tree()` before registering the tree. |
| | `uuid(source, name, out)` | Appended at byte 88 on x64. Copy a native UUID in network byte order to 16 writable bytes. False if absent or the argument has another type. |
| | `cached_player_uuid(source, name, out)` | Byte 96, size 104 on 64-bit. Resolve a previously seen case-insensitive name from the server profile cache. Supports offline players without querying external services. |
| | `origin(source, pos, angles)` | Byte 104, size 112 on 64-bit. Return command position and yaw/pitch, including console and execute overrides. |
| | `cached_player_name(source, uuid, sink)` | Byte 112, size 120. Copy the server-known name for an online or previously seen UUID. A cache miss returns false without an external lookup. |
| `moddedmc:lifecycle` | `on_stopping(reg, callback)` | Stage one callback per mod. The host runs it on a blocking thread and waits for it before world save. |
| | `on_player_join(reg, callback)` | Appended at byte 16. Stage one callback per mod, called after successful login with borrowed world, player and UUID. SDK: `Lifecycle::require_player_join()`. |
| | `send_component(player, json, action_bar)` | Appended at byte 24. Send a modern Minecraft JSON text component (including click and hover styles); false for invalid input or over 64 KiB. SDK: `Lifecycle::require_components()`. |
| | `on_config_reload(reg, callback)` | Appended at byte 32, prefix size 40. Stage one callback per mod, committed only after successful registration. `/moddedmc reload` (operator level 2 by default or server console) queues callbacks for the start of the next server tick. Each mod validates and atomically publishes its own configuration, returning true on success or false on rejection; the host logs the result and continues with the remaining mods. Other game callbacks may run concurrently. No datapack, content registry or binary reload. SDK: `Lifecycle::require_config_reload()`. |
| | `on_started(reg, callback)` | Appended at byte 40. Run once at the first server tick after mod registration and dimension initialization. Start background work here and return promptly. |
| `moddedmc:worldgen_lookup` | `biomes(world, out)` | Enumerate biome identifiers from the active dimension generator, including its datapack biome source. Does not load chunks. |
| | `noise_biomes(world, positions, count, out)` | Sample up to 256 quart-coordinate positions; the sink key is the input index. False on invalid input or unsupported generator. |
| | `height_bounds(world, bottom, top)` | Dimension's minimum block Y and exclusive maximum block Y. |
| | `registry_snapshot(biomes, structures)` | Appended at the end of worldgen lookup v1. Require `worldgen_lookup::require_registry()`; SDK returns an owned `RegistrySnapshot` or `None` on failure. Each sink receives the full loaded registry, including entries with no eligible dimensions. Consecutive keys start at zero; the first value for each key is the namespaced registry ID, subsequent values for that key are its eligible dimension IDs. Both outputs must be discarded if the call returns false. Biomes use the active generator's possible biome set; structures use their allowed biome set intersected with that generator's biome set, independently of enabled placements. Unknown generators or unavailable worlds fail the entire snapshot. Does not load chunks. Read a fresh snapshot after generator or registry changes; the host does not cache results. |
| `moddedmc:worldgen_features` v1 | `register(reg, definition)` | Startup-only registration of a native noise-world decoration feature. Dimension and biome identifiers are allowlists (empty means all); step 0–10 selects the vanilla decoration step. Features run after vanilla work at that step, ordered by signed order then identifier. |
| | `read(region, pos)` | Exact runtime state in an available carver-or-later chunk (including completed neighbors) in the 3×3 generation neighborhood, or `UNLOADED_STATE`. Does not load terrain. |
| | `replace(region, pos, expected, next)` | Exact-state compare-and-replace within the fresh target chunk and declared horizontal source radius. Rejects invalid states, out-of-bounds coordinates, unchanged states and vanilla block entity creation/removal. Initializes default native content entity NBT and removes obsolete native records; preserves same-type native entity data. Updates generation heightmaps and post-processing. |
| | `surface_height(region, x, z)` | Frozen post-carver world-surface height (exclusive) of an available proto chunk, or `i32::MIN` for unavailable columns (including completed chunks without that snapshot). |
| | `ocean_floor_height(region, x, z)` | Appended with pool-template support. Return the frozen post-carver `OCEAN_FLOOR_WG` height (exclusive), or `i32::MIN` when the column is outside the available generation neighborhood. Require `Features::require_pool_templates`. |
| | `motion_blocking_height(region, x, z)`, `biome_at(region, position, sink)` | Return the live exclusive motion-blocking height and the terrain-generation biome at an available generation position. Neither query loads chunks. Require `Features::require_terrain`. For biome filtering at a resolved heightmap, leave the registration's biome allowlist empty, resolve `motion_blocking_height`, then check `biome_at` at that Y. |
| | `noise_biome_at(region, pos, sink)` | Sample the generator at a block position without reading or loading a chunk. Bounds are the dimension's Y range and the feature radius measured from the target chunk. `Features::require_generator_biomes` also enables biome allowlist entries of the form `#namespace:tag`. Tags use the active datapack registry and match no biomes when absent. |
| `moddedmc:worldgen_structure_replacements` v1 | `register(reg, structure, source, properties, target)` | Startup-only declarative replacement of newly placed blocks in the specified natural structure. All IDs are namespaced; optional comma-separated property filters constrain source states (empty matches all). Compatible source properties are transferred to the target default state. Overlapping rules are rejected; unknown blocks, unmatched filters, source block entities and vanilla target block entities fail during registry freeze. Native target entities are initialized with default NBT only where the replacement survives decoration. No callbacks, chained replacements, live placement changes, or edits of existing chunks. |
| `moddedmc:worldgen_structures` | `structures(world, out)` | Enumerate locatable structures with enabled placements in the current generator. |
| | `placements(world, target, out)` | Sink key is the placement index; value is a little-endian signed 32-bit spacing in chunks (zero for concentric rings). Indices refer to the active registry. |
| | `spread_candidate(world, placement, x, z, out)` | Resolve a random-spread placement candidate from a chunk position. The output is a chunk position, not a confirmed structure start. |
| | `ring_chunks(world, placement, out)` | Return 1 and emit indexed pairs of little-endian signed 32-bit chunk coordinates, 2 while calculation is pending, or -1 if unavailable. |
| | `structure_start(world, placement, target, x, z, out)` | Check a candidate's actual generator-derived structure start. 1 means found with block coordinates, 0 absent, 2 pending, -1 unavailable. |
| `moddedmc:container_loot` | `generate(world, player, table, seed, pos, size, out)` | Generate an independent 1–54 slot loot inventory from the active loot table registry, including player luck and chest position. Emit only occupied slots, keyed by slot index, as named-root stack NBT. Does not consume a vanilla block entity's loot table or mutate an inventory. |
| | `register_pools(reg, callback)` | Appended at byte 16, size 24. Register a synchronous callback supplying item ID, count and chance for independent pools after each named table's ordinary pools, including nested tables. Require `ContainerLoot::require_pools`. |
| | `register_context_pools(reg, callback)` | Appended at byte 24, prefix size 32. Alternative to the legacy supplier (one supplier per mod). Receives the actual loot context's namespaced tool ID, saved stack NBT with all enchantments/components, Silk Touch and Fortune levels, and luck. No tool means an empty ID and NBT and zero levels; oversized NBT is omitted. Context data is borrowed only for the synchronous callback. Pools retain the same seeded chance/count behavior; the mod decides how enchantments affect its additions. Require `ContainerLoot::require_context_pools`. |
| | `item_block_state(item)` | Resolve the default state of the block associated with a registered item, or `UNLOADED_STATE` for a non-block item. |
| | `integer_state(state, property, value, max)` | Select a valid integer property value on an explicit block state, preserving other properties, and return its maximum valid value. Invalid states, properties or values return `UNLOADED_STATE`. |
| | `roll_block(world, pos, state, tool, seed, out)` | Evaluate the active loot table for an explicit block state at the given origin, with an optional saved tool stack (empty means bare hand). No block is placed, broken or modified. Emit the resulting complete stack NBT values in roll order, without chest slot shuffling. |
| | `roll_entity(world, pos, table, entity, damage, seed, out)` | Evaluate a named active loot table with an unspawned native entity of the specified type and environmental damage source, no attacker or player luck. The entity is never added to the world. Empty output is a successful empty roll; false is a failed roll. These four appended operations occupy bytes 32–63; require `ContainerLoot::require_explicit_rolls()` before use. |
| | `register_tables(reg, callback)` | Byte 64, size 72. Independent additive named-table supplier, one per mod. For each source loot ID, return namespaced table references from the active registry; sink key 1 inherits the parent table modifiers, 0 performs a raw post-generation append. Native evaluation shares the current seed stream and context, preserving weighted empty alternatives, roll ranges and conditions. Appended subtrees do not redispatch global append hooks; normal recursion guards remain active. Invalid or missing references add nothing. Require `ContainerLoot::require_tables`. |
| | `roll_with_luck(world, id, luck, seed)` | Appended at byte 120, size 128 on 64-bit hosts. Rolls the named native table with world and luck as its only extra context. Suitable for loot such as a mob fishing without a hook, which does not meet the native open-water condition. SDK: `require_luck_rolls`, `roll_with_luck`. |
| | `generate_ambient(world, id, seed, pos, size)` | Appended at byte 136, size 144 on 64-bit hosts. Uses the same seeded slot distribution as `generate`, at the actual container with no attributed player or luck. Returns a proposal; publishing it must compare the exact unopened cell so a competing opener cannot reroll or overwrite existing stock. |
| | `register_entity_pools(reg, callback)` | Appended at byte 128, size 136 on 64-bit hosts. Alternative to the legacy and tool-context suppliers. Only invoked for loot rolls with both an entity and damage context. Receives the entity's namespaced kind (logical mod kind when registered), serialized direct damage weapon and its Fortune level. Arrows and tridents use their saved launch weapon, not the shooter's current hand. Missing or oversized weapon NBT is empty. Borrowed data is valid only for the synchronous callback. SDK: `require_entity_pools`, `register_entity_pools`. |
| | `table_exists(world, id)` | Appended at byte 80, size 88 on 64-bit hosts. Read the active native loot catalog without rolling or loading chunks. A registered table with no drops still exists. Accepts namespaced IDs or vanilla shorthand, up to 256 bytes. Returns 1 if present, 0 if absent, and -1 for an invalid ID or unavailable world. Older hosts and -1 both map to `None` in `ContainerLoot::table_exists`. |
| | `register_result_transform(reg, id, callback)` | Appended at byte 112, size 120 on 64-bit hosts. Register against an exact namespaced loot table ID up to 256 bytes. SDK: `ContainerLoot::require_result_transform()`, then `register_result_transform::<T>(reg, id)` with a `LootResultTransform` implementation. See [Native loot result transforms](#native-loot-result-transforms). |
| | `register_weighted_entry(reg, entry)` | Byte 72, size 80. Append an item or nested table reference to an existing zero-based pool of a namespaced table ID. Entries from multiple mods compete in the original pool with effective weight `max(0, floor(weight + quality * luck))`, retaining the original rolls, conditions and modifiers. Item counts are inclusive, 0–4096; nested table references use count 1 and inherit pool/table modifiers. The active table is used after datapack replacement or reload; nonexistent pools are ignored. References use the existing recursion guard and do not redispatch global append callbacks. Require `ContainerLoot::require_weighted_entries`. |
| | `table_ids(world, sink)` | Byte 88, size 96 on 64-bit. Copy the active loot registry IDs through the sink with ascending zero-based indexes. |
| | `unlocks(player, locks)` | Byte 96, size 104 on 64-bit. Evaluate saved container lock NBT using the player's main-hand item, supporting native item lists, exact components, count bounds, legacy custom names, custom-data subsets and durability bounds. Malformed or unsupported lock conditions deny access. |
| | `first_stack(world, player, table, seed, pos, sink)` | Byte 104, size 112. Use the same player loot context as generate and emit only the first generated stack before random slot distribution. A successful empty roll emits no stack. |
| `moddedmc:player_stack_data` | `compare(player, item, expected, new, replace)` | Match exactly one single-item stack by item id and nonempty expected mod data in the main inventory or offhand. Check only, or replace and synchronize that same stack. Absent or ambiguous matches fail. |
| | `compare_lodestone(player, item, expected, new, dimension, pos)` | Atomically replace matching stack data and its untracked lodestone target. Empty dimension clears tracking. |
| | `compare_lodestone_debit(player, ..., levels)` | `compare_lodestone` that also takes `levels` in the same step, behind the player's experience lock. Too few levels, a stale match or lock contention changes neither the stack nor the levels. Creative players pay nothing. Appended: use `interaction::require_player_stack_data_debit()` in `Mod::start` so older hosts fail. |
| `moddedmc:player_experience` v1 | `balance(player)`, `compare(player, expected, delta)`; optional appended `compare_with(player, expected, delta, commit)` and `compare_archive(player, expected, replacement, archive)` | Read total spendable XP points (levels plus current-level points, not lifetime XP); -1 if unavailable. Apply a signed exact point change under the player's experience lock only if the expected total still matches. Negative balances, overflow and stale values fail without mutation; zero is a read-only comparison. Direct point exchange has no Mending, creative exemption or plugin-adjusted amount. Require `interaction::require_player_experience()` at startup. The extended table, required with `interaction::require_player_experience_transaction()`, rejects zero deltas and invokes a synchronous fallible second-participant commit under the experience lock before publishing the new point balance. The callback must not reenter experience operations or wait for locks held by other experience writers. This provides live atomicity, not cross-file crash durability. Require `interaction::require_player_experience_archive()` for the durable extension: compare the exact nonnegative XP total and a registered saved-data preimage (including absence), then journal both replacements together. Equal totals, unchanged archives, stale images, disabled player saves and unavailable checkpoint locks fail. Recovery updates the saved XP fields without altering inventory or unrelated player data. |

The optional `moddedmc:player_experience` award extension is required with
`interaction::require_player_experience_award()`. Its `award(player, points)`
repairs randomly selected damaged Mending stacks in the selected hand, offhand
and worn armor at two durability per point, charging at least one point per
repair (rounding down), repeating while points remain, and credits the exact
remainder to the player. No physical orbs, creative exemption or plugin-adjusted
amount. Zero points succeeds without changing anything. Negative amounts,
unavailable locks, stale hands, unsupported borrowed-hand contexts and XP
overflow refuse without partial publication. A single staged block-use hand
replacement participates in the award: its original live preimage must still
match, and success commits and mirrors the repaired replacement. The callback
must not subsequently edit that committed stack. This is a live transaction
with normal player-save persistence, not a cross-file crash journal. Earlier
point-exchange operations retain their existing no-Mending behavior.

Chunk requests take chunk coordinates and return immediately. A false return means the request was rejected with no callback. For an accepted request the host returns the opaque context exactly once, possibly before submission returns, on a server runtime thread. Keep callbacks short. Chunky uses a coordinator thread per active dimension to plan work, receive callbacks, log progress and save task files. The server stops accepting chunk requests on shutdown and drains accepted work before it saves worlds.

The optional `moddedmc:crafting` v1 `menu_context(player)` token represents a player's
current menu instance and recipe catalog revision. Check it again before applying a
previously displayed choice. A token is ephemeral and must never be saved.

The appended `moddedmc:crafting` v1 `recipe_catalog(out)` call snapshots active
crafting, smelting, blasting, smoking, and smithing definitions. The SDK
returns recipe IDs, recipe kinds, shaped dimensions, and registered item
alternatives for each ingredient cell. An empty list of cells identifies a
special recipe. A missing cell in a shaped recipe represents an empty slot.
Discard the snapshot if the call reports failure. The existing machine-choice
calls also accept open vanilla furnace, blast furnace, smoker, and smithing
menus.

The Rust wrappers live in `world`, `chunks`, `commands` and `lifecycle`. Logging and the mod data folder still use the ABI 1 base table. [Chunky](../mods/chunky) keeps its `port-chunky` id so existing task files migrate from `plugins/port-chunky` to `config/port-chunky`.

`moddedmc:loaded_worlds` v1 takes an exact, namespaced dimension ID such as `minecraft:the_nether`.
It returns true after calling `visit(ctx, world)` once on the calling thread. An invalid ID, a
missing or ambiguous dimension, or a level that has stopped accepting work returns false without
calling the visitor. The lookup only reads the server's loaded-world list and does not load or
generate chunks. Availability is checked at lookup. The world object stays alive until the visitor
returns, and chunk availability can change independently. Use loaded-only world operations when the
visit must avoid loading chunks.

In Rust, require `content::loaded_worlds::require()` in `Mod::start` and use
`LoadedWorlds::with_world(id, |world| ...)`. It returns the visitor's result as `Some` and
returns `None` if the visitor was skipped or panicked. Keep owned results such as a copied block
state or the dimension ID.

For interdimensional custom block entities, check `WorldExtension::ContentEntityTransaction`
with `LoadedWorlds::require_extension` at startup. `LoadedWorlds::entity_snapshot(id, pos)`
returns an owned `ScopedEntitySnapshot` containing the exact state, live incarnation and full
saved NBT, bound to its original dimension and position. `LoadedWorlds::compare_entity`
resolves that dimension anew and applies the change only if the original loaded cell still
matches all three preimage fields. `compare_replace_entity` similarly supports guarded no-drop
replacement with `WorldExtension::ContentEntityReplacement`. Missing or stopped dimensions,
unloaded chunks and stale incarnations return failure without changing the cell or loading chunks.
These helpers reuse the existing block-world ABI; each transaction targets a single cell, not
an atomic transfer between dimensions.

### Dimension destinations (`moddedmc:dimension_destinations` v1)

`destination(dimension, out)` reads the shared spawn block, build-height bounds and
native border bounds for an active dimension by exact resource key. The east,
south and upper build-height bounds are exclusive. `personal_respawn(player,
position, dimension_sink)` reads the player's stored bed, anchor or forced spawn
block and its active dimension. Both calls return false for missing, ambiguous or
shutting-down dimensions. They read stored data without loading chunks, searching
for a safe arrival position or consuming anchor charges. Use
`entities::require_dimension_destinations` at startup.

### Native world generation features

Use `worldgen_features::require()` in `Mod::start` and
`Features::register` in the registration callback. The source callback is pure:
it receives the world seed, a stable feature-ID/source-chunk seed, source chunk
coordinates, inclusive bottom and exclusive top Y, and the registration tag.
Return at most 64 block-coordinate anchors belonging to that source chunk.
Invalid anchors are ignored. The host replays source selection for all source
chunks whose declared radius (0–128 blocks) can intersect the current target
chunk, without loading those source chunks. Biome filtering samples the source
anchor's uncached noise biome; `column_biome` samples at top Y minus one instead.
`below_base_surface` tests the deterministic base noise column, not the final
carved or decorated surface. Use the generation-region height and state reads
for local terrain predicates. The placement callback receives the source data,
anchor, target coordinates and independent target seed. All callbacks can run
concurrently on generation threads: use only the borrowed generation region,
not live-world operations. The host neither advances vanilla RNG streams nor
replays features in existing full chunks. Source geometry is deterministic;
callbacks that inspect neighboring decoration may observe generation order or
existing player edits. Flat and plugin-provided generators are not affected.

A size-gated v1 extension adds the frozen ocean-floor height and startup
jigsaw pool additions. Request it with `Features::require_pool_templates`.
`Features::add_pool_template` appends a rigid legacy template supplied through
the mod datapack. The optional preference tries matching templates ahead of
the ordinary weighted pool until one fits in a structure start.

### Block state properties (`moddedmc:block_state_properties` v1)

Request `content::state_properties::require()` at startup. Once registration is
complete, `get(state)` returns the note block instrument key, effective base
map color, sturdy faces, replaceability and fluid presence for a vanilla or
registered runtime state. Use `face_sturdy(face)` in vanilla direction order.
Air counts as replaceable. Waterlogged states contain fluid.

The query reads immutable registry data and can run on generation threads.
It never loads chunks or asks a block for an entity-dependent shape. Unknown
IDs and unloaded sentinels return `None`. The ABI call `read(state, out)` returns
false without writing on failure. The instrument key lives for the process.

### Generation environment (`moddedmc:worldgen_environment` v1)

Use `worldgen_environment::require()` at startup. The calls work on generation
threads and never load chunks or place blocks.

- `weather(biome)` reads the active synced biome definition after datapacks
  load. It returns the base temperature, downfall and precipitation flag before
  height or temperature modifiers. Missing and invalid entries return `None`
  and leave the ABI output untouched.
- `is_solid(state)` checks Java's legacy material solidity. A glass block can
  be solid and transparent. Invalid runtime IDs return false.
- `legacy_random(seed)` starts the 48-bit Java stream.
  `region_random(seed, chunk_x, chunk_z)` starts the Overworld Xoroshiro
  region stream at the source chunk's minimum X and Z, Y zero. Each call
  returns a fresh stream. It does not include draws made by earlier features.
- Call `next_int(exclusive)` for a bounded draw or `next_float()` for a value
  in [0, 1). A nonpositive bound returns `None` (ABI -1) without drawing.
  `bonemeal_plant(biome, pos)` selects a vegetation feature in biome order and
  samples its block state provider at the given position using the same stream.
  It returns `None` (ABI `UNLOADED_STATE`) when unavailable.

C callers must use a successful random handle exclusively and call
`release_random` on the allocating host exactly once. The SDK owns the handle.

### Generation sampling (`moddedmc:worldgen_sampling` v1)

Call `worldgen_sampling::require()` at startup. Both operations are independent
of a live world and can run concurrently on generation threads.

- `simplex(seed, first..=last)` creates an immutable legacy octave simplex
  sampler. The inclusive octave interval must be nonempty and within -16 to
  16. The SDK owns the handle and calls the allocating host to release it.
  C callers must release a successful allocation exactly once after all
  readers finish. Sample with finite X and Y coordinates. Set `use_origin`
  to include the random per-octave offsets.
- `terrain_state(state)` returns the default runtime state ID of the same
  block, air and replaceability checks, solid rendering, occlusion,
  unbreakability and source water. This works for native and vanilla states.
  Unknown and unloaded states return `None`. The ABI leaves the output
  untouched on failure.

### Generation block entities (`moddedmc:worldgen_block_entities` v1)

Require the interface with `worldgen_block_entities::require()` at startup.
`replace_generated` compares the exact old runtime state within the borrowed
generation region and installs a block entity with its initial named Java NBT
compound (at most 64 KiB). It accepts only an unoccupied block-entity cell;
existing block entities and pending records are protected. The new state's
block-entity type and the actual placement coordinates supply `id`, `x`, `y`
and `z`, overriding those fields in the payload. Invalid payloads, out-of-region
coordinates and stale expected states return false without placing a block.
`spawner_target` reads the current entity registry ID of a loaded ordinary
spawner. `replace_spawner_target` compares that exact ID and changes it to a
registered entity type, preserving other spawn parameters and publishing the
updated block entity through the normal save and client update path. Missing
or unloaded spawners, unknown replacement types and stale IDs return false.

### Ordinary spawner ticks (`moddedmc:spawner_ticks` v1)

Require `spawner_ticks::require()` before registration and subscribe once per
mod. The host calls observers synchronously, in registration order, before
the native tick of a loaded ordinary block spawner. Different spawners may
tick concurrently. The borrowed world and position can be passed to
`worldgen_block_entities::spawner_target` and `replace_spawner_target`; no
chunk scans or loads are needed. Minecart and trial spawners do not emit this
event. The engine does not install a hook when no mod subscribes.

### Living death observers (`moddedmc:living_death` v1, v2)

Require `living_death::require()` before registration and subscribe once per
mod. The callback observes the existing lethal-damage death event before
ordinary death loot. It receives the borrowed world, dying entity, distinct
direct and causing entities (null if not available), and optional damage ID.
It can return up to 64 saved item stacks through the indexed sink. The host
validates the entire output batch and spawns valid stacks at the victim using
native item-spawn admission and pickup behavior, independently of the ordinary
mob-loot gamerule. This is not a loot-table modifier or a cancellable death
hook. Other observers and native drops are unaffected. Callbacks may run
concurrently for different victims.

Version 2 adds the current observer's native charged-Creeper special payout.
`Death::charged_creeper_payout()` distinguishes non-mobs or unavailable hosts
from eligible mobs that have no inherent head, and returns at most one saved
head stack. It never spawns a Creeper, rolls table/equipment/XP again, or
maps a named custom mob to its wire carrier's head. Real charged explosions
use the same head eligibility but share one payout allowance per Creeper.

### Ordinary native item use (`moddedmc:native_item_use` v1)

Require `native_item_use::require()` and register a single callback for the
named vanilla item IDs. The callback runs synchronously at the ordinary item
use stage after block interactions, before default native item behavior or
timed component use. It borrows the world, player, exact held stack NBT, hand
and action rotation. Returning false preserves ordinary dispatch. True consumes
the action and resynchronizes the physical hand. No hook is installed without
registered items.

`Use::exchange` compares the exact physical hand, debits one input before
inserting the saved output and drops overflow. Creative retains the input
unless `consume_creative` is true. Overflow accompanying a debit uses the
existing durable player-to-world publication journal. A stale hand, unavailable
player, invalid stack or failed transaction leaves the input unchanged. Return
true after a successful exchange; the callback must not insert output separately.

### Portal travel (`moddedmc:portal_travel` v1)

| Call | Contract |
| --- | --- |
| `enter(entity, contact, ctx, completed)` | Submit ticketed travel while a live root intersects the supplied finite source box in its current world. The mod supplies the open portal's bounds, admission rules and exact exit. Admission rejects entities on native portal cooldown and coalesces overlapping submissions by rejecting a second pending portal transfer for the same entity. Rotation is preserved. A successful transfer sets the native cooldown. A rejected submission does not invoke completion. An accepted submission completes once with the underlying transfer result. SDK: `entities::require_portal_travel`. |

### Dimension destinations (`moddedmc:dimension_destinations` v1)

| Call | Contract |
| --- | --- |
| `destination(dimension, out)`, `personal_respawn(player, position, dimension_sink)` | Query an exact active dimension by resource key. The snapshot contains the stored shared spawn block, build-height bounds and native border bounds (east, south and upper build height exclusive). Personal respawn reads the stored bed, anchor or forced spawn block and its active dimension. Both are read-only. They do not load chunks, search for a safe arrival position or consume anchor charges. Missing, ambiguous or shutting-down dimensions return false. SDK: `entities::require_dimension_destinations`. |

### Stack interactions (`moddedmc:stack_interactions` v1)

Version 7 adds `register_world` and `register_world_archive` for an item
staged by the registrar. Both use the actual clicking player's borrowed world
to query live recipes during a pure proposal. No recipe, inventory, world,
RNG or archive mutation is allowed during the proposal.

- `register_world` keeps the normal two-stack trial, validates the destination
  slot and emits optional feedback only after commit. It never opens a saved
  archive. World-aware and world-less proposals preserve cursor-first ordering.
- `register_world_archive` keeps the ordinary secondary-click archive
  preimages and commit guard. Existing binding and split rules still precede
  the single-item rule, and a declined live proposal spends nothing.
- SDK: `world_available()`, `WorldInteraction`, `WorldArchiveInteraction`.
  Use the older registration on an older host, not both variants for one
  item in the same dispatch route.


Use `stack_interactions::require()` and register an `Interaction` by
item ID. The v1 table holds its size at byte 0 and `register` at byte 8
(16 bytes total). Registration is staged with the rest of the mod.

On a normal click, the host tries the cursor item first and then the
clicked item. The callback receives the registered stack first, the
other stack second, and flags for cursor origin and secondary click.
Empty bytes represent an empty stack. Return `None` to decline or a
pair of replacement stacks in the same order. Both must be complete
saved stacks and fit their destinations. The menu retains its normal
slot permissions. Result slots cannot be overridden.

Click callbacks must be pure. A nonzero event in the replacement pair
requests a feedback callback with the world, player and event after
commit. A rejected trial inventory emits nothing. The menu is locked
during feedback, so do not access player inventories from the callback.

V2 additionally registers a pure secondary-click proposal for a module's own
saved-data key and item, including a real item synthesized from the module's block.
An itemless alias does not grant ownership. This applies only to a real non-Creative, non-Spectator
player's ordinary inventory slots (physical 0..35, not crafting or equipment).
The callback sees the actual player UUID, physical index, cursor and slot
stacks, which one it registered, and its own archive image. It can pass the
click to vanilla, refuse without spending, or propose new images for the
three participants in one decision. Neither stack can grow or change item ID;
a partially spent non-registered stack must retain its original components.
No world or inventory access is allowed during the proposal. This is not a
witness for other copies of an item or for remote/worn containers.


V3 optionally registers two distinct item IDs in physical order (cursor, then
clicked slot), and a saved-data key, all declared by the same module. On a
matched ordinary secondary click this pair is tried first. A commit may add
only a previously absent, nonempty native item payload to each singleton; the
Host preserves every other field, annotation and component. No item is minted
or debited. A pass defers to normal item handlers; a rejected settlement does
not. Both items and the archive use the V2 commit, without a second write.

V4 applies to either orientation of an ordinary secondary click between two
singleton items. `register_archive_binding` registers the carrier and saved
key owned by one module. The other item's actual registrar must separately
`allow_archive_binding` for that exact archive owner, with a four-byte prefix
and exact total payload length. The carrier keeps its item ID and count but
may rewrite its contents. The blank peer keeps its ID, count and all other
components; only the previously absent native payload can be added. A peer
without a grant or with any existing payload is not admitted to V4; older
rules still apply unchanged. Both physical images and the exact archive use
the same V2 settlement; no side effects or independent payment during the
proposal.

V5 optionally registers one `ArchiveCommitObserver` for a saved key owned by
the registrar. A successful native secondary inventory commit for a single
registered item emits the actual world, actor, key and its canonical images.
Explicit V3 pair enrollment and V4 binding do not emit this event. This
runs after player save, inventory/cursor and screen guards, not during the
pure proposal. A refusal, stale press or failed settlement does not notify,
and no observer runs if the capability is unused. Observers should invalidate
only the already-open views the actual committed item affected.

V6 optionally admits a stack of at least two registered items and one unit of
an exact companion item, in either cursor orientation. The registrar owns
the split item and archive; both original stacks lose exactly one unit and
their remainders keep the same components. The returned singleton must be
the registered type; only its owned components can change. Native inventory
delivery uses the post-debit image, including the newly freed clicked slot,
or publishes one normal ground drop if it cannot fit. The inventory, archive
and payout use one existing native commit; a stale or refused proposal pays
nothing. Existing ordinary, binding, and commit-observation rules are unchanged.

V9 can stage an additional exact prefix and payload length for the same
peer and archive owner without changing its earlier grant. It also adds
`on_archive_feedback` for one known own-archive/peer domain. Feedback uses
the real actor and world after an accepted click, or after a matching
refusal has passed the native live-screen and offered-stack checks.
Not-handled, stale, unknown and failed settlements do not emit it. The
observer is for presentation only: it is not another payment, and it
does not replace the existing V5 commit observer.

### Stack data capacity (`moddedmc:stack_data_capacity` v1)

The table reports the host's limits for opaque stack bytes and encoded stack NBT.
The SDK checks the named interface and both limits through
`interaction::require_stack_data_capacity`. Older hosts supported 1 KiB of opaque
data and 64 KiB of encoded NBT. The current host supports 128 KiB and 160 KiB,
respectively.

`Features::require_pool_placement` checks for filtered templates.
`Features::add_filtered_pool_template` behaves like the ordinary registration
and supplies a callback for each candidate that fits. The callback receives the
transformed template origin and registration tag on a generation thread.
Return false to skip that piece. Keep the callback thread-safe and use one
callback per mod, dispatching on the tag.

## Packaging

A `.mmc` is a zip with

- `mod.json`: `{"id": "wayshrine", "version": "0.2.0", "abi": 1}`
- `data/`, optional: the mod’s recipes, loot tables, tags, advancements and functions in datapack layout. The server loads it with every world as the built-in datapack `mod/<id>`, before the world’s own datapacks.
- `assets/`, optional: the mod’s models and textures, sent to players in the server’s resource pack. A port of a mod whose assets aren’t free to redistribute leaves them out; the server then reads them from a local copy of the original jar (`MODDEDMC_ASSET_JARS`, or a `cache/` folder above the server directory).
- one library per platform, named `<os>-<arch>.<ext>`: `windows-x86_64.dll`, `windows-aarch64.dll`, `linux-x86_64.so`, `linux-aarch64.so`, `macos-aarch64.dylib`, `macos-x86_64.dylib`.

`scripts/pack-mod.ps1` writes the manifest and the build for the current machine. Builds for other platforms (from CI or cross-compiling) go into the same zip under their names.

In a shipped `assets/<namespace>/moddedmc/item_definitions/<path>.json`, a
`minecraft:range_dispatch` can use `property` = `moddedmc:block_entity_fraction`
with `scale` = 1. The companion reads the integer named by `key` (1–128 bytes)
from the native block entity payload on the item. It divides that amount by the
server's `minecraft:custom_model_data` float at `capacity_index` (0–63) and
caps the result at 1. Set `empty` between 0 and 1 for zero or missing amounts
and unusable capacities. Supply ordered `entries` and a `fallback` model.
The property only selects artwork. The mod owns charge and placement.

`assets/<namespace>/moddedmc/pillar_glass.json` maps a block path to its base texture ID. Use it with cutout glass rendering and `axis=x/y/z` states. The companion joins matching states along their pillar axis using the two-by-two `_connected` sprite and culls internal faces between matching states.

`assets/<namespace>/moddedmc/oversized_models.json` lists model directory prefixes ending in `/`. The host halves oversized cuboids in those directories about the model center so Java 26.3 can load their coordinates. Provide explicit face UVs. Native block models that inherit the adjusted geometry use a static item display. The Fixed item display context restores the original size when a mod spawns a display for the same model.

An item model in `display_parts.json` can emit a `horizontal_pulse` with a custom
`particle` id, `period` (1 to 1200 client ticks), `ticks` within that period,
`radius` and vertical `height` in blocks. Each pulse emits one particle per
horizontal face. The display's age keeps the phase through item changes.
A `wave` profile in `particles.json` draws double-sided quads facing the emission
direction. It grows to `end_size` during `lifetime` and fades over the last
`fade_out_fraction`. Its fields control acceleration, linear acceleration decay
and drag growth, the age after which collision starts, and the RGB color and
rate of the color transition.

An upright sprite in `particles.json` stays at its emission point and turns with
camera yaw only. Set `upright_bounds` to its positive width and height in blocks
(up to 64), `lifetime` in ticks and equal `start_size` and `end_size` for the
quad half-width. Omit motion, fade and flat options. It uses full block light,
no sky light and a translucent, unfaded frame selected before each age increment.

A display model can declare a positional loop under `loop_sound` in `assets/<namespace>/moddedmc/rigs/<model>.json`. A model in `display_parts.json` may include `loop_sound` alongside its `model` field. The descriptor takes a sound `id`, `volume`, `pitch`, and optional `fade_in_ticks` and `initial_volume`. An item display with `moddedmc:loop_full_volume` in its custom data starts at full volume when a client first tracks it. The loop stops when the model is removed or replaced.

Pane multipart models may use boolean or string connection conditions. For overlays inheriting vanilla geometry, provide the matching Java client jar alongside the mod jars in `MODDEDMC_ASSET_JARS` (platform path separator) or as `cache/minecraft-26.3.jar`. The host checks the client protocol version and derives rotated elements from the installed templates. Native pane connectivity follows the registered physical pane state set, not a glass or bars recipe tag.

Built-in mod datapacks can also add world generation features through `data/<namespace>/neoforge/biome_modifier/*.json`. The `neoforge:add_features` modifier takes biome IDs or a biome tag, placed feature IDs, and a generation step. It appends features to the selected biomes at world startup. Create uses this to generate its registered zinc ores in new Overworld chunks.

To use the vanilla wall placement and neighbor rules, register the complete wall state set with matching vanilla wall physics templates. An opaque wall can use one `*_wall_post` model in every state and leave the rotating model empty. The host generates a multipart item model at `<namespace>:moddedmc/wall/<block_path>` and keeps the matching stock wall state for collision and water. The item model reads the post from custom model data flag 0 and the north, east, south and west arms from strings 0 through 3. The arm values are `none`, `low` and `tall`. A moving contraption can display that same item model with its captured selectors.

Native stairs, slabs and walls may carry extra logical properties. Register the full vanilla geometry state set for every combination of extra values and match the physical template to the declared geometry properties. Native shape changes preserve the extra values. A wall model named `*_wall_post_name` can pair with matching `*_wall_side_name` and `*_wall_side_tall_name` models.

For a standard wooden door, register the complete 64-state domain of its vanilla wooden door template. Match the facing, half, hinge, open and powered values in each physical state and start with the closed, unpowered lower half. The host handles paired placement, hand use and redstone. Use the `minecraft:doors` and `minecraft:wooden_doors` block tags and lower-half loot.

To register a two-block sliding door, provide all 64 iron-door physics states twice, with the same facing, half, hinge, open and powered values and an additional boolean `visible`. Start with a closed, unpowered, visible lower half. Use the closed iron template's shape for the closed visible state and register the open shape for the other states. The host places the upper half, updates both halves together, accepts hand use and wind charges, and pairs matching opposing hinges. Use lower-half loot and the `minecraft:doors` block tag for door placement and AI. Waxed copper door wire states carry the model independently of the physical state.

Create publishes `create:doors` v1 for add-ons that supply windowed folding or sliding doors. Register the block with the add-on's registrar and set its material, physics and loot through the usual interfaces. The service registers the iron-door states with `visible` and `windowed`, and supplies the collision and moving panels. Block model roots contain `block_bottom` and `block_top`. The display model root contains those two parts for sliding doors or `fold_left` and `fold_right` for folding doors. Each part also has a `_windowed` model. Forward the add-on's content events during its tick so Create updates the panels on state changes and chunk loads.

Create publishes `create:flywheels` v1 for kinetic flywheel variants. Register with the add-on's registrar and supply the block model and a direct item model for a moving Y-axis flywheel. Create supplies the three shaft-axis states, placement, zero-impact power transmission and carriage rotation. The add-on sets its material and loot and forwards its content events so Create handles newly placed, loaded and moved block entities. Forward use of the add-on's ingredient through `apply_recipe` to run a registered Create item application and consume the held stack.

To opt a content block into native candle behaviour, add it to the `minecraft:candles` block tag in the mod datapack. Register all 16 combinations of `candles=1..4`, `lit=true/false` and `waterlogged=true/false`, with the dry, unlit single candle first. Use matching candle physics templates for waterlogging and luminance (three per lit candle); state order otherwise does not matter. The tag enables stacking, support checks, ignition by vanilla ignition items and burning projectiles, and extinguishing by empty hand, water or wind charges. Extinguishing emits smoke; the mod supplies its models and any custom ambient particles. No new ABI table entries are required.

For content candles, the `moddedmc:candles_without_hand_extinguish` block tag lets empty-hand use fall through to the default block action. The `moddedmc:candles_without_wind_extinguish` block tag suppresses the candle's wind-charge extinguishing hook. Both tags preserve bucket extinguishing and all ignition paths.

### Real content tables

After item registration, the host groups vanilla and modded items by their default
`minecraft:equippable` slot in the item tags `moddedmc:equippable/<slot>`.
Recipes can reference these tags without listing the other installed mods.
Datapacks can change their membership on reload. A component patch on one stack
does not change its item's tag membership. Use `ItemStacks::component` to check
the effective value when a recipe needs it.

| Interface | Function | Contract |
| --- | --- | --- |
| `moddedmc:content` v1 (appended at offset 96) | `set_model_tint(reg, block, index, kind, rgb, item_rgb)` | Declare a model tint index for a staged block. Kind 0 is fixed RGB; 1, 2 and 3 use biome grass, foliage and water respectively. The item fallback is RGB; undeclared item indices default to white. |
| `moddedmc:content` v1 (appended at offset 152) | `set_model_position_noise_tint(reg, block, index, definition)` | Declare a generic seeded multi-octave simplex-noise tint converted to HSB at each block position. The definition supplies seed, strictly increasing octave levels, position scale, domain warp and vertical phase, hue scale/offset, saturation/brightness, and item fallback. The companion evaluates it from the verified pack catalog; fallback mode 0 uses `item_rgb`, mode 1 samples the targeted block, then the player's block position, then `item_rgb`. Octaves are limited to 1–16 values in −12…12; parameters are range checked. Require `Content::require_model_position_noise_tint()` before registering. Position-noise tint also applies to static block display models. The host stamps the source block coordinates on the display stack so that the companion samples the underlying block position. The held item continues to use its configured fallback. |
| `moddedmc:content` v1 (appended at offset 104) | `set_glass_render(reg, block, layer)` | Opt a staged glass-like native block into cutout (0) or translucent (1) chunk rendering, full shade brightness and suppression of faces between any two states of that registered block. Use a non-solid-render physical glass template and a native block model. Distinct states reserve distinct carrier IDs. SDK: `Content::require_glass_render()` and `set_glass_render(..., translucent)`. |
| `moddedmc:content` v1 (appended at offset 120) | `set_state_shapes(reg, selector, collision, collision_count, outline, outline_count, callback)` | Replace the collision and selection geometry of an exact staged state. Each array contains up to 32 finite `CollisionBox` values in block units (bounds from -1 to 2; min strictly below max). Empty arrays mean empty shapes. The optional synchronous movement collision callback receives the borrowed world and entity, state, position, feet height, sneaking and player flags; writes up to the supplied capacity and returns the count (zero means no collision; `usize::MAX` or invalid output falls back to static collision). It must not mutate the world or retain borrowed references. Context-free queries use the static shapes. SDK: `Content::require_state_shapes()` and `set_state_shapes(...)`. The companion receives both static shapes through `carrier_explicit_shapes.json` when all native states sharing a reserved full-cube carrier agree on them. An empty collision list disables carrier render occlusion and preserves the independent outline. |
| `moddedmc:content` v1 (appended at offset 248) | `set_collision_envelope(reg, selector, envelope)` | After registering a movement callback with `set_state_shapes`, declare a block-local box that contains all of its possible output boxes. The host includes this envelope in movement searches that reach beyond the anchor block. It leaves the state's static collision and selection shapes as registered. The envelope uses the same finite bounds as a `CollisionBox`. SDK: `Content::require_collision_envelope()` and `set_collision_envelope(...)`. |
| `moddedmc:content` v1 (appended at offset 272) | `set_client_player_collision(reg, selector, boxes, count)` | After registering an exact state's native collision callback, opt the companion into predicting the same player shape. Up to 32 finite boxes must stay inside the block cell. An empty list predicts no player collision. This does not change server movement, non-player collision, outlines, or context-free queries. Older companions keep the default shape. SDK: `Content::client_player_collision_available()` and `set_client_player_collision(...)`. |
| `moddedmc:content` v1 (appended at offset 128) | `set_block_itemless(reg, block, alias)` | Suppress the generated item for a staged block. An empty alias means air; otherwise pick-block and asItem resolve an existing item by identifier after registration. The block's states, entity, models and loot remain independent. An unknown alias fails registry initialization. Require this field before staging blocks that need it. |
| `moddedmc:content` v1 (appended at offset 184) | `set_potted_plant(reg, block, plant)` | Bind a staged single-state block with the potted-poppy physical template to a registered plant item. The native flower pot handles insertion, removal, item consumption and potting stats. The registered pot has no block item or block entity. Pick-block selects the plant. Vanilla and other registered bindings for the same item may not be replaced. The mod supplies the model and loot table. |
| `moddedmc:content` v1 (appended at offset 192) | `set_state_map_color(reg, state, color)` | Override the color of an exact staged native state on filled maps. Uses a vanilla map color name. A bare ID is valid when the block is a single state without properties. |
| `moddedmc:content` v1 (appended at offset 200) | `set_axe_stripped(reg, source, stripped)` | Bind the native axe stripping action between two registered content blocks. The native action copies shared state properties, plays the vanilla stripping sound and applies normal tool wear. |
| `moddedmc:content` v1 (appended at offset 232) | `set_multipart_model(reg, block)` | Render a staged block from its packaged multipart blockstate definition. The host selects the pieces from the exact logical state and uses one display per cell. Register after adding the block and before the world opens. |
| `moddedmc:content` v1 (appended at offset 168) | `on_clone_item(reg, callback)` | Read-only pick-block resolution for owned blocks, including itemless blocks. Return 0 for default, 1 and one complete saved stack at sink key zero, or 2 for no stack. Invalid or missing replacement suppresses the pick. Called before creative insertion or survival inventory matching, and does not mutate the world. Require `Content::require_clone_item` first. |
| `moddedmc:content` v1 (appended at offset 176) | `set_block_entityless(reg, block)` | Suppress implicit block-entity creation for a staged block that has no per-position data. A block registered with an explicit entity rejects this call. State IDs, items, and block callbacks remain supported. Require `Content::require_block_entityless` before staging blocks that use it. |
| `moddedmc:content` v1 (appended at offset 208) | `set_sign_pair(reg, sign, wall)` | Bind staged sign forms after the wall form aliases the standing item. Both forms use vanilla editing, text persistence, and support checks. |
| `moddedmc:content` v1 (appended at offset 256) | `set_sign_text_color(reg, sign, front, dye)` | Set the initial color for one side of a staged native sign. Check support with `Content::require_sign_text_color` at startup. |
| `moddedmc:content` v1 (appended at offset 136) | `allow_sneak_use(reg, block)` | Opt a block staged by the registering mod into normal block use callbacks even when sneaking with either hand occupied. Existing hand dispatch, main-hand-only default action and PASS to item use/placement are unchanged. Default is vanilla sneak bypass. Pre-use item interception can still skip or consume block use. SDK: `Content::require_sneak_use()` and `allow_sneak_use(reg, block)`. |
| `moddedmc:content` v1 | `add_block(reg, definition)` | Stage the block, its item, its block entity name and 1 to 16,384 ordered states. The first state is the default. States provide exact property strings, a vanilla physics template, optional collision and outline boxes in sixteenths, model resource locations, and a display orientation. |
| `moddedmc:block_physics` v1 | `set(reg, block, hardness, blast_resistance, tool_required, sound_from)` | Override physical properties on an already staged custom block. Blast resistance must be finite and nonnegative; the native explosion calculator uses it together with fluid resistance. SDK: `block_physics::require()?.set(...)`. |
| | `set_block_material(reg, block, material)` | Copy a vanilla block's hardness, blast resistance, place and step sounds, note instrument, tool requirement, and map color to a staged content block. Geometry and waterlogging come from its physical states. The definition can override hardness and set a named vanilla map color. Appended: check `Content::require_block_material()`. |
| | `set_beacon_color(reg, selector, rgb)` | Give a previously staged native block or exact state selector an optional beacon beam multiplier (packed 0xRRGGBB, including black). A bare block id applies to all states. Omit the call for ordinary behavior. Duplicate registrations and values outside 24 bits are rejected. Appended: check `Content::require_beacon_color()`. The companion reads the color from the verified pack and uses vanilla beam mixing. Different colors must have distinct reserved carrier states; exhausted carrier slots are rejected at startup. Unmodified clients cannot render arbitrary RGB beam colors. |
| | `trigger_bred_animals(player, parent, partner, child)` | Evaluate breeding criteria with the two adult entity type IDs and an optional juvenile type (empty for egg-laying). Appended, offset 64; missing on older hosts. |
| | `trigger_bred_entities(player, parent, partner, child)` | Evaluate breeding criteria against live entity handles with the player position as the distance origin. Custom mob identities are preserved. Pass no child for egg-laying. |
| | `set_comparator_output(reg, selector, strength)` | Assign a fixed analog output (0 to 15) to an exact state of a block already staged by this mod. Zero is a readable signal. Unknown states and duplicate assignments are rejected. Appended: require with `Content::require_comparator_output()`. |
| | `on_comparator_output(reg, block, callback)` | Enable live analog output for all states of an owned staged block. The synchronous read-only callback receives the borrowed world, position and exact runtime state and returns a strength clamped to 0–15. Zero is a readable signal. Cannot be combined with fixed output on the same block. Appended at offset 128; SDK: `Content::require_dynamic_comparator_output()`, then `Content::on_comparator_output()`. |
| | `state(selector)` | Resolve a block name or exact `namespace:path[key=value,...]` after registration. Missing definitions return `UNLOADED_STATE`. |
| | `on_tick(reg, callback)` | Call the mod once per loaded dimension in the server tick with queued state, neighbor and chunk lifecycle changes. The callback and its world handle are synchronous. |
| | `on_tick_with_external_nbt(reg, callback)` | Alternative tick registration, appended at offset 160. Require with `Content::require_external_nbt_events()`. Receives the normal events plus `EXTERNAL_NBT_CHANGED` (5) for this mod's owned content block entities after changed NBT is loaded by native commands such as `/data`, `/clone` or NBT-bearing block placement. Both state fields identify the current state; refresh the live entity snapshot, including its new incarnation. Superseded edits are discarded before dispatch. No-op loads preserve the content incarnation; normal SDK writes and chunk restoration do not produce this event. Existing `on_tick` consumers receive no new reason. Register only one tick callback. |
| | `on_replaced(reg, callback)` | Report replacement of an owned block by another block type after the state write and before the old block entity is removed. The callback can copy the old entity NBT and must defer world writes to the mod tick. Moved replacements have their own event reason. Appended. |
| | `on_native_block_loot(reg, callback)` | Transform each fully rolled native block loot stack before it spawns. Appended at byte 80 on 64-bit hosts; require with `Content::require_native_block_loot()`. |
| | `on_neighbor_shape(reg, callback)` | Register one synchronous shape callback per mod, called for its content blocks when the engine evaluates a neighbor shape update. The borrowed query supplies the world, current position/state, neighbor position/state and direction (down, up, north, south, west, east). Return the current state to keep it, a valid runtime state to replace it, or air to break it through normal loot and replacement handling. Return `UNLOADED_STATE` (Rust `None`) to defer to the existing host shape behavior; invalid IDs also defer. Do not write the world inside this callback. Appended at offset 88 on 64-bit hosts; require `Content::require_neighbor_shape()`. |
| | `on_can_survive(reg, callback)` | Register one read-only survival predicate per mod, receiving the borrowed world, position and candidate state. False rejects the final player placement before item debit or returns air during a neighbor-shape update, using the ordinary loot path. Also consulted by the world survival query. True preserves existing behavior; absent callbacks, SDK panics and checks without a live world defer to existing behavior. Return true for unrelated states owned by the mod. Appended at offset 112 on 64-bit hosts; require `Content::require_can_survive()`. |
| | `MOVED_STATE_CHANGED` | Event reason for a replacement made with `UPDATE_MOVED`, so a mod can detach a moved block (vanilla `isMoving`) instead of treating it as broken. |
| `moddedmc:items` v1 | `add_item(reg, definition)` | Stage an item with no block: its id, display name, the vanilla item it copies components from (stack size, food, tools), and its model. Stock clients see that vanilla item drawn with the model. Ids share one namespace with blocks. |
| | `item_durability(reg, item, max_damage)` | Give a registered standalone item a single-item stack limit and damage components beginning at zero. Appended to `moddedmc:items` v1. |
| | `ranged_profile(reg, item, pull_ticks, projectile_speed)` | Appended at byte 32, size 40. Opt a staged bow or crossbow carrier into native ranged behavior with positive draw ticks and finite positive projectile speed. Uses native ammunition, enchantments, durability and launch logic; crossbows apply charge-time enchantments and halve configured speed for fireworks. Existing explicit item-use callbacks have priority. Require `Items::require_ranged_profile`. |
| | `item_gauge(reg, item, definition)` | Appended at offset 40 on 64-bit hosts. Require `Items::require_item_gauge()` before registration. Declares a read-only companion bar and compact value/capacity tooltip for an owned standalone item. The definition specifies a nonempty ASCII custom-data key (up to 128 bytes, alphanumeric or `_.:-`), positive integer capacity, RGB bar and text colors and a unit (up to 16 UTF-8 bytes, no control characters). Missing values display zero, the bar hides at zero and its width is clamped to 0–13 pixels. Duplicate registrations fail. The host writes only verified resource-pack metadata; neither the host nor companion changes the item's saved data or energy capability. |
| | `item_wear_gauge(reg, item, definition)` | Append a presentation-only durability bar backed by a u16 little-endian value in a bounded custom-data byte array. A prefix and offset identify the layout. The companion draws the bar without altering the item or making it damageable. |
| `moddedmc:block_world` v1 | `read(world, positions, out, count)` | Read at most 4,096 positions without loading chunks. Unloaded positions return `UNLOADED_STATE`. |
| | `update_comparator_output(world, pos)` | Notify neighboring comparators, including through one solid block, after changing live analog data. Call for every affected loaded member of a multiblock after committing the data change. Returns false if unavailable or unloaded. Appended at offset 592; SDK: `World::update_comparator_output()`. |
| | `dimension_id(world)` | Canonical dimension registry ID for the callback world, such as `minecraft:the_nether`. Require `WorldExtension::Dimension`. |
| | `write(world, updates, count)` | Validate the batch before applying edits in input order. Each edit explicitly chooses neighbor and client notifications. `UPDATE_MOVED` is vanilla's move-by-piston and suppress-drops write: the replaced block entity is removed without side effects, so a container captured with `read_block_entity` doesn't scatter. Older hosts reject a batch using it. |
| | `write_with_neighbor_shapes(world, updates, count)` | Like `write`. For an entry with `UPDATE_FROM_NEIGHBOR_SHAPES`, resolve the new state's shape against the world just before applying that entry. Earlier edits in the batch are visible to the shape update. Require `WorldExtension::NeighborShapes`. |
| | `command_world(source)` | Borrow the command source's world for the callback. |
| | `read_entity`, `write_entity` | Copy Java named-root NBT for a loaded custom block entity. The write keeps its registered id and position and updates the chunk's saved copy. Writes have a 64 KiB limit. |
| | `rotate(world, position, axis, rpm)` | Set a rotating model's signed RPM around its positive X, Y or Z axis. |
| | `has_neighbor_signal(world, position)` | Vanilla `Level.hasNeighborSignal`. False when unloaded. Appended after the first release: require `WorldExtension::NeighborSignal`. |
| | `best_neighbor_signal(world, position)` | Vanilla `Level.getBestNeighborSignal`, with strength from 0 to 15. Returns 0 when unloaded. Appended: require `WorldExtension::BestNeighborSignal`. |
| | `destroy(world, position, drop)` | Vanilla `Level.destroyBlock`: break particles, loot when `drop`, then air or the block's water. Appended: require `WorldExtension::Destroy`. |
| | `game_time(world, out)` | Appended: the persisted overworld `getGameTime` / world-age tick clock, shared across dimensions. Continues while daylight cycle is disabled and is not changed by `/time set`. Returns false if the world handle is unavailable. Require `WorldExtension::GameTime` on servers supporting this entry. For refresh/decay deadlines, use this clock rather than `day_time` or `tick_count()`; saving a deadline does not by itself authorize destructive block replacement without an identity-guarded transaction. |
| | `compare_replace_content_entity(world, pos, expected_state, incarnation, expected, destination, replacement)` | Appended: identity-bound no-drop replacement of a loaded custom block and its block entity. Requires the exact state, process-local incarnation and full Java named-root NBT snapshot to still match. Destination must be a registered block state; a destination with a block entity needs full saved NBT of that entity ID and the exact site coordinates, while an entityless destination requires empty replacement NBT. A successful swap closes any open container screens and sends ordinary state/neighbor notifications after world locks are released. The chunk's state and pending entity NBT are updated together. Failure changes nothing. Require `WorldExtension::ContentEntityReplacement` and obtain the source with `World::entity_snapshot`; use `World::compare_replace_entity` for the operation. **This produces no drops**, and does not make an independent item-transfer/saved-data transaction crash-atomic. |
| | `face_sturdy(world, position, face)` | Vanilla `BlockState.isFaceSturdy`. False when unloaded. Appended: require `WorldExtension::FaceSturdy`. |
| | `support_face_shape(world, position, face, out, capacity)` | Block-local support face boxes extruded across the normal axis; writes up to capacity and returns total box count, or -1 for invalid/unloaded context. |
| | `center_support(world, position, face)`, `can_support_center(world, position, face)` | Vanilla CENTER and Block.canSupportCenter respectively; the latter also rejects the unstable-bottom-center tag on downward faces. Return -1 for invalid/unloaded context, otherwise 0 or 1. All three use down, up, north, south, west, east order. Require `WorldExtension::SupportFaces`; the SDK returns None when unavailable. Existing FULL support and collision queries retain their contracts. |
| | `compare_state(world, position, expected, next)` | Atomic conditional state change within the same registered block type. Preserves its existing block entity and sends ordinary listener/neighbor updates. False for unloaded positions, differing types, identical states, or a stale expected state. Appended: require `WorldExtension::CompareState`. |
| | `lightning_interact(world, positions, count)` | Byte 344. Clean copper to its first weathering stage, preserving wax and shared properties, and activate unpowered buttons, levers and lightning rods through native block behavior. Loaded positions only; at most 8192 entries. Returns number changed. Require `WorldExtension::LightningInteraction`. |
| | `block_solid(world, position)` | Byte 352. Native block-state solidity, -1 unloaded, 0 false, 1 true. Require `WorldExtension::BlockSolid`. |
| | `monster_spawn_dark(world, position)` | Byte 360. Native hostile-spawn difficulty and darkness, without requiring a valid floor. Require `WorldExtension::MonsterSpawnDark`. |
| | `playing_jukebox_nearby(world, center, radius)` | Byte 368. Loaded block-entity index and live playback state, inclusive cube with radius 0..=32. Require `WorldExtension::PlayingJukebox`. |
| | `block_movement_properties(world, pos, out)` | Byte 384. Loaded block's vanilla piston reaction, replaceability and block-entity flag. Returns false for an unloaded position. Require `WorldExtension::MovementProperties`. |
| | `sky_light(world, pos)`, `sky_darken(world)` | Bytes 392 and 400. Separate raw sky-channel light and current world sky darkening (each 0–15). Raw light ignores block light and time and returns zero in dimensions without skylight. Unloaded/out-of-height positions or invalid handles return -1. Require `WorldExtension::SkyLight`; SDK returns `Option<u8>`. |
| | `blast_resistance(world, pos, out)` | Byte 408. Vanilla block explosion resistance, including registered custom block physics overrides, excluding fluid resistance. Unloaded/out-of-height positions and invalid handles fail without writing. Require `WorldExtension::BlastResistance`; SDK returns `Option<f32>`. |
| | `tnt_explosion(world, center, power, fire)` | Byte 416. Dispatch a source-less TNT-style explosion with optional vanilla fire placement, honoring the TNT drop decay gamerule and explosion events. Finite coordinates, loaded center, and power in (0, 64] required; invalid inputs return false (bounded synchronous work). True means dispatched, not necessarily uncancelled. Require `WorldExtension::TntExplosion`; SDK returns `Option<bool>`. |
| | `fall_block(world, pos, expected)` | Byte 424. Convert an exact loaded, unsupported block to a native falling entity; normal entity-change events, gravity, landing, drops and save/load apply. Rejects stale states, unloaded source/support, air, liquid, vanilla block entities and custom blocks with nonempty saved data. Empty custom storage wrappers are supported. Returns the spawned entity ID or -1. Require `WorldExtension::FallingBlock`; SDK returns `Option<i32>`. |
| | `fall_block_upward(world, pos, expected)` | Byte 776. The same exact-state operation checks the block above and creates a native falling entity with upward gravity and ceiling landing. The direction persists through world save and load. Require `WorldExtension::FallingBlockUpward`. |
| | `filtered_outline(world, from, to, tag, out)` | Byte 432. Trace the empty-context block outline, ignoring fluids, entities and blocks outside the named block tag (vanilla plus datapacks). Vanilla interaction shapes override the face only. On a hit or miss, returns the exact location, block position, face (0–5), hit/inside flags and whether the returned position is tagged. Segments are limited to 256 blocks; invalid inputs, unknown tags and unloaded in-height cells fail without writing. Require `WorldExtension::FilteredOutline`; SDK returns `Option<abi::OutlineHit>`. |
| | `outline(world, from, to, out)` | Byte 608. Same trace and bounds as `filtered_outline`, without the tag filter. Stops at the first block outline, including noncolliding blocks; ignores fluids and entities. The `tagged` field is always false. Require `WorldExtension::Outline`; SDK `World::outline` returns `Option<abi::OutlineHit>`. This uses the empty selection context, not a player-specific shape context. |
| | `biome_water_color(world, pos)` | Byte 440. The native block-position biome's packed RGB water color (`0xRRGGBB`), including datapack biome definitions and seeded biome boundaries. Returns -1 for an invalid position, absent color or unloaded source/sample chunk; never loads chunks. Require `WorldExtension::BiomeWaterColor`; SDK returns `Option<u32>`. |
| | `mob_explosion_from(world, source, center, power, fire)` | Byte 448. Normal native resistance, exposure, damage, knockback, source attribution and MOB explosion gamerules (mob griefing and mob explosion drop decay). Finite coordinates, loaded center, live same-world source and power in (0, 64] required. True means dispatched, not necessarily uncancelled. Require `WorldExtension::MobExplosion`. |
| | `bonemeal(world, pos, expected)` | Byte 456. Verify the loaded state at the position, then invoke native block fertilization and its plugin events without requiring an item stack. False for unavailable/stale state or rejected target; true means native bonemeal accepted, not necessarily that the block changed. Require `WorldExtension::Bonemeal`. |
| | `has_structure_piece_at(world, pos)` | Byte 464. Query the generator's actual structure piece bounds for all registered structures, including datapack structures. Returns 1 inside a piece, 0 outside, -1 for an invalid world or unloaded/out-of-height position. Does not load chunks. Require `WorldExtension::StructurePieces`; the SDK returns `Option<bool>` (unknown must not be treated as unprotected). |
| | `set_biome_section(world, pos, ids, count)` | Byte 472. Atomically replace the 64 quart biome identifiers of the loaded chunk section containing the position (Y clamped to the chunk's section range). IDs use x-fastest, then z, then y order. Reject unknown IDs, invalid handles and unloaded chunks without mutation; mark changed chunks dirty and notify Java chunk watchers. Require `WorldExtension::BiomeSections`. |
| | `safe_landing_y(world, x, z)` | Byte 480. Highest standing Y in this world's column with a sturdy, dry, nonhazardous floor and two collision-free, dry, nonhazardous blocks above it, within build height and world border. May fetch/generate the target chunk; at most one such fetch is outstanding across the host, and a caller waits at most one second for it. Returns `i32::MIN` if unsafe, busy, timed out or unavailable; require `WorldExtension::SafeLanding`, SDK `World::safe_landing_y(x, z) -> Option<i32>`. A result is a terrain snapshot, not a teleport or a reservation; revalidate before teleporting and never use a fallback Y on failure. |
| | `block_solid_render(world, pos)` | Byte 488. Native `BlockState.isSolidRender` (opaque full cube), distinct from legacy solidity, redstone conduction and sturdy faces. Returns 1 for true, 0 for false, -1 if unavailable. Does not load chunks. Require `WorldExtension::SolidRender`; SDK returns `Option<bool>`. |
| | `break_block_as_entity(world, source, pos, expected_state, drop)` | Byte 496. Entity-attributed block destruction, respecting mob griefing, entity-change cancellation and protected-block vetoes. Checks the exact loaded state again after callbacks. Returns 1 if broken, 0 if vetoed or changed, -1 if unavailable. Requires a live same-world source; does not load chunks. Require `WorldExtension::EntityBlockBreak`; SDK returns `Option<bool>`. |
| | `compare_content_entity_archive(world, cell, archive)` | Byte 504. Durable exact compare of a loaded custom block entity (state, incarnation, complete saved NBT) and a registered saved-data archive with a persisted preimage. An identical block entity replacement uses the live cell as a guard while committing the archive edit. The block state and identity remain unchanged. Rejects stale, malformed or unavailable participants, contention and nested external checkpoints before committing. A pending committed decision requires restart recovery. The caller owns item accounting and must not write the archive separately. Require `WorldExtension::ContentEntityArchiveTransaction` and use `World::compare_entity_archive`; legacy entity-only CAS remains live. |
| `moddedmc:multi_entity_cas` v1 | `compare(world, entities, count)` | Durable exact compare of 1–8 distinct loaded registered content block entities in the same world. Each participant supplies position, state, incarnation and complete saved NBT from `World::entity_snapshot`, plus complete replacement NBT with the same entity ID and coordinates. State and incarnation stay unchanged. All preimages must match, including unchanged guards; false means no decision committed. A committed decision interrupted during publication requires restart recovery. The caller owns resource accounting in the opaque NBT. Require `multi_entity_cas::require()` and use `MultiEntityCas::compare`. Physical inventory slots are not supported by this interface. |
| `moddedmc:multi_entity_cas` v1 appended | `compare_archive(world, entities, count, archive)` | Same cell comparison, plus one registered saved-data archive's exact persisted preimage (including absence) and changed replacement in the same journal decision. Unchanged cells are guards. The caller must not separately write the committed archive or cell replacements. Use `multi_entity_cas::require_archive()` and `MultiEntityArchiveCas::compare_archive`. |
| `moddedmc:multi_entity_cas` v2 | `compare_player(world, player, slots, slot_count, entities, count, archive)` | Preserves the v1 table prefix and adds direct settlement outside a managed menu: 1–41 distinct physical player slots (including equipment), 1–8 distinct loaded registered content cells, and an optional exact persisted archive. The cursor and selected slot are unchanged. The player must be live in the same world; stale images, duplicate slots/cells, contention or an active external checkpoint reject before committing. Use `multi_entity_cas::require_player()` and `MultiEntityPlayerCas::compare_player`. The caller accounts for all item components and quantities in opaque cell/archive data. A committed but incomplete decision is recovered before admission. |
| `moddedmc:multi_entity_cas` v2 appended | `place_player(world, player, slots, slot_count, cells, count, archive)` | Journal exact physical player slots and 1-8 distinct loaded cells together with an optional persisted archive. Each cell must have a vanilla replaceable preimage without a block entity and a registered custom replacement state with its complete entity image when required. The caller chooses the placement and validates its gameplay conditions before submitting the exact plan. Rejects stale slots or cells. Require `multi_entity_cas::require_player_placement()` and use `MultiCellPlayerPlacement::place`. |
| | `replace_player(world, player, slots, slot_count, cells, count, archive)` | Journal exact physical player slots and 1-8 distinct existing custom blocks together with an optional persisted archive. Each cell compares its original state and, when present, live incarnation and complete NBT. Use incarnation zero and empty NBT for an entityless source. State changes publish only after the single durable decision. Require `multi_entity_cas::require_player_replacement()` and use `MultiCellPlayerReplacement::replace`. |
| | `remove_player(world, player, slots, slot_count, cells, count, null)` | Journal exact player slots and the removal of 1-8 loaded registered custom blocks. Compares the original state, incarnation and complete saved entity NBT (zero incarnation and no NBT for an entityless source). The destination must be air, or source water for a waterlogged source; no destination entity or archive is admitted. Checks native build permission, spawn protection, world border, block permission hooks and protected cells. Produces no native drops; the caller accounts for inventory credits. Require `multi_entity_cas::require_player_removal()` and use `MultiCellPlayerRemoval::remove`. |
| `moddedmc:multi_entity_cas` v3 | `compare_player_output(world, player, output)` | Commit exact physical player slots, loaded cell changes and new item drops in one durable decision. Use `multi_entity_cas::require_player_output()` and `PlayerCellOutput::compare`. Pass 1–41 distinct slots, 1–8 distinct cells and 1–8 complete item stack NBT images. Cell preimages include state and, for entities, incarnation and full NBT. The host checks build and block permissions, spawn protection, world border and protected cells. Drops are published at the player after recovery-safe settlement. The caller accounts for resources and every cell's gameplay and placement rules. False means no commit. |
| `moddedmc:multi_entity_cas` v4 | `compare_player_cells(world, player, output)` | Same exact settlement and permission checks, with 0–8 output items and support for an ordinary staged item-use callback. Include the actual active hand as an exact slot guard even when unchanged. The host compares the staged and live hands, rejects stale preimages and mirrors the committed hand before returning, including a creative unchanged hand. Use `multi_entity_cas::require_player_cells()` and `PlayerCellSettlement::compare`. V3 remains unchanged. |
| `moddedmc:multi_entity_cas` v5 | `compare_menu(world, player, edit)` | Use `multi_entity_cas::require_menu()` and `MenuEdit` for an open managed view with result actions. Compare the menu kind and inventory id, selected hotbar index, exact cursor and 1–41 distinct physical slots including the selected slot. Pin 1–8 distinct loaded content block entities by state, incarnation and full NBT. Replacements retain the block states. The same journal decision can create or update one archive and publish up to 64 overflow stacks at the player. Unchanged cells and slots serve as guards. Reject stale views, staged hands and nested checkpoints. The caller validates recipe, access and conservation. |
| `moddedmc:multi_entity_cas` v6 | `compare_output(world, entities, count, drops, drop_count, position, velocity)` | Use `multi_entity_cas::require_output()` and `CellOutput::compare` to journal 1–8 distinct loaded content block entities and up to 64 complete ground stacks together. Compare state, incarnation and full NBT. With drops, change at least one entity and supply a loaded destination and finite velocity. Invalid stacks, stale cells, nested checkpoints and cancellable spawn handlers refuse the operation. An empty drop list uses v1 comparison. The caller accounts for inputs, outputs and other resources. Recovery finishes a committed decision before admission. |
| `moddedmc:multi_entity_cas` v7 | `compare_menu_player(world, player, edit)` | Use `multi_entity_cas::require_menu_player()` and `MenuPlayerSettlement::compare` to replace exact carried stacks and the cursor of one still-open managed result view. Include the selected slot, even unchanged. One atomic player save owns both before live publication; no block, world drop or archive participant is accepted. Physical 0–35 and offhand 40 only. Missing support or a stale view/preimage refuses before mutation. If write/readback may have committed but cannot be verified, the server stops instead of continuing with stale live inventory. V5 still requires content cells. |
| `moddedmc:multi_entity_cas` v8 | `compare_catalogue_menu(world, player, edit)` | Require `multi_entity_cas::require_catalogue_menu()` before replacing managed result controls with typed stock cells. Only the single current managed catalogue gesture can settle: exact player, live usable screen, registered owner, world and inventory identity. Every participating block must be owned by that menu module, loaded at the unchanged registered state/incarnation with its exact complete entity preimage; no saved-data archive or ground drops. Existing player slot/cursor/selection comparisons and atomic settlement still apply. A failed result has not spent the inputs and must not fall back to an ordinary second payment in this callback. The separate v5 result operation and v7 player-only paths are unchanged. |
| `moddedmc:multi_entity_cas` v9 | `compare_catalogue_overflow(world, player, edit)` | Require `multi_entity_cas::require_catalogue_overflow()` for a paid typed catalogue gesture that must return exactly one count-one item on the ground. Uses the same one-shot player/world/screen/inventory/registration admission and exact cursor/selection/physical main-or-offhand slot preimages. No saved-data archive. Include the menu owner's exact loaded cells for placed storage, or zero cells when the held device and payment are both player-owned. Before exposing the item at the player, settle the physical payment and optional cell edits in the same decision. The caller owns item accounting and checks whether there is inventory room. A refusal spends nothing; never fall back to a second payment or separate spawn. Older v7/v8 behavior is unchanged. |
| `moddedmc:multi_entity_cas` v10 | `compare_guarded_archive_pair(world, source, receiver)` | From a genuine serial world tick, couple two different existing owner archives with each side's exact physical port and unchanged same-owner guards. One endpoint must belong to the dispatching owner. The Host compares state, incarnation, complete NBT and existing different archive preimages in one journal decision. Stale ports, same-key aliases and any mutable or foreign guard refuse without spending. The stationary dispatcher selects this suffix only when both registered proposals supply independent archives. |
| | `compare_replace_content_entity_archive(world, cell, archive)` | Byte 512. Durable no-drop replacement/removal of a loaded custom block entity and its block state together with a registered saved-data archive. Requires an exact state, incarnation, complete saved NBT and persisted archive preimage; both images must change. The destination must differ from the source and support either complete custom entity NBT at the same coordinates or no entity with empty replacement NBT. Rejects stale or unavailable participants and nested external checkpoints. A committed pending decision requires restart recovery. The caller owns item accounting and must not write the archive separately. Require `WorldExtension::ContentEntityReplacementArchiveTransaction`; use `World::compare_replace_entity_archive`. |
| | `write_entity_archive(world, pos, nbt, archive)` | Byte 520. Durably replace raw custom block entity NBT (64 KiB limit, keeping its registered id and position) and a registered saved-data archive in one journal decision. Requires a loaded live custom entity and a durable archive preimage; both images must change. Use during a serial world tick, since the raw write does not compare an earlier cell read. False means no decision committed; a committed failure requires restart recovery. The caller owns item accounting and must not write the archive separately. Require `WorldExtension::ContentEntityArchiveWrite`; SDK `World::set_entity_archive`. Legacy `write_entity` stays live-only. |
| | `has_named_structure_piece_at(world, pos, structure)` | Byte 528. Query actual generated piece bounds for a single registered vanilla or datapack structure ID. Returns 1 inside, 0 outside, -1 for unknown structure, invalid world or unloaded/out-of-height position. Does not load chunks. Require `WorldExtension::NamedStructurePieces`; SDK returns `Option<bool>`. |
| | `difficulty(world)` | Byte 536. Current native world difficulty: 0 peaceful, 1 easy, 2 normal, 3 hard, -1 unavailable. Require `WorldExtension::MobWorldQueries`; SDK `World::difficulty() -> Option<Difficulty>`. |
| | `sea_level(world)` | Byte 544. Sea level from this world's generator settings, not a fixed overworld constant; `i32::MIN` if unavailable. Require `WorldExtension::MobWorldQueries`; SDK `World::sea_level() -> Option<i32>`. |
| | `block_can_occlude(world, pos)` | Byte 552. Native `BlockState.canOcclude`, distinct from `isSolidRender`. 1 true, 0 false, -1 unavailable; does not load chunks. Require `WorldExtension::MobWorldQueries`; SDK `World::block_can_occlude(pos) -> Option<bool>`. |
| | `safe_landing_y_loaded(world, x, z)` | Byte 560. Same bounds, support, collision, fluid and hazard checks as `safe_landing_y`, restricted to an already loaded column of the supplied world. Never requests, loads or generates a chunk and never waits on a chunk fetch. Returns `i32::MIN` if unsafe or unavailable. Require `WorldExtension::LoadedSafeLanding`; SDK `World::safe_landing_y_loaded(x, z) -> Option<i32>`. Revalidate before teleporting and do not use a fallback Y. |
| | `safe_landing_near_loaded(world, x, z, y_hint)` | Byte 680. Finds the nearest safe standing height in a loaded column, preferring the higher Y on ties. Returns MIN for an unavailable chunk or MAX if there is no safe position. Require `WorldExtension::LoadedSafeLandingNear`. |
| | `harvest_replant(world, player, pos, mature, replanted, main_hand)` | Byte 736. Rolls native loot with the real player and held item, reserves one matching crop item, and conditionally replaces the loaded state with another state of the same block. Respects block permissions and the cancellable harvest event. A successful replacement plays the replanted state's particles and emits the player-attributed block-destroy event. Require `WorldExtension::HarvestReplant`. |
| | `lectern_book_snapshot(world, pos, state, incarnation, page, out)` | Byte 568. Read an occupied loaded lectern's exact state, process-local identity, current page and serialized stack NBT. False if absent, unloaded or invalid. Require `WorldExtension::LecternBooks`. |
| | `compare_lectern_book(world, pos, state, incarnation, expected_page, expected, replacement, page)` | Byte 576. Replace a single writable/written book in the same live lectern only when the exact snapshot matches. Rejects empty, malformed or stale input and clamps the new page. Updates the existing inventory, persistence and redstone; open screens observe the same inventory and page. |
| | `structure_bounds_at(world, pos, structure, index, start, pieces, capacity)` | Byte 584. Read an indexed generated start referenced by the loaded chunk, with inclusive integer start and piece bounds (24-byte `StructureBounds`: min/max `Pos`). Returns total piece count and writes at most capacity pieces (0 capacity queries count); -1 for unavailable, unknown ID, old chunks without saved snapshots or invalid/unloaded position, -2 for disabled structure generation, -3 for no matching start at index. Enumerate from index 0. No chunk loading or structure generation. Require `WorldExtension::StructureBounds`. |
| | `compare_transition(world, update, expected, event, event_position, source)` | Byte 592. Atomically compare and replace an exact loaded state, including across block types, with normal native replacement behavior and caller-selected `UPDATE_ALL`, `UPDATE_MOVED`, and `UPDATE_KNOWN_SHAPE` bits. Shape resolution is unsupported. An empty event ID skips emission; otherwise dispatch one native game event after the successful write, using a finite position and a loaded same-world source entity ID (or -1). Stale, unchanged, invalid or unavailable inputs return false without writing or emitting. Native plugin event cancellation still applies. Require `WorldExtension::CompareTransition`; SDK `World::compare_transition` takes an optional event tuple. |
| | `native_block_metadata_snapshot(world, pos, namespace, key, state, incarnation, out)` | Byte 616. Read one opaque namespaced byte value attached to a loaded live block entity, with its state and process-local identity. Empty output means the key is absent; false means no supported live entity, invalid key or value of another plugin type. Namespaces and keys are nonempty lowercase resource identifiers (at most 128 bytes each; keys may include slash). The value is not sent to clients or added to dropped items. Require `WorldExtension::NativeBlockEntityMetadata`; SDK `World::native_block_metadata`. |
| | `compare_native_block_metadata(world, pos, state, incarnation, namespace, key, expected, replacement)` | Byte 624. Compare the loaded state, identity and exact key bytes before replacing that key (maximum 16 KiB); empty expected means absent and empty replacement deletes. Other keys and block-entity data are unchanged. Writes persist with the entity through unload and restart; replacing the entity clears its metadata, while native edits preserve it. Snapshots are invalid after entity replacement or reload. This is a live CAS with normal chunk persistence, not a cross-file durable transaction. |
| | `native_sign_line_snapshot(world, pos, front, line, state, incarnation, out)` | Byte 632. Read raw and filtered component strings for row 0–3 of an ordinary or hanging sign. Sink keys 0 and 1, respectively. False for unavailable entities or oversized component preimages (64 KiB per string). Require `WorldExtension::NativeSignLines`; SDK `World::native_sign_line`. |
| | `compare_native_sign_line(world, pos, state, incarnation, front, line, expected_raw, expected_filtered, replacement)` | Byte 640. Atomically compare the live identity, state and both representations of a row before replacing it with literal UTF-8 text (at most 384 UTF-16 units). No component/click-event interpretation. Other rows, opposite face, wax, color, glow and active editor are preserved. Marks the chunk dirty and sends the live entity update to tracking clients. The mod supplies any narrower display length policy. Stale snapshots return false. SDK `World::compare_native_sign_line`. |
| | `collision_shape(world, position, out, capacity)` | Vanilla `BlockState.getCollisionShape(level, pos)` with an empty context, as f64 boxes relative to the block (random offset included); returns the box count, -1 when unloaded. Appended: require `WorldExtension::CollisionShape`. |
| | `describe_state(state, out)` | The full `namespace:block[key=value,...]` selector `Content::state` reads back, every property included. False for an unknown state. Appended: require `WorldExtension::DescribeState`. |
| | `fluid_id(world, position, out)` | `FluidState.getType()` registry id for vanilla and registered fluids, the source id for waterlogged and aquatic blocks, `minecraft:empty` for none. False when unloaded. Appended: require `WorldExtension::FluidId`. |
| | `read_block_entity(world, position, out)` | Vanilla `saveWithFullMetadata` for any block entity: id, position and fields as Java NBT. During its synchronous replacement callback, also reads the previous entity's pending saved NBT if it has not been instantiated. False when there is none or the position is unloaded. Appended: require `WorldExtension::BlockEntities`. |
| | `restore_block_entity(world, position, nbt)` | Replaces the entity of an already placed destination block with saved NBT, at the destination position. The saved id must match the entity the destination block made; at most `MAX_BLOCK_ENTITY_BYTES`. Marks the chunk dirty and sends clients the data. False when unloaded or mismatched. |
| | `block_drops(world, position, tool, out)` | Vanilla `Block.getDrops(state, level, pos, blockEntity, null, tool)`: one saved stack per sink call, without breaking the block or spawning anything. Empty `tool` is an empty hand. False when unloaded or the tool is unreadable. Appended: require `WorldExtension::BlockDrops`. |
| | `day_time(world, out)` | `DayTime { ticks, fixed_time }`: the overworld clock's total ticks (26.3 `Level.getOverworldClockTime()`, the day time every dimension shared in 1.21.1) and `DimensionType.hasFixedTime()`, which in vanilla holds exactly for the dimensions 1.21.1 called not `natural`. Appended: require `WorldExtension::Survival` (this row and the next three). |
| | `destroy_speed(world, position, out)` | Vanilla `BlockState.getDestroySpeed`: the loaded state's hardness, negative when unbreakable. False when unloaded. |
| | `can_survive(world, position, state)` | Native `BlockState.canSurvive` via Pumpkin's `can_place_at` for the proposed runtime state ID, including vanilla states, even if the target currently contains air. Call `World::can_survive` before placing the block or debiting the item. This read-only query does not test replaceability or perform placement (crops include their light check). 1, 0, or -1 for an unknown state or unloaded position. |
| | `block_item(state, out)` | Vanilla `Block.asItem()` as a namespaced id, `minecraft:air` when the block has none. False for an unknown state. |
| `moddedmc:fluid_world` v1 | `inspect(world, position, cell, fluid)` | Read a loaded block's runtime state and source, replaceability and waterlogging flags. Hosts with tick control also report whether the cell is a liquid block and whether it blocks motion. The sink receives the still-fluid id when the actual fluid state contains fluid. Loaded dry cells succeed without calling the sink. |
| | `schedule_tick(world, position, fluid, delay)` | Schedule a normal-priority fluid tick at a loaded position. Accepts a registered non-empty fluid id and a delay of at most 255 ticks, or `DEFAULT_FLUID_TICK_DELAY` for the fluid's usual delay in that dimension. |
| | `would_regenerate_source(world, position, fluid)` | Predict source conversion for a hypothetical flowing liquid at the position. Uses the world's gamerules for vanilla fluids or the registered conversion policy for native fluids, plus horizontal collision faces and the supporting block. Returns 1 or 0, or -1 if the required state is unavailable. |
| | `clear_ticks(world, position)` | Clear pending fluid ticks at a loaded position. The appended entry also indicates that block-world writes accept `UPDATE_KNOWN_SHAPE`, which skips neighbor shape updates independently of neighbor and client notifications. Require both with `fluid_world::require_tick_control()`. |
| | `velocity(world, position, out)` | Read the flow vector at a loaded fluid cell. A dry cell gives zero. The appended entry is available through `fluid_world::require_flow()`. |
| | `registry_id(fluid)`, `registry_name(id, out)` | Appended live fluid registry queries, including distinct source and flowing fluid IDs. Forward lookup takes a canonical namespaced identifier and returns -1 if unknown; zero is valid (`minecraft:empty`). Reverse lookup emits UTF-8 at sink key zero and returns false for unknown IDs. Require `fluid_world::require_registry()`; the SDK returns `Option<u32>` and `Option<String>`. IDs belong to the active registry, not bucket items or block states. Custom IDs are reserved in the world's registry map and survive restarts. |
| | `register_pair(reg, source, flowing, bucket)`, `identity(id, by_bucket, out)` | Declare distinct source and flowing resource IDs in the same namespace as an already staged filled bucket item. Duplicate fluid IDs or bucket bindings are rejected. Successful mod registration commits the declaration at world startup; look up either fluid ID or the bucket ID (sink keys 0/1/2 return source/flowing/bucket). Require the appended table with `fluid_world::require_registration()`. This legacy call declares identity metadata. Use native registration below to install a liquid block, numeric IDs and a working bucket. |
| | `heights(world, position, out)`, `clip(world, position, from, to, out)` | Appended fluid geometry, available through `fluid_world::require_geometry()`. Heights are the fluid state's own height and world-aware height in block units (1 when matching fluid is above, zero for dry cells). Clip returns the first vanilla fluid-shape hit in absolute coordinates for the supplied cell only, including the vanilla inside-hit probe. False on miss, invalid segment or unavailable cell; no block/entity clipping or chunk loads. SDK returns optional heights or hit position. |
| | `source_outline(world, from, to, out)`, `volume(world, fluid, box, out)` | Require the appended table with `fluid_world::require_contact()`. Outline traces compare block outlines with source-fluid shapes and return the closest face and hit position. Blocks win ties and loaded misses return the endpoint. Volume measures absolute AABB intersection against world-aware fluid heights in cubic blocks, including flowing and waterlogged cells of the named family. Unavailable queries fail without loading chunks. The trace limit is 256 blocks and the volume limit is 4,096 cells. |
| | `register(reg, definition)`, `definition(fluid, properties, out)` | Require the appended table with `fluid_world::require_native()`. Stage one liquid from distinct source and flowing names, a new liquid block name and a filled bucket item already staged by the same mod. All four IDs share a namespace. The host gives the bucket native interactions and a stack limit of one. Both fluid IDs become queryable before worlds open. Definition lookup takes either ID and returns the properties plus the block, still texture and flow texture at sink keys 0, 1 and 2. |
| | `set_bucket_vaporize(reg, bucket, callback)` | Require the appended table with `fluid_world::require_bucket_vaporize()`. Set one callback on a native filled bucket staged by the same mod. Player and dispenser placement call it after checking the target, including plugin cancellation for players. True skips placing fluid and retains the ordinary empty-bucket remainder and creative rules. False continues ordinary placement. |
| `create:open_pipe_effects` v1 | `declare(fluid, callback)` | Set a fluid's consuming effect before worlds open. The callback receives the actual millibuckets and the open pipe's world-space effect bounds after the source debit. True consumes the transfer without placing a fluid block. False restores the source amount. Callbacks must not reenter Create. |
| `create:crusher_kills` v1 | `observe(callback)`, `eject(world, controller, facing, stack)` | Add a callback before worlds open. Create calls it after a living entity dies from crush damage between its wheels, with the controller position, output facing and the entity's experience reward, once the entity borrow has ended. `eject` spawns a saved `ItemStack` at that controller's output with the controller's speed and bypass tag. |
| `create:transport_processing` v1 | `on_commit(selector, callback)` | Appended registration for an existing processor. After a successful machine preimage comparison, the callback receives the applied action and both machine NBT images. Create applies the validated item changes in the same synchronous tick. Callbacks must not reenter Create. |
| `moddedmc:loaded_volume` v1 | `inspect(world, bounds, ignored_blocks, ignored_count, out)` | Inspect native block collision and water intersecting an absolute world-space box. False means invalid bounds, an unknown excluded block, or unavailable terrain, including the margin needed for overhanging collision shapes. Never loads a chunk. Use `loaded_volume::require()` and `inspect` in the SDK. |
| `moddedmc:loaded_volume` v2 | `inspect_rotated(world, bounds, yaw_degrees, ignored_blocks, ignored_count, out)` | Same guarantees as v1, with exact horizontal footprint clipping against native collision shapes and fluid heights. Bounds describe the box before rotation about its vertical center axis; positive yaw rotates +X toward +Z. Retains the v1 query. Require with `loaded_volume::require_rotated()`. |
| `moddedmc:volume_contacts` v1 | `blocks(world, volume, blocks, block_count, out, capacity)`, `entities(world, volume, except, out, capacity)` | Exact positive-volume intersections with matching block cells (including non-solid plants) or native live non-spectator entity bodies. Returns total count, or `usize::MAX` for invalid/unavailable input; never loads terrain. SDK `loaded_volume::require_contacts()` rejects incomplete results. Caller owns any additional multipart or custom hull geometry and chooses effects such as ice replacement. |
| `moddedmc:loaded_cell_replace` v1 | `replace(world, observed_cell, next_state)` | Atomic loaded-cell replacement across block types, e.g. ice to water. Rejects stale, invalid, unloaded or unchanged state; normal neighbor/listener notifications, no mining loot. SDK `loaded_volume::require_cell_replace()`. `CellReplace::replace_state(world, pos, expected, next)` uses exact runtime state IDs directly without a volume query, e.g. an empty cauldron to `minecraft:water_cauldron[level=1]`. A stale preimage leaves the block unchanged. `World::compare_state` remains restricted to the same block type. |
| `moddedmc:actor_leashes` v1 | `holder(actor)`, `attach(actor, expected, holder)`, `attach_fence(actor, expected, pos)`, `detach(actor, expected, drop_lead)` | Native leash connections for managed nonliving actors; uses vanilla leash events, link packets and fence knots. Initial attach, transfer and detach compare the observed connection; a stale holder can be detached independently. Fence placement requires loaded fence terrain and an active entity chunk. SDK `native_entity::require_leashes()`. The mod owns rope persistence, pulling physics, snap thresholds and item consumption; restore using its saved holder UUID or fence position. |
| | `fence_actors(player, pos, reach, sink)`, `bind_fence_mobs(player, pos, knot)` | Appended. Require `Leashes::require_fence_actions()`. The read-only query returns the live knot ID at a loaded fence (0 absent, -2 invalid) and emits the IDs of managed actors attached to that knot or the given player within the block bounds inflated by a radius from 0 through 12. IDs are sink keys with empty payloads. The binding action transfers native mobs whose bounds intersect the fence block inflated by seven and whose live holder is the given player. Supply the exact knot ID or 0 to reuse or create a knot at the post. True claims the click once eligible mobs are found, even if a transfer is rejected. False leaves the world untouched. During pre-use ray dispatch for the same player and post, this replaces the native fence leash fallback and leaves ordinary items available if no callback consumes the gesture. Call from a server-validated use and let the owning mod update its own actors. |
| | `attach_fence_exact(actor, expected, pos, knot, key, data)` | Appended. Requires the loaded fence cell and its active entity chunk. Transfers only from the expected live holder (0 for unbound). Supply a positive knot ID to require that exact knot at the post, or 0 to reuse or create its canonical knot. Returns the canonical knot ID on success and -2 on rejection. `Leashes::require_fence_actions()` checks through this slot. Pass two empty strings to omit the saved-data update. Otherwise the key and NBT follow `entities.set_data`. The host validates the exact fence, knot and live holder before writing the data and moving the link under the chunk snapshot gate. This operation does not flush to disk. |
| | `on_shear(reg, key, validate)` | Appended. Require `Leashes::require_shear()` and register after the actor kind. After vanilla's cancellation checks, the validator receives the named-root NBT at the registered key, the live holder UUID, and the knot position if present. The callback must be nonblocking and must not call the host. Acceptance clears the saved record and unlinks the same holder under native guards. A missing or rejected record leaves the link intact. Pumpkin publishes the unlink and drops the lead after commit. |
| `moddedmc:actor_controls` v1 | `submit(actor, rider, keys)`, `input(actor, rider)` | Native player keys or transient NPC key frames on a managed actor. Submission requires a live living non-player direct rider and known PLAYER_INPUT_* bits; frames expire after the next world tick, and are never saved. Reads validate current direct rider and return -1 if unavailable. SDK `native_entity::require_controls()`; owning mod still selects an eligible helm/driver and applies game-specific controls. |
| | `water_evaporates(world, position)` | Read the world's 26.3 water evaporation setting for a loaded position. |
| `moddedmc:entities` v1 | `has_scoreboard_tag(entity, tag)` | Appended scoreboard tag membership check. Require `EntitiesExtension::ScoreboardTags` before relying on the result. |
| `moddedmc:entities` v1 | `players(world, out, capacity)` | Appended. The ids of the world's players, spectators and dead ones included; returns the total, which can exceed `capacity`. Require `EntitiesExtension::Players`. |
| `moddedmc:entities` v1 | `age(EntityRef) -> i32` | Appended at byte 248. Vanilla entity tick count, including item entities; -1 for an invalid entity. The SDK returns `None` on older hosts. |
| `moddedmc:entities` v1 | `player_permission_level(player)` | Appended at byte 736 on x64. Read the borrowed player's live numeric operator level from 0 to 4, or -1 if unavailable. SDK `Player::permission_level()` returns an option. |
| `moddedmc:entities` v1 | `player_is_listed_operator(player)` | Appended at byte 744 on x64. Read current operator-list membership, including entries at level 0. Returns 1 for listed, 0 for unlisted and -1 if unavailable. SDK `Player::is_listed_operator()` returns an option. |
| `moddedmc:entities` v1 | `player_has_named_permission(player, name)` | Byte 752 on x64. Resolve a live named permission, including explicit grants, defaults and permission hooks. Returns 1 for allowed, 0 for denied and -1 if the exact player context is unavailable. SDK `Player::has_named_permission()` returns an option. |
| `moddedmc:entities` v1 | `world_random_int(entity, bound)` | Appended at byte 776 on x64. Draw from the entity's current world gameplay stream with an exclusive positive bound. Returns -1 for invalid inputs. Require `EntitiesExtension::WorldRandom` before using `Entity::world_random_int`. |
| `moddedmc:entities` v1 | `dominant_arm(entity)` | Appended living-entity main-arm query. Returns 0 for left, 1 for right and -1 for an unavailable arm. Use `EntitiesExtension::DominantArm` and `Entity::is_right_handed()`. |
| `moddedmc:entities` v1 | `on_entity_inside(reg, callback)` | Stage one callback per mod, called like vanilla `Block.entityInside` for entities touching one of the mod's blocks. It gets the world, position, state and a borrowed entity, all valid only during the call. |
| | `view(entity, out)` | Fill kind bits (player, living, item), on-ground flag, position, motion, yaw, pitch, head yaw and body yaw. For native mob movement, the on-ground flag includes downward vertical collisions with blocks or entities, even without a supporting block; upward collisions do not set it. |
| | `type_id(entity)` | The entity type's resource name. |
| | `change(entity, change)` | Apply the masked fields: motion (resent to clients, a player's own client included, like vanilla `hurtMarked`), yaw, head yaw, body yaw, on-ground. Non-finite motion is rejected. |
| | `id`, `with_entity(world, id, ctx, visit)` | The movement extension, appended to the table (`EntitiesExtension::Movement`). An entity's id, and a borrowed entity for a loaded id, valid during `visit`. |
| | `flags(entity)` | The existing word also reports `ENTITY_NONPLAYER_BURNING` and `ENTITY_NONPLAYER_SPRINTING` for live, native, non-player living bodies. They observe the actual game flags (not an inferred speed threshold); players keep their existing activity API, and modded carrier bodies are not admitted by these bits. Older hosts leave both bits clear. No function table or descriptor layout changed. |
| | `flags`, `body` | Alive, sneaking, flying, hanging (`HangingEntity`) and push-ignored (`IGNORE_ENTITY` piston reaction) bits; bit 512 (`ENTITY_BLOCKING`) reports native active item blocking after its delay; bit 2048 (`ENTITY_PUSHABLE`) reports native entity pushability; bit 4096 (`ENTITY_NON_LIVING`) is set on non-living entities and bit 8192 (`ENTITY_IS_PLAYER`) is set on players (all unset on older hosts). The collision box and movement input, which for a player comes from the keys their client last sent. |
| | `move_by`, `set_position`, `reset_fall_distance` | Vanilla `Entity.move(SELF, delta)` with block collisions and stepping, `setPos` and `fallDistance = 0`. Pumpkin's move skips players, whose client moves them. |
| | `reset_player_floating_ticks` | Optional tail slot at byte 976. Resets the Java connection's player and vehicle floating counters for validated server-controlled movement, without changing flight abilities or server settings. Returns false for nonplayers; succeeds without a counter change on non-Java connections. Require `EntitiesExtension::PlayerFloatingTicks` when the mechanic depends on it. |
| | `fire_immune(entity)` | Optional read-only native type/explicit mod override, not a temporary fire-resistance effect or equipment. SDK: `Entity::fire_immune()` returns `None` for older hosts or unavailable handles; `EntitiesExtension::FireImmunity` for explicit negotiation. |
| | `add_effect`, `step_height`, `set_step_height` | Vanilla `addEffect` by effect id, and the `minecraft:step_height` base value. |
| | `entities_in(world, min, max, except, out, capacity)` | Ids of the entities and players whose boxes intersect the box. |
| | `has_indirect_passenger(entity, other)` | Vanilla `hasIndirectPassenger`. |
| | `seat_occupant(vehicle, index)` / `controlling_passenger(vehicle)` | Appended at bytes 776 and 784. Read the live direct rider in a stable seat, or the controller selected by the native vehicle. Return an entity ID or -1 for absent or unavailable. Stable seats use their explicit indices. Mods still decide which of their stations grants control. SDK: `EntitiesExtension::RidingQueries`. |
| | `is_simulated_player(entity)` | Appended at byte 880. True for a server-owned simulated player and false for connected players or other entities. SDK: `EntitiesExtension::SimulatedPlayer` and `Entity::is_simulated_player`. |
| | `item_frame(entity, support, face, stack)` | Inspect a loaded native item frame or glow item frame. Returns the supporting block position, outward direction (0?5), and saved displayed stack. An empty successful stack denotes an empty frame. |
| | `damage_blocking_item(entity, wear)` | Verify an active player block and an unchanged stack in the native use hand. Award item-use credit and apply the supplied durability wear, including vanilla Unbreaking and break handling. Zero wear only awards use credit. |
| | `registry_id(entity)` | The fully qualified native carrier registry key, including the vanilla namespace. The legacy `type_id` continues to return the native resource name. |
| | `opaque_data(entity, key, sink)`, `set_opaque_data(entity, key, bytes)` | Read and write mod-owned opaque bytes as saved NBT byte arrays. Use a valid namespaced data key and at most 64 KiB. Empty input removes the key. Compound reads and writes keep their original format and calls. |
| | `set_mob_dimensions(entity, width, height, eye_height)` | Refresh a registered mod mob instance with the supplied adult dimensions, retaining native age and scale modifiers. The mod re-applies the dimensions on load when they depend on its saved state. |
| | `data(entity, key, out)`, `set_data(entity, key, nbt)` | A mod compound saved with the entity under `key` (Pumpkin's entity `data`; NeoForge `getPersistentData()`), Java named-root NBT up to 64 KiB, empty removes. Keys use the `ResourceLocation` charset, at most 64 bytes. Appended: require `EntitiesExtension::Data`. |
| | `compare_data_archive(entity, key, expected, replacement, archive_key, archive_expected, archive_replacement)` | Appended at byte 664; require `EntitiesExtension::JournaledData`. Journal the exact custom compound and a registered, already durably saved archive together. Empty entity NBT denotes absence; empty archive bytes denote a present empty value. Both owners must change. Supported loaded non-player root entities without passengers; stale, unavailable or unsupported images return false before a decision. After a committed apply failure the host stops for restart recovery. The caller owns conservation in its opaque images and must not separately write either replacement. Legacy `set_data` remains live-only. |
| | `is_arthropod(entity)` | Byte 672. Native entity type membership in `minecraft:arthropod`, including the native carrier type of a custom mob. 1 true, 0 false, -1 unavailable. Require `EntitiesExtension::Arthropod`; SDK `Entity::is_arthropod() -> Option<bool>`. |
| | `display_name(entity, out)` | Byte 680; table size 688. Copy the live player display name or non-player custom/default name to sink key zero as flattened UTF-8 using the server's English locale. Registered mobs use their own name rather than their carrier. No style or hover metadata is returned; unresolved translation keys follow the engine's text fallback. False for an invalid handle. Require `EntitiesExtension::DisplayName`; SDK `Entity::display_name() -> Option<String>`. |
| | `may_build(entity)` | Vanilla `Player.mayBuild()`: false for other entities and for Adventure and Spectator players. Appended: require `EntitiesExtension::MayBuild`. |
| | `spawn_carrier(world, kind, position, key, nbt)` | A saved, non-living carrier with mod data `nbt` under `key` set before it's added: `CARRIER_MARKER` is a vanilla marker (never sent to clients, for Super Glue selections and similar), `CARRIER_SEAT` an empty, invisible `item_display` whose passenger seat is its own position. `CARRIER_TAMEABLE_SEAT` also drives the native sitting pose for tamable species as passengers mount, restore, and dismount, without changing the owner or saved command. Its optional `moddedmc:stationary_seat` entity data (`support_tag: String`) checks the carrier’s loaded supporting block and removes the carrier when empty; clear that data before transferring it to a moving contraption. Optional `allow_actor_pickup: Byte` permits a registered direct leaf actor to transfer one item to the actual empty clicked hand, comparing the leaf and preserving its seat on refusal. Older Hosts can decline this optional kind; callers may fall back to an ordinary seat. Returns the id or -1. Appended: require `EntitiesExtension::Carriers` (this row and the next five, plus the `ENTITY_NO_PHYSICS` and `ENTITY_PASSENGER` flags). |
| | `discard(entity)` | Vanilla `Entity.discard()`: removed without drops or a save, riders dismounted. Returns true only when this call claims the removal. Returns false for players or if another removal already claimed the entity. |
| | `start_riding(entity, vehicle, force)` | Vanilla `Entity.startRiding(vehicle, force)`: refuses its current vehicle, itself and ride cycles; without `force`, a sneaking rider or an occupied single-seat vehicle; dismounts from an earlier vehicle; fires the mount events and sends the passenger list. Configured native actor capacity also applies to forced mounts. True when it now rides `vehicle`. Pumpkin has no boarding cooldown, so that part of `canRide` is absent. |
| | `stop_riding(entity)` | Vanilla `Entity.stopRiding()`, living riders placed at their dismount position. False when not riding. |
| | `vehicle(entity)` | The ridden entity's id, 0 for none. |
| | `entities_matching(world, min, max, except, exclude, skip, out, capacity)` | `entities_in` with entities carrying any `exclude` flag bit filtered out before counting, and the first `skip` matches left out, so a caller pages through any number of results. Returns the matches after `skip`. |
| `moddedmc:interaction` v1 | `on_use_on_block(reg, callback)` | Stage one callback per mod, called like vanilla `Item.useOn` for any of the mod's content items, block items included. It gets the world, the player (an entity reference), the held stack and the context: item id, clicked position and face, hit point, sneaking and creative. `PASS` lets the server place the item's block as usual. |
| `moddedmc:interaction` v1 extension | `on_vanilla_use_on_block(reg, callback)` | Stage one callback per mod for vanilla items at the same item-use phase, before the item's built-in behavior. Returning `PASS` leaves the stack and world unchanged and continues to the next callback, then vanilla. The first handled result ends item dispatch. Require `InteractionExtension::VanillaItemUse` before registration. |
| | `place_held_block(player, clicked, face)` | Place the current hand's block during a content block use through the normal player placement pipeline. The caller spends the item for each successful placement. Require `InteractionExtension::PlaceHeldBlock`. |
| | `on_item_use(reg, callback)` | Normal use for this mod's items. Borrows both hand stacks and passes the initial outline ray hit. Return 0 to continue default dispatch, -1 to handle the action, or a positive tick count on start to enter timed use. Finish and release receive the original hand only while it still holds the original item and components. A handled finish replaces default consumption. Require `InteractionExtension::ItemUse`. |
| | `on_item_use_stages(reg, callback)` | Appended at byte 304. Alternative to `on_item_use`, with an additional elapsed-ticks argument and `ITEM_USE_TICK` (3). Start receives zero, tick receives 1 through the duration, finish receives the duration and release receives the number of completed use ticks. Tick and release are suppressed if the original hand stack or selected main-hand slot has changed. A handled tick can update the active stack's components and continue the timer. Require `InteractionExtension::ItemUseStages`; legacy callbacks never receive tick. |
| | `on_item_use_control(reg, callback)` | Append-only opt-in at offset 352. Uses the staged context with elapsed ticks as u32. Positive i32 results start a duration on START. Return -2 on TICK to commit hand edits and stop without invoking RELEASE. Earlier callbacks retain their u16 elapsed and duration limits. |
| | `item_use_animation(reg, item, ticks)` | Add held-use prediction to the stock Java view of a registered standalone item. The client can release early. The server still uses the callback's timer and never consumes the rendered carrier. Require `InteractionExtension::ItemUse`. |
| | `UseBlock::action_bar(text)`, `ItemUse::action_bar(text)` | Send an action bar message to the player using a block or item. The SDK checks the appended field and skips the message on older hosts. |
| | `on_melee_damage(reg, callback)` | Appended. Require `InteractionExtension::MeleeDamage`. The item's owning mod can modify a player's direct melee damage before target defenses. The callback receives the item ID, the target's registered mod mob ID (empty for vanilla), and the damage. Invalid return values preserve the original damage. |
| | `add_exhaustion(player, amount)` | Add food exhaustion through the vanilla player method, which skips invulnerable players and fires the exhaustion event. Require `InteractionExtension::Exhaustion`. |
| | `on_use_item(reg, callback)` | Immediate use of this mod?s content item from either hand, after the timed callback if it passes. Supplies the held stack and packet yaw and pitch. Require `InteractionExtension::ImmediateItemUse`. |
| | `on_player_placed(reg, callback)` | Observe a successful player placement of this mod?s content block. Require `InteractionExtension::PlayerPlaced`. |
| | `on_use_mob(reg, kind, callback)` | Appended. Require `InteractionExtension::MobUse`. Stage one right-click callback per registered mod mob type or the vanilla `minecraft:villager` type. It receives the world, player, mob, held stack, hand, sneaking and creative state. `PASS` lets the carrier handle the click. |
| | `on_use_actor(reg, callback)` | Appended. Require `InteractionExtension::ActorUse`. Register the mod's native actor kind first. Same context as `on_use_mob`, with the actor in the target handle. Stack changes are written to the clicked hand. `PASS` continues to the legacy actor `Used` event; all other results consume the click. |
| | `on_player_block_permission(reg, callback)` | Appended. Require `InteractionExtension::PlayerBlockPermission`. One synchronous, read-only decision for the owning mod's native block placements and player destruction, with live world, player, position, state, action, creative and sneaking. Placement receives the resolved target and intended state; destruction receives the existing state. Return false to deny before world mutation, placement/destruction notifications, drops or item debit, and resync the client. No callback means allow; SDK panic or unavailable borrowed context means deny. Non-player changes do not invoke it. |
| | `on_player_mined_loot(reg, tool, callback)` | Byte 424. Require `InteractionExtension::PlayerMinedLoot`. Matches one tool item ID. After a successful non-creative harvest, before tool durability, supplies the exact tool and complete native loot batch rolled with the original block entity present. A successful callback returns consumed counts after its receive commits. Unconsumed counts spawn normally, and native XP is unchanged. |
| | `on_entity_block_placement(reg, callback)` | Byte 416. Require `InteractionExtension::EntityBlockPlacement`. Each registered read-only policy may veto a proposed non-player placement before block mutation and any journal debit. Detached native block-item placement, every cell in its supported journaled plan, falling blocks, snow golems, turtle eggs, frogspawn, enderman placement and villager planting are covered. The source is absent for detached placement. |
| | `on_global_block_permission(reg, callback)` | Byte 336. Require `InteractionExtension::GlobalBlockPermission`. Like the existing permission hook, but opt-in across all vanilla and native blocks. Includes creative operator status (creative and permission level at least two). Every registered policy must allow; the owning mod's existing callback remains independently enforced. |
| | `on_explosion_blocks(reg, callback)` | Byte 344 (table size 352 on 64-bit). Require `InteractionExtension::ExplosionBlocks`. Borrow the world, optional direct source, creative operator status and affected positions after ray collection. Remove positions using the SDK's `ExplosionBlocks::retain`; the raw callback clears corresponding admission bytes (initially one), and false removes all. Filters compose by intersection, before block effects, drops and fire; entity damage and knockback are unaffected. Callbacks are synchronous and read-only except for their removal mask. A panic fails closed. |
| | `on_recipe_taken(reg, callback)` | Byte 368 (table size 376 on 64-bit). Require `InteractionExtension::RecipeTaken`. Observes each actual Java recipe result take after the screen lock is released, with borrowed world, player and saved result NBT. Recipe previews and unsuccessful takes do not emit this callback. |
| | `on_explosion_resistance(reg, callback)` | Byte 376 (table size 384 on 64-bit). Require `InteractionExtension::ExplosionResistance`. Supply a read-only snapshot of positions and additional finite nonnegative blast resistance before the ray march. Contributions compose by maximum, alongside the native resistance, and affect ray propagation. |
| | `on_recipe_permission(reg, callback)` | Byte 384 (table size 392 on 64-bit). Require `InteractionExtension::RecipePermission`. Read-only admission before a player takes a crafting or smithing result; receives the world, player, one nonempty input and the result as borrowed saved stack NBT. False denies taking the result. The screen is locked, so callbacks must not access its inventory, cursor or mutate the world. |
| | `on_recipe_dropped(reg, callback)` | Byte 392 (table size 400 on 64-bit). Require `InteractionExtension::RecipeDropped`. Observes a result thrown directly from a crafting or smithing slot, with the actual spawned item entity and the exact result stack. The screen has been unlocked. No callback is emitted if that item was not spawned. |
| | `start_held_block_use(player, stack)` | Byte 400 (minimum table size 408 on 64-bit). Require `InteractionExtension::HeldBlockUse`. This starts the native use animation for the borrowed hand from a content block use callback. The callback repeats while the same item, slot, block state and ray target remain valid. Release, completion, an invalid target or an unsuccessful callback stops timed use. |
| | `held_block_use_ticks(stack)` | Byte 408 (minimum table size 416 on 64-bit). Require `InteractionExtension::HeldBlockUseTicks`. Only the repeated callback for the exact borrowed stack receives elapsed ticks starting at 1. Direct interaction returns 0. The SDK maps 0 to `None`. |
| | `block_use_hand_side(stack)` | Byte 464, size 472 on 64-bit. For the exact stack in a block use, return physical side 0 for left or 1 for right using the configured main arm. Return -1 outside that context. |
| | `block_use_allowed(world, player, pos, bypass_spawn_protection)` | Byte 472, size 480. Check the live player's world, world border and spawn protection. Bypassing spawn protection still requires a matching world and position within the border. |
| | `entity_use_hit(target, stack, out)` | Byte 480, size 488. Read the current native InteractAt hit relative to the target and its native facing, synchronously for this exact borrowed target and hand. Returns false outside the original click or on an absent hit. In Rust use `UseMob::hit()`; older hosts return `None`. |
| | `on_player_melee_action(reg, callback)` | Byte 488, size 496 on 64-bit. Require `InteractionExtension::PlayerMeleeAdmission` and world/entities access. Register one read-only policy per mod for direct native attacks (non-null target) and arm swings (null target). It receives the engine's partial-tick-zero recovery and current sampled swing progress. Suppression ends a direct attack before the existing observer, damage, cooldown reset or wear; for a swing it prevents the server animation. Restart resets only an admitted swing. Otherwise vanilla continues. A stock client may still show its own locally predicted swing. |
| | `on_bonemeal(reg, callback)` | Appended. Require `InteractionExtension::Bonemeal`. One callback per mod before native crop growth on vanilla blocks. Receives the live world, optional actor, position and state ID. Dispensers supply a null actor; the SDK also returns `None` if `moddedmc:entities` is not required. Return `true` to handle the application (skip vanilla growth, consume one bone meal except in creative, and keep vanilla feedback); return `false` to pass to the next callback or vanilla. The first handled result wins. SDK panics pass. Do not debit the item yourself. Native content blocks retain their own growth behavior. |
| | `on_pre_mine(reg, callback)`, `on_pre_attack(reg, callback)` | Appended. Require `InteractionExtension::PreActions` and the world and entities interfaces. Register one global observer of each kind per mod. Mining receives the live world, player, block position and state on a Java start-dig action before the held tool is checked or mining speed calculated. Attack receives the live world, player and target before the direct attack reads the held weapon and attributes; automatic spin and spear attacks are excluded. Both callbacks are synchronous, borrow their arguments only for the call, and may edit the player's inventory with the normal inventory APIs. They do not cancel the action or guarantee that it succeeds. |
| | `on_block_attack_start(reg, callback)` | Byte 312. Require `InteractionExtension::BlockAttackStart` and the world and entities interfaces. One global handler per mod, called for a Java start-dig action after reach, plugin and mining eligibility checks but before native block attack or destruction. Receives the borrowed world, player, target position and state, validated packet face (0–5), canonical saved main-hand stack NBT (empty bytes for an empty hand), and live sneaking flag. True handles the action and suppresses mining, tool damage and drops; the client block is resynced. False or an SDK panic passes to the next handler or normal mining. The first true wins. No automatic item consumption. |
| | `stack_count`, `stack_shrink` | Read or shrink the held stack. Empty stacks, including AIR with a positive raw count, report zero. |
| | `stack_data`, `set_stack_data` | Read or replace up to 128 KiB of mod bytes stored on the stack (`custom_data` key `moddedmc:data`). Empty removes them. Require `moddedmc:stack_data_capacity` v1 via `interaction::require_stack_data_capacity` when a port needs larger opaque bytes or saved NBT than older hosts supported. |
| | `cooldown(player, item, ticks)` | Vanilla `ItemCooldowns.addCooldown`. |
| | `on_use_block(reg, callback)` | The block use extension, appended to the table (`InteractionExtension::BlockUse`). One callback per mod for its content blocks: vanilla `useItemOn` with the held stack (empty for an empty hand), then, when it returns `USE_TRY_EMPTY_HAND` for the main hand, `useWithoutItem` with an empty stack. It gets the position, state, face, hit point, sneaking, creative, the hand and which of the two it is. |
| | `compare_hand_block(player, stack, expected, replacement, cell)` | Byte 264. Opt-in durable exact compare of the physical main/offhand and clicked custom block entity during `useItemOn`, including an empty hand. Requires both participants to change, complete saved stack/NBT preimages, matching state and incarnation, and a checkpointable cell. Rejects stale, malformed, nested, already committed or unavailable callbacks. A committed pending decision requires restart recovery. The host mirrors the committed hand and suppresses ordinary writeback; the mod owns item accounting and must not separately write either participant. Require `InteractionExtension::HandBlockTransaction`; SDK `UseBlock::compare_hand_block`. Legacy stack and entity writes remain live. |
| | `stack_write_journaled(world, player, stack, expected, replacement, archive)` | Byte 272. Opt-in durable exchange of a physical borrowed hand and a registered saved-data owner, including changes to saved stack components or count. Supports content block use with a physical hand and immediate or phased content item use. The host resolves the slot from the borrowed stack identity, compares both complete preimages, and requires both participants to change. It mirrors the committed hand and suppresses callback writeback. Rejects nested, stale, already committed or unsupported callbacks. Do not mutate the borrowed stack first or write the archive independently; caller owns item accounting. Require `InteractionExtension::HandArchiveTransaction`; SDK `Stack::write_journaled`. Legacy stack mutation is unchanged. |
| | `compare_hand_entity(player, stack, target, expected, replacement, payload)` | Byte 280. Opt-in durable exchange of the physical hand and clicked native actor payload or registered mod mob state during entity use. Requires exact preimages, changed replacements and a checkpointable root entity. Empty hand bytes are valid. Rejects stale, nested, repeated and unavailable calls; a committed pending decision requires restart recovery. The host mirrors the hand and consumes the interaction after commit. Mods own item accounting and must not separately write either participant. Require `InteractionExtension::HandEntityTransaction`; SDK `UseMob::compare_hand_entity`. Existing callbacks remain live unless this operation is called. |
| | `on_use_living(reg, callback)` | Byte 288. Require `InteractionExtension::LivingItemUse`. One callback per content item owner, before target interaction, including vanilla living entities. SDK mods call `content::require()` and `entities::require()` for the world and entity handles. Uses the `UseMob` context and borrowed hand stack; Success and Consume publish the exact physical hand, Fail cancels, and Pass continues without publishing stack changes. Mods must return Pass without other side effects. Use the entity type/tag APIs to filter targets and check the result of `Entity::discard` before awarding a capture; concurrent item-owner clicks on the same target are rejected. |
| | `on_pre_use_living(reg, callback)` | Byte 320. Require `InteractionExtension::PreLivingUse`. One opt-in callback per mod for reach-validated Java InteractAt actions on live living targets, including foreign and vanilla entities and empty hands. Uses the same borrowed `UseMob` context as item-owner use. Callbacks run in registration order before item and target owners; the first Success, Consume or Fail ends the click. Success and Consume publish the physical hand; Pass discards borrowed stack changes and continues ordinary interaction. Return Pass without other side effects. General interact and attack packets do not invoke this hook. |
| | `on_pre_use_ray(reg, callback)` | Byte 328. Require `InteractionExtension::PreUseRay`. Opt-in synchronous Java air/block use before native item and block effects, for any physical hand and item owner. The borrowed `PreUseRay` includes canonical saved stack NBT (empty bytes for empty hand), world, player, eye, clipped end, native block reach, optional authoritative block position and face (0–5), main-hand, sneaking and native may-build ability. A block packet must match the first outline hit within reach; spectators, dead players, protected hit blocks and border hits do not dispatch. True handles; false must have no side effects and continues normal use. Registration order, first true wins. Consumers must validate their own live targets, permissions at any changed positions and atomic pickup. Companion capability bit 16 enables one main-hand use on an empty-hand miss and gesture boundaries around native use packets. Each hand is offered at most once per marked gesture; after handling, later use packets in that gesture only resync client prediction. Unmarked packets are offered individually. |
| | `exchange_at_use_ray(world, player, target, state, main_hand, expected, output)` | Byte 400. Require `InteractionExtension::UseRayExchange`. In a pre-use ray handler, `PreUseRay::exchange` checks that a loaded target still has the expected state and admits player interaction. It gives the result and debits one from the exact physical hand outside creative. Survival overflow is journaled with the debit. A successful exchange swings the used hand. |
| | `settle_growth_at_use_ray(world, player, edit)` | Require `require_use_ray_growth()`. In a submitted `PreUseRay`, settle one matching physical hand and one exact loaded cell, with an optional native ground stack at the server's actual clipped hit. The source cell can guard the action without changing, so a successful no-drop roll still takes one Survival input. Creative retains it. Invalid or stale hits refuse without a debit, visual cue, or output. A committed action emits the stock plant-growth cue (1505). |
| | `on_player_will_destroy(reg, callback)` | Vanilla `Block.playerWillDestroy` for the mod's content blocks: called with the player, position, state and creative after the break is accepted, before drops and removal. Appended: require `InteractionExtension::PlayerWillDestroy`. |
| | `on_player_destroyed(reg, callback)` | Vanilla `Block.destroy` timing: after a successful player removal of the mod's content block, with its original state, player, position and creative flag. Not called for ordinary replacement or explosions. Appended: require `InteractionExtension::PlayerDestroyed`. |
| | `on_redstone(reg, signal, connects)` | Redstone output for the mod's content blocks. `connects(state, direction)` is vanilla `isSignalSource()` with NeoForge `canConnectRedstone(direction)` and decides where wire connects; `signal(world, pos, state, direction, direct)` is vanilla `getSignal`, or `getDirectSignal` when `direct`, called for every neighbour query as vanilla does, clamped to 15. Directions are vanilla's argument in order down, up, north, south, west, east. Block writes that change a state already notify neighbours, so wire and lamps update. Appended: require `InteractionExtension::Redstone`. |
| | `stack_read`, `stack_write` | The held stack as saved NBT, or replace it from saved NBT; empty clears it. |
| | `on_brewed_potion(reg, callback)` | Appended at byte offset 200 on 64-bit hosts. One observer per mod, called synchronously when a player takes a nonempty, non-glass-bottle stack from a brewing stand bottle slot, including shift-click and custom outputs. Callback receives borrowed world, player entity, item ID and saved stack NBT; it does not run when brewing completes or a hopper extracts. Require `InteractionExtension::BrewedPotion`. |
| | `on_pre_use_on_block(reg, callback)` | Appended at byte offset 208 on 64-bit hosts. One callback per mod for its content items, before the clicked block handles the interaction, including sneak-use. Uses the same borrowed context as `on_use_on_block`. PASS continues normal block/item dispatch; `USE_SKIP_BLOCK_USE` (5, Rust `UseResult::SkipBlockUse`) skips both clicked-block use paths and continues normal item use/placement with the same stack and hand. Other results retain their existing behavior. Older hosts treat the new code as PASS; other use callbacks also treat it as PASS. Require `InteractionExtension::PreBlockUse`. |
| | `compare_lodestone`, `stack_set_lodestone` | Setting a nonempty dimension assigns an untracked lodestone target while replacing stack mod data. An empty dimension **removes** the `minecraft:lodestone_tracker` component, restoring the stock compass spawn needle branch instead of retaining a present-but-empty tracker. The host resource pack uses `minecraft:has_component` to select the vanilla 26.3 spawn versus lodestone compass frame dispatcher; this is a stock-client model adaptation, not a graphical verification claim. |
| | `give(player, stack)` | Vanilla `Inventory.placeItemBackInInventory` for a saved stack: what doesn't fit drops at the player. Inside a block or item-use callback it first publishes the borrowed hand copies, then refreshes them from the live slots after insertion; read them again with `stack_read` afterwards. A committed hand transaction or stale selected slot rejects the offer. |
| `moddedmc:effects` v1 | `play_sound(world, position, sound, source, volume, pitch)` | Vanilla `Level.playSound(null, ...)` for players in range. Ids outside `minecraft:` play from the resource pack. `source` follows vanilla `SoundSource` order. |
| `moddedmc:effects` v1 | `play_block_break_sound(world, position, state, source, volume, pitch)` | Plays the material break sound of a captured runtime block state, including custom sound profiles, at the supplied coordinates. Returns false for an invalid request or an older table. |
| `moddedmc:effects` v1 | `play_block_hit_sound(world, position, state, source, volume, pitch)` | Plays the captured block state's native material hit sound, including custom sound profiles. Returns false for an invalid request or a host with the previous table prefix. |
| `moddedmc:effects` v1 | `held_item_animation(player, animation, main_hand)` | Sends a namespaced animation cue to the specified player after a successful held item action. The companion applies recognized cues to the indicated hand. Returns false for invalid requests or hosts with the previous table prefix. |
| | `particles(world, particle, position, spread, speed, count)` | Vanilla `ServerLevel.sendParticles` for a particle type without options. |
| | `play_entity_sound(world, entity, sound, source, volume, pitch)` | Send a sound bound to an entity to its Java trackers and to the entity itself if it is a Java player. The client follows the entity and stops playback when it is removed. Returns false if the emitter is missing or untracked. Appended: check `Effects::require_entity_sound()`. |
| | `particles_with_options(world, particle, position, spread, speed, count, options, viewer)` | Appended at byte offset 32 on 64-bit hosts. Typed `ParticleOptions` carries an item registry id for `minecraft:item`, a runtime block state for `minecraft:block` or `minecraft:falling_dust`, packed RGB and scale (clamped to 0.01–4) for `minecraft:dust`, packed ARGB for `minecraft:entity_effect`, or no data for simple particles. Viewer -1 broadcasts in the world; otherwise only that loaded player entity receives it. False for invalid options or viewer. SDK: `Effects::require_particle_options()` and `ParticleOption`; older hosts return false without reading beyond their table. |
| | `on_effect(reg, kind, callback)` | Append at byte offset 40 on 64-bit hosts. Stage one callback per registered mod mob kind. Before a pending effect is applied to a loaded mob, call `callback(world, mob, effect_id, duration, amplifier) -> bool` with the native registry identity, duration in ticks and zero-based amplifier. Vanilla and registered custom ids retain their exact namespace and path. On native versions that expose only the effect definition's label, custom dispatch requires one exact match in the host's native registration catalog; the host does not reconstruct IDs or dispatch ambiguous labels. False refuses the effect, including refreshes. Vanilla immunity still applies; the SDK treats a panic as allow. SDK: `Effects::require_effect_veto()` and `Effects::on_effect()` (one shared handler per mod). |
| | `boss_bar(world, player, id, title, progress, color, style, ttl)` / `remove_boss_bar(world, player, id)` | Append at offsets 48/56. Player is an entity id; id is namespaced; title is a JSON text component. Progress is finite and clamped to 0–1; color and style are vanilla ordinals. Upsert refreshes a tick lease and sends only changed fields. Removal, expiration and dimension change clear the bar. |
| | `tracked_boss_bar(world, source, id, default_title, progress, color, style, flags)` | Refresh once each source tick. The host sends the bar to native entity trackers and removes it when tracking ends or the two-tick lease expires. Use a separate namespaced key for each simultaneous bar. The native custom name component overrides the JSON default title. Flags follow the vanilla darken sky (1), dragon music (2), and fog (4) bits. Require `Effects::require_tracked_boss_bar`. |
| | `alternate_mob_sounds(reg, kind, name_contains, always, ambient_frequency, ambient, step)` | Append after the tracked boss bar slot. Extend an existing `mob_sounds` registration. A case-insensitive substring of the plain custom name, or `always`, selects the alternate ambient and step sounds. Otherwise each native ambient event has a one-in-frequency chance to select the alternate. Zero disables the chance. An empty alternate key is silent. |
| | `entity_explosion_keep(entity, position, power, damage_type)` | Native explosion in the live source entity world. Attributes the damage and knockback to that entity with the supplied damage type. Keeps blocks intact and starts no fires. |
| | `loop_music(world, player, key, volume, fade_in, fade_out, ttl)` / `stop_music(world, player, key)` | Append at offsets 64/72. Key is a namespaced sound event; volume and gain rates per tick are 0–1 (zero rate means instant). Refresh does not restart playback. Sends vanilla RECORDS sound and keyed stop packets; companion metadata supplies relative looping and gain ramps. Without the updated companion, playback is a vanilla one-shot. Leases expire or stop on dimension change. SDK: `Effects::require_encounter_display()` checks all four appended entries. |
| | `block_animation(world, pos, clip)` | Append at offset 80. Set a loaded block display's `moddedmc:rig_clip` custom data (empty restores the default). The overlay's companion rig descriptor selects the clip; new trackers receive the same metadata, and unload or replacement clears it. SDK: `Effects::require_block_animation()`. |
| | `start_entity_audio(world, entity, key, source, volume, pitch, duration, looping)` / `stop_entity_audio(world, entity, key)` | Append at offsets 88/96. Start or replace a positional sound for current trackers by emitter UUID and namespaced event key. Duration is positive ticks; volume is nonnegative, pitch positive, both finite. Companion metadata precedes a vanilla entity sound trigger; it follows the emitter, stops at expiry, removal or dimension change, and accepts a keyed stop. Looping repeats until stopped or expired. Loops attached to display entities play from the display's block center, ramp their gain over four ticks, and retune an existing playback when the same emitter and key are updated. Late trackers of loops and `SOUND_RECORDS` receive the remaining duration; one-shot records start from the beginning and expire at the original deadline. Other one-shot effects are not replayed. |
| | `set_entity_silent(world, entity, silent)` | Append at offset 104. Set the vanilla entity's silent flag without blocking explicit mod audio. SDK: `Effects::require_entity_audio()`. |
| | `active_effects(entity, out)` | Append at offset 112. Copy active effect registry names to a synchronous sink, with key 0 for beneficial, 1 for harmful, 2 for neutral. False for nonliving entities. |
| | `status_effect_in_tag(entity, effect, tag)` | Size-gated suffix. Check membership of a named status effect in the server's loaded `mob_effect` datapack tags, including nested tags and removals. |
| | `fall_distance(entity)` | Append at offset 120. Return the accumulated living-entity fall distance in blocks; NaN for nonliving entities. |
| | `entity_chatter(world, entity, key, name, sound, ttl)` | Append at offset 128. Send an overhead translation key, substitution name, optional sound id and tick lease to the entity's current trackers. Empty key or zero TTL clears it; mods refresh for new trackers. SDK: `Effects::require_active_effects()` checks all three entries. |
| | `add_effect_with_flags(entity, effect, duration, amplifier, ambient, show_particles, show_icon)` / `has_effect(entity, effect)` | Append at offsets 136/144; table size 152. Apply a vanilla effect with independent particle and icon flags, or query an active effect by registry id on a loaded living entity or player. The previous EntitiesV1 effect call still sets both visibility flags together. SDK: `Effects::require_effect_flags()`. |
| | `camera_impulse(world, entity, origin, radius, intensity, duration)` | Append at offset 152; table size 160. Transient companion camera translation for the source's tracking clients, scaled by proximity and client screen effect setting. |
| | `screen_shake(world, entity, radius, intensity, hold, decay)` | Append at offset 160; table size 168. Entity-bound camera tremor, held for the supplied ticks or decayed linearly per tick. Zero intensity clears the source. The host retains its current amount and remaining hold for late trackers; the companion accepts authoritative snapshots. |
| | `debug_overlay(world, player, payload)` | Append at offset 168. Optional bounded (64 KiB) JSON diagnostic messages to a single client on `moddedmc:debug_overlay`. |
| | `debug_allowed(player)`, `debug_ground_path(mob, sink)`, `debug_goals(mob, sink)` | Appended at offsets 176, 184 and 192. Check creative operator access, copy up to 512 remaining native navigation nodes plus target, index, reachability and recent opt-in search samples, and copy native goal registration keys, priorities, active state and control flags. |
| | `mob_experience_reward(mob)`, `experience_orb_value(orb)` | Appended at offsets 200 and 208; table size 216. Read the vanilla mob experience reward and live orb value after the spawn grace period. |
| | `arrow_lifecycle(reg, item, tick, before_impact)` | Append at offset 216; table size 224. Bind callbacks to a previously registered custom ammunition item. The tick callback receives the native arrow and its transient impacted flag, including embedded ticks; the impact callback receives the arrow and optional target before native hit side effects, and may discard the arrow by returning true. Handles are borrowed synchronously. SDK: `Effects::require_arrow_lifecycle()`. |
| | `player_afterimage(world, entity, profile, origin, destination)` | Append at offset 224. Broadcast a transient player echo trail to its trackers and self. Profile 0 captures six ticks of motion, profile 1 interpolates five fixed echoes along the segment. Both fade over eight ticks. |
| | `custom_explosion(source, position, power, destroy, immune_states, immune_count, protected, protected_count)` | Append at offset 232; table size 240. Native source-attributed explosion. Default block state IDs in the borrowed immune slice resist and survive the explosion; all other blocks have zero resistance. Listed entity IDs skip explosion damage but retain native knockback. The destroy flag chooses destroy or keep. This original operation never ignites blocks. |
| | `register_custom_effect(reg, id, category, color, modifiers, count, tick)` / `effect_instance(entity, id, out)` | Append at offsets 240/248; table size 256. Register a namespaced server-only effect during pre-world mod registration, with native effect stacking, amplifier-scaled attribute modifiers, duration, milk/removal and saved NBT. Category: 0 beneficial, 1 harmful, 2 neutral. Callback receives the active instance before decrement (duration -1 means infinite); false ends the effect. Existing add/remove/has and enumeration APIs accept registered ids; query works for vanilla and custom effects. No unknown vanilla registry ID is sent. On negotiated connections, the host projects custom player effects to the companion using the registered ID and current duration, amplifier and visibility flags; the companion resolves the standard translation and icon paths from the accepted resource pack. Normal colored particles and attribute updates continue through the existing native behavior. SDK: `Effects::require_custom_effects()`, `register_custom_effect`, `effect_instance`. |
| | `enable_full_hunger_food_use(reg, id)`, `natural_regeneration(entity)`, `set_food_exhaustion(entity, exhaustion)` | Appended after `block_explosion`. An effect registered by the current mod can opt its players into the native food-use check at full hunger, including on the companion. Read the player's natural-regeneration gamerule and set finite, nonnegative exhaustion without emitting an exhaustion event. SDK: `Effects::require_food_effects()`. |
| | `custom_effect_policy(reg, id, heal, cure_immune)`, `set_living_health(entity, health)` | Appended after `held_item_animation`. Stage one policy on a custom effect registered by the same mod. While active on any living entity (including players and vanilla mobs), a synchronous heal predicate may refuse ordinary healing, including regeneration, instant health and natural regeneration. Predicates must not mutate gameplay state. An opt-in cure immunity preserves that effect through consumable clear-all operations such as milk, including checkpointed use; explicit removal, expiration and death protection retain their ordinary semantics. The direct health write requires a living, non-dead entity and finite positive health, clamps to the native maximum, bypasses ordinary heal admission and synchronizes the player health packet. SDK: `Effects::require_custom_effect_policy()`. |
| | `emit_game_event(world, event, position, source)` | Append at offset 256; table size 264. Dispatch a vanilla game event through native listeners and plugin cancellation, with a loaded source entity ID in the same world or -1 for no source. False for unknown event, nonfinite position, invalid world or missing source. True means dispatch was requested, not that a listener accepted it. SDK: `Effects::require_game_events()`, `Effects::emit_game_event`, or `World::emit_game_event(event_id, pos, source)` using the same ABI field (no new table entries). The SDK position is `[f64; 3]` and source is `Option<i32>`. |
| | `mob_sounds(reg, kind, ambient, hurt, death, step)` | Append at offset 264; table size 272. During registration, replace the four native sounds of a mob staged by the same mod with namespaced vanilla or resource-pack sound keys. An empty key suppresses that sound; omitting registration leaves carrier behavior unchanged. Native timing and the entity's silent flag still apply, including after reload. SDK: `Effects::require_mob_sounds()`, `mob_sounds`. |
| | `mob_sound_profile(reg, kind, profile)` | Appended to `EffectsV1`. Nullable keys inherit native sound (or the ordinary hurt cue for `blocking_hurt`). An explicit empty key mutes that event. A finite nonnegative voice volume applies to replaced ambient, hurt and death cues. Step replacements keep native step volume. SDK: `Effects::require_mob_sound_profile()` and `MobSoundProfile`. |
| | `play_player_sound(player, position, sound, source, volume, pitch)` | Append at offset 272; table size 280. Queue a native positional sound packet only for the borrowed player, including resource-pack sound IDs. Reject invalid category, nonfinite position/volume/pitch or a nonplayer. SDK: `Effects::require_player_sound()` and `play_player_sound`. |
| | `mob_explosion(world, position, power, fire, source)` / `teams_allow_damage(world, owner, target)` | Append at offsets 280/288; table size 296. Run a native mob explosion using resistance, exposure, knockback, mob-griefing and drop-decay rules. Power must be finite and in [0,1453]; center must be loaded; source is a loaded entity ID or -1. Zero power emits the native event. Powers above 64 join a bounded per-world queue for ray tracing, entity effects, block changes and fire. A full queue rejects the request for retry. True means accepted, subject to native cancellation. The queued blast is loaded-world work and does not survive server restart. Team admission uses authoritative native scoreboard names and friendly-fire options; missing entities fail closed. SDK: `Effects::require_mob_explosion()`. |
| | `projectile_left_owner(world, owner, min, max)` / `projectile_can_hit(world, owner, target, left_owner)` | Append at offsets 296/304; size 312. The first checks a caller-expanded swept AABB against the native owner's vehicle and passenger tree; persist a true result. The second checks native projectile target eligibility and same-vehicle exclusion until clearance. Missing target fails closed; absent owner is allowed. SDK: `Effects::require_projectile_owner()`. |
| | `ignite_at(world, position, volume)` | Appended at offset 312. Light a dry fixture, place native fire in valid air, or replace dry replaceable floor vegetation above a solid top. Loaded-state compare-and-set, native ignite cancellation, sound and block game event; volume 0..4. SDK: `Effects::require_ignition()`. |
| | `absorb_experience_orb(orb, expected_value)` | Appended at offset 320; table size 328 on 64-bit hosts. Claim and discard a live orb of the exact positive value returned by `experience_orb_value`. Only one collector can succeed. Require `Effects::require_orb_absorption()`. |
| | `spawn_visual_lightning(world, position)` | Appended at offset 336; table size 344 on 64-bit hosts. Spawn a vanilla lightning entity with its visual-only flag set before admission. Native damage and ignition are suppressed; the native lightning tick still handles rod activation and copper cleaning. False for invalid coordinates, failed spawn or an older host. SDK: `Effects::spawn_visual_lightning`. |
| | `custom_particles(world, particle, position, spread, speed, count, radius)` | Appended at offset 344; table size 352 on 64-bit hosts. Forced companion-only particle delivery within radius (up to 512 blocks); count zero means one particle with velocity spread times speed; positive counts use Gaussian offsets and velocities (maximum 4096). Define the sprite list in `assets/<namespace>/particles/<name>.json` and rendering parameters in `assets/<namespace>/moddedmc/particles.json`. The optional `radial_quads` value (1 to 8) draws stationary opaque quads around the supplied velocity direction, anchored at the particle origin and using `start_size` and local light. The optional `upward_burst` object gives positive-count particles a uniform heading, a vertical direction fraction between `min_rise` and `max_rise`, and a speed between `min_speed` and `max_speed`. Its `lifetime_variation` adds a random number of ticks from zero to one less than that value. It also supplies RGB `color`, initial `alpha`, per-tick `friction` and fractional `shrink`. The renderer samples the initial size between `start_size` and `end_size` and uses `fade_out_fraction` for a smooth fade. An optional `travel` profile uses count-zero `spread` as a displacement of up to 32 blocks and `speed` as blocks per tick, capped at the profile's lifetime. It supplies a positive path `exponent` (up to 4), `alpha`, `twirl_radius` (up to one block) and an integer `twirls` (0 to 8). Travel holds its specified alpha for the whole path instead of using the generic fade fields. Other particle profiles keep the existing velocity semantics. SDK: `Effects::custom_particles`. |
| | `pvp_allowed(world)` / `can_harm_player(world, attacker, target)` | Appended at offsets 352/360; table size 368 on 64-bit hosts. Effective PvP requires both Pumpkin's server PvP configuration and the live 26.3 world `minecraft:pvp` gamerule. The player query also requires two loaded players in that world and uses the native scoreboard friendly-fire check. Both fail closed on invalid input or older hosts. These are permission queries, not damage or invulnerability checks. SDK: `Effects::require_pvp()`. The raw gamerule remains available through `Mobs::boolean_gamerule(world, "minecraft:pvp")`. |
| | `experience_orb_snapshot(orb, out)`, `debit_experience_orb(orb, expected, amount)` | Appended at offsets 368 and 376 on 64-bit hosts. Read and conditionally debit live orb XP without player pickup grace. Require `Effects::require_orb_debit()`. |
| | `item_stack_particles(world, stack, position, spread, speed, count, viewer)` | Appended at offset 384; table size 392 on 64-bit hosts. Emit `minecraft:item` from canonical named-root saved stack NBT (same format as `moddedmc:item_stacks`, bounded by `MAX_STACK_BYTES`). The host resolves the registered item and projects its complete stack into the Java 26.3 template codec, including native model identity and components. Empty, malformed or unknown stacks, non-finite inputs and invalid viewers return false. Viewer -1 broadcasts in the world; otherwise only the specified live player receives the packet. Ordinary client particle distance limits and count-zero directional semantics apply. SDK: `Effects::require_item_stack_particles()`, `Effects::item_stack_particles()`. Existing particle options are unchanged. |
| | `block_explosion(world, position, power, fire, damage_type)` | Appended at offset 392, table size 400 on 64-bit hosts. Request a source-less native block explosion at a loaded center. Uses block explosion drop decay, exposure, damage, knockback and native cancellation. Requires finite power in (0,64] and a registered damage type. SDK: `Effects::require_block_explosion()`, `Effects::block_explosion()`. |
| | `boat_acceleration(player, factor)` | Appended at offset 424, table size 432 on 64-bit hosts. Send a 16-client-tick version 1 acceleration lease to the live controller of a vanilla boat. Valid factors are 0.05 through 1. Registered mod actors, passengers, invalid factors and missing boats are rejected. Renew while a policy is active. The companion applies the factor in its local motion simulation. SDK: `Effects::require_boat_acceleration()` and `Effects::boat_acceleration()`. |
| | `mounted_view(player, action, pose)` | Appended at offset 432, table size 440 on 64-bit hosts. Send a viewer-only version 1 camera lease for the player's current mount while a server-advertised action is held. Mount-local offsets and clipped view direction are presentation only. See [the wire contract](COMPANION.md#held-mounted-view-version-1). Older hosts return false through the SDK. |
| `moddedmc:pack_recipe_reload` v1 | `register(reg, source_id, recipe_ids, count, snapshot, exclude)` | Restrict exclusions to these declared IDs in this package's own recipe files. On each actual datapack load, the Host captures one input of at most 256 KiB per exact source key before any package is parsed, then evaluates each participating package's exclusions against those same bytes. The selected archive view is immutable for that generation and covers both recipe evaluation and resource queries. Missing or malformed inputs retain the last intact filtered view; before any good input, only the declared recipe IDs are excluded. Legacy unpacked mod directories use the filter at boot. No item, tag, loot table or another package's resource is removed. |
| `moddedmc:resources` v1 | `list(directory, out)` | Vanilla `ResourceManager.listResources`: every file under `data/<namespace>/<directory>/` across mod data, the world's datapacks and Pumpkin's bundled packs, as sorted `namespace:directory/...` ids. Directory packs only. Vanilla cooking and stonecutting recipes, which Pumpkin compiles in, are listed and read under `recipe` as their vanilla JSON when no pack overrides them. |
| | `disable_structure_set(reg, id)` | Appended at byte 32, size 40. Register a startup exclusion from natural generation without changing structure registry IDs. Requires `Resources::require_structure_switch`. |
| | `disable_pack_item(reg, id)` | Appended at byte 48, size 56 on 64-bit hosts, after the published resource-stack extension. Register a startup exclusion from this mod's own packaged datapack. Filters direct recipe references and item tag members, omits recipes using newly emptied tags in the excluded item's namespace, and replaces disabled item loot entries with empty entries of equal weight, quality and conditions. Uses a separate derived pack; original package resources and other packs remain untouched. Require `Resources::require_pack_item_filter`. Register during pre-world content registration. |
| | `disable_pack_resource(reg, id)` | Byte 56. Exclude an exact file from this mod's own packaged datapack using `namespace:directory/path.json`. Other resource paths and other packs remain available. Require `Resources::require_pack_resource_filter`. Register before worlds load. |
| | `packaged_mod_present(id)` | Appended at byte 64, size 72 on 64-bit hosts. Reports an ID found in the discovered `.mmc` manifests before registration starts. Use this to select optional content independently of mod ordering. A hard dependency still belongs in the package manifest, where successful loading can be enforced. |
| | `parse_snbt_compound(source, out)` | Appended at byte 72, size 80 on 64-bit hosts. Decode one complete UTF-8 SNBT compound to binary NBT (32 KiB text, at most 32 levels of syntax checked before parsing). False for invalid input; no filesystem path or command authority. Use the normal merged resources view and check its generation separately. |
| | `read(id, out)` | The highest-priority pack's bytes for an id, at most 4 MiB. |
| | `generation()` | 0 before datapacks first load, then a new value after each load, `/reload` included. Calls read the disk, so cache parsed data and reparse when it changes. |
| | `read_stack(id, generation, out)` | Appended at byte 40, table size 48 on 64-bit. Every contributing file in the existing directory-pack resource view, lowest priority first. Sink keys `2*i` and `2*i+1` are the pack's loader ID (UTF-8, e.g. `file/override`, or `vanilla` for compiled recipes) and exact file bytes respectively. No JSON merge is performed. Limits: 256 entries, 1024 bytes per pack ID, 4 MiB per file and 16 MiB total including pack IDs. Missing/invalid IDs, pre-load/stale generations, I/O errors or exceeded limits return false without emitting a partial stack. The SDK provides `Resources::require_resource_stack()` and `Resources::read_stack(id, generation)`. Read the generation before collecting files, and recheck it before publishing a parsed multi-file cache. As with `read`, files are read from disk; edit then reload to invalidate caches. |
| `moddedmc:crafting` v1 | `match_recipe(world, width, height, grid, out)` | Match a row-major grid of saved stacks against the same recipes as the crafting table, including loaded datapacks. Empty slices are empty slots. Each side is 1 to 9. The sink receives the product as saved NBT at key 0, the recipe id when known at key 1, and the matching engine serializer id at key 2. The query leaves the grid untouched. Dynamic `minecraft:crafting_dye` retains its source ID and serializer, blends one or more dye-bearing slots with one target, and preserves the target component patch. Java recipe-book displays show a minimum two-slot example. |
| | `remainder(stack, out)` | The ingredient's default crafting remainder as saved NBT, such as the bucket from a milk bucket. Returns false when absent. |
| | `match_placement(world, width, height, grid, out)` | Appended positioned match against the same live recipe and result as `match_recipe`. Keys 0–2 have the same meaning, including synthetic identities for generated vanilla definitions. For each original row-major occupied slot `i`, key `3 + 2*i` repeats once per registered ingredient alternative in definition/tag order, and key `4 + 2*i` carries the effective saved stack remainder if present, including mod item remainders and recipe finishers. Shaped placement preserves offsets and the orientation accepted by the engine; shapeless placement follows the engine's ingredient assignment. Recipes without placement information use the exact occupied item. Empty cells emit neither key. False means invalid input or no match. This read-only query does not consume items. Use `Crafting::require_match_placement()` and `Crafting::match_placement()`; older hosts omit the field. |
| | `match_selected_placement(world, width, height, grid, id, serializer, result, out)` | Appended at offset 136, table size 144. Same positioned sink, but resolves the unique live enumerated definition matching all three identity fields (including exact canonical saved result bytes). Missing IDs, stale or nonmatching identities and duplicate matches return false without emitting fields. Re-evaluates the live recipe catalog and current grid without consumption or selection side effects. SDK: `Crafting::require_selected_placement()` and `Crafting::match_selected_placement(..., &RecipeMatch)`. The positioned sink can also emit optional key 256, the original built-in source ID of the exact matched vanilla definition. This never replaces key 1 or makes source IDs valid selection IDs. `Crafting::match_sourced_placement()` exposes it for catalog policy; older hosts, datapack recipes and ambiguous source rows report no built-in source. Never infer this value from the output. |
| | `discover_recipe(world, output_item, count, candidates, excluded_serializer_tag, excluded_id_suffix, out)` | Appended at offset 144, table size 152. Search live shaped and shapeless crafting definitions producing the registered output item, in engine order, using 1–9 saved-stack representatives. Each ingredient takes the first matching representative; all distinct supplied item types must be used. Equivalent duplicate representatives collapse; distinct component variants of the same item are ambiguous and fail. Counts are templates, not an inventory budget. Optional exclusion arguments (empty disables either filter) use the merged `recipe_serializer` datapack tag and source recipe ID path suffix respectively. The selected layout is rechecked by the live engine matcher, including blocked vanilla definitions, dynamic exclusions and recipe finishers. Keys 0–2 are the saved result, stable recipe identity and serializer; key 3 is three bytes (width, height, shaped flag 0/1); key `4+i` is the original saved candidate for row-major cell i, absent for empty cells. Shapeless order is packed into rows of at most three cells; shaped dimensions and holes remain exact. Each side is at most three. No matching recipe, invalid or ambiguous inputs, stale catalog, or unsupported host fails without emitting data. No inventory or menu mutation. SDK: `Crafting::require_discover_recipe()` and `Crafting::discover_recipe()`. |
| | `cooking_recipe(world, kind, input, out)`, `cooking_fuel(kind, input, out)` | Appended typed native cooking queries: kind 0 smelting, 1 smoking, 2 blasting. Recipe sink keys 0 saved result, 1 recipe ID, 2 little-endian u32 cook ticks, 3 little-endian f32 experience. Uses the same recipe manager as placed furnaces, including datapacks. Fuel uses the native effective cooking component with the fast-cooking duration for smoking/blasting; returns burn ticks and key 0 saved remainder if present. Neither query consumes items. Require with `Crafting::require_cooking()`. |
| | `cooking_experience_by_id(world, id, out)` | Appended read-only query for a saved, namespaced recipe ID in the live native cooking catalog. Writes the finite non-negative f32 experience rate, including zero, on success. A removed, non-cooking or unavailable recipe returns false and leaves the output untouched. Does not re-match an ingredient, spend a stack, or award XP. Mod-owned recipe serializers resolve their own IDs. SDK: `Crafting::require_cooking_experience_by_id()` and `Crafting::cooking_experience_by_id()`. |
| | `anvil(player, base, addition, rename, name, pay, ctx, callback)` | Native anvil result, level cost and consumed counts using a private trial inventory and the player's creative status. Empty addition means no second ingredient. When rename is false preserve the base name. With pay=false this only previews; with pay=true survival levels are debited only if the synchronous callback commits the exact inputs and output to the caller's record. Creative pays no levels. The callback must not change experience or wait on locks held by experience writers, and false must leave its record unchanged. Require with `Crafting::require_anvil()`. |
| | `enumerate_recipes(world, width, height, grid, limit, out)` | Appended to the original crafting table. Enumerate up to 64 actual matching vanilla and datapack recipes in normal engine order, without changing the default match. The sink emits triples at keys `index * 3` (saved result-stack NBT), `index * 3 + 1` (recipe ID when known), and `index * 3 + 2` (serializer ID). Pumpkin's generated vanilla crafting definitions contain no source IDs, so they use synthetic `moddedmc:generated_crafting/v2/<128-bit-definition-fingerprint>` identifiers, stable across table reordering rather than tied to a generated ordinal; these are **not** Mojang resource-location IDs. Previously stored `moddedmc:generated_crafting/<table-index>` choices are deliberately invalidated, not silently mapped to a different recipe. Real datapack recipe IDs are preserved. Return bits 0–13 contain emitted count; bit 15 (`0x8000`) means more matching recipes exist. Invalid grids/worlds return 0. Use `Crafting::enumerate_recipes` and check `Crafting::supports_player_selection()` before relying on the appended table. |
| | `current_choices(player, limit, out)` | Enumerates the player's current 3×3 crafting table or 2×2 inventory grid, using the same sink layout and limits. Bit 14 (`0x4000`) means a supported crafting screen was found, even when it has no matching recipes. No menu bit means the request cannot access a supported screen. The function does not choose or consume anything. |
| | `select_recipe(player, index)` | Pins the zero-based match index (0–63) to that player's active crafting result slot. An out-of-range, stale or nonmatching choice fails without granting items. The selected result, ingredient use and remainders remain coupled through the engine's ordinary take/shift-click code, and a real ingredient replacement or datapack catalog change revalidates the choice. The ordinal is menu-local. When result cycling is enabled, hosts with persistent player choice also save the stable recipe identity and revalidate it before using it in a new crafting menu. The host sends the updated slot while leaving the crafting screen open. This is a stock-client-compatible command surface, **not** proof of the original Polymorph graphical arrow UI or automation/crafter parity. |
| | `select_recipe_id(player, menu, recipe)` | Appended to v1. Pins a matching recipe by its full ID after a client recipe transfer. The active inventory, crafting table, Crafter, smithing table, furnace, blast furnace or smoker must have the supplied container ID. The host checks the live inputs and machine identity. Stale menus, mismatched recipes and spectator requests fail without moving items. The ordinary station transaction consumes the inputs and produces the result. Earlier hosts support only inventory and crafting table transfers. |
| | `enable_result_cycle()` | Explicitly opt in to right-click result-slot cycling for ordinary stock Java clients on the current 2×2/3×3 crafting menu. Right-click with an empty cursor rotates through genuine matching results **without taking ingredients**, synchronizing the full menu revision to counter client-side pickup prediction. Left-click and shift-click still craft. On hosts with persistent player choice, opting in also enables stable recipe preferences shared between the two menus and saved with the player. This is a practical vanilla UI, not a claim of original mod overlay parity. |
| | `current_machine_choices(player, limit, out)` | Append-only capability using the exact same bounded sink/flag format as `current_choices`. Requires a non-spectator player with a genuine placed vanilla Crafter menu open; enumerates recipes against a frozen snapshot of that machine's current nine slots without consumption. Older hosts omit this appended field and the SDK returns `None`. |
| | `select_machine_recipe(player, index)` | Append-only machine-local selection for the genuine placed Crafter currently opened by the player. The host checks live block-entity incarnation, exact open menu, ingredient snapshot and recipe catalog revision, persists the selected definition identity on the machine, and updates the stock Crafter's read-only result preview. No synthetic item grants. Stale or invalid choices fail. This is not a durable ingredient/output transaction or visual parity proof; ordinary vanilla Crafter behavior remains the default without Polymorph. |
| | `finish_recipe(reg, recipe, finish)` | Appended. During registration, finish one of this mod's own datapack crafting recipes after it matches, like a Java recipe overriding `assemble` and `getRemainingItems`. The recipe namespace must be the mod id, and each id takes one finisher. On every match in a crafting table or the inventory grid, the callback gets the recipe id, the row-major grid as saved stacks (empty slices are empty slots) and the default result. It writes the result at key 0 and the remainder for grid slot `i` at key `1 + i`. An explicit slot remainder takes precedence over the ingredient's default; omitted slots retain their usual item remainder. Dynamic smithing transforms also invoke the finisher with template, base and addition in that order; any nonempty remainder rejects the smithing result. Returning false hides the result. Use `Crafting::finish_recipes`. |
| | `finish_packaged_recipe(reg, recipe, finish)` | Appended at byte 152. Uses the same finisher contract for an exact non-vanilla recipe file shipped in this mod's embedded datapack, including when its namespace differs from the mod ID. Missing files, invalid resource IDs and duplicate finishers fail registration. Use `Crafting::require_packaged_finishers` and `Crafting::finish_packaged_recipes`. |
| | `register_native_serializer(reg, serializer, required_item, match)` | Appended at byte 168. Bind an owned, non-vanilla serializer to active datapack recipes naming it as their type. Other namespaces require an owned, staged item in that namespace as the required ingredient. A required item skips the callback for grids without it. The pure synchronous callback sees the recipe and serializer IDs, width, height and every saved input stack in row order. Return false for a non-match, or write a nonempty result at key 0 and optional nonempty replacements for native remainders at keys 1 plus the original slot. The ordinary player, crafter and SDK matching paths share the result and remainder handling. These recipes have no recipe-book display or fixed placement alternatives. Use `Crafting::require_native_serializers` and `Crafting::register_native_serializers`. |
| | `register_native_serializer_exact(reg, serializer, required_item, match)` | Appended at byte 184, size 192 on 64-bit hosts. Uses the same registration, grid and sink contract. The callback supplies all nonempty remainders; omitted slots consume the ingredient without producing a remainder. Use `Crafting::require_native_exact_remainders` and `Crafting::register_native_serializers_exact`. |
| | `register_fallback_serializer(reg, serializer, required_item, match)` | Appended at byte 208. Uses the native serializer contract but returns a result only when no regular crafting recipe matches. Hosts exposing this field also emit fixed crafting outputs in the recipe catalog. Require `Crafting::require_fallback_serializer()`. The Rust SDK offers `register_fallback_serializer` for one serializer or `register_fallback_serializers` for a list of serializer IDs and optional required items sharing one pure dispatcher. Dispatch on `NativeRecipe::serializer` and, if necessary, its recipe ID. The plural SDK method uses the same existing ABI field for each registration. |
| | `register_paid_recipe(reg, recipe, owned_item, archive_key, preview, plan)` | Optional append-only native crafting settlement. A real 2x2 or 3x3 player result slot may show a pure preview; machines and generic recipe matching never receive that result. A physical anchor owned by this module selects its route, and the archive handle must have been registered by the same module. A real current result click supplies exact grid, actor and archive preimages to the pure plan. The host owns the ingredient debits and commits the actual result, each exact remainder, and the complete archive together. Shift repeats against the previous accepted image while the same result item can reserve another distinct main-inventory slot in native reverse order; unresolved claims never merge. The accepted prefix shares that same durable commit, and no later refused step spends anything. An absent route, stale menu, conflicting cursor or initially full destination pays nothing. Use `Crafting::require_paid_recipe` and `Crafting::register_paid_recipes`. |
| | `register_matched_paid_recipe(reg, recipe, owned_item, output, archive_key, preview, plan)` | Opt-in paid override for exact ordinary packaged shaped or shapeless matching after the engine has checked its actual tags, ingredients, exclusions and singleton output in a native player grid. Older engines with this extension only service shaped matches. The preview can preserve the ordinary finisher, refuse the match, or mark the exact result as payable. Machines receive no override. A single real click or Shift take must still see the same paid native result and complete grid and settle output, ingredients and the owner archive together. The matched route admits no implicitly returned native ingredients. Use `Crafting::require_matched_paid_recipe` and `Crafting::register_matched_paid_recipes`. |
| | `stonecutting_results(world, input, limit, out)` | Appended. The stonecutter's results for one saved input stack, built-in and datapack recipes in the engine's order, as saved stacks keyed by index. Returns how many were emitted, at most `limit`. Older hosts omit the field and `Crafting::stonecutting_results` returns `None`. |
| | `smithing_result(world, template, base, addition, out)` | Appended. The smithing table's result for three saved stacks: a transform recipe, else a trim the base does not already have. Writes the saved result at key 0; false when nothing applies. Uses the engine's own smithing table logic. |
| `moddedmc:tags` v1 | `values(registry, tag, out)` | A tag's entry ids by string, so content blocks and items count: Pumpkin's generated vanilla entries plus every loaded pack's, nested tags flattened, sorted. A pack's `replace` drops lower packs' and the generated vanilla entries, as in vanilla. The `block_entity_type` (or `minecraft:block_entity_type`) registry resolves loaded datapack tags for vanilla and mod type ids, including reverse memberships. |
| | `smithing_ingredient(world, role, stack)` | Appended at byte 128 (table size 136 on 64-bit hosts). Read-only predicate for role 0 (template), 1 (base), or 2 (addition), using the smithing table's native slot predicates over built-in and currently loaded datapack recipes. Returns false for invalid or empty stacks, unknown roles or unavailable worlds. SDK: `Crafting::smithing_ingredient` with `SmithingRole`; older hosts return false. Acceptance in one role does not imply the three inputs form a valid recipe; use `smithing_result` for assembly. |
| | `smithing_menu_ingredient(role, stack)` | Appended at byte 160 (table size 168 on 64-bit hosts). Applies the same current server recipe predicate from a context-only menu filter. Returns false before the server is available, on older hosts, and for invalid roles or stacks. |
| `moddedmc:tags` v1 | `values(registry, tag, out)` | A tag's entry ids by string, so content blocks and items count: Pumpkin's generated vanilla entries plus every loaded pack's, nested tags flattened, sorted. A pack's `replace` drops lower packs' and the generated vanilla entries, as in vanilla. |
| | `contains(registry, tag, id)` | Whether the id is in the tag. Cache results per `moddedmc:resources` generation. |
| | `memberships(registry, id, out)` | The sorted tags that contain an entry, using the same pack merge as `values`. An unknown registry or an older host without the appended field returns `None` through the SDK. |
| `moddedmc:containers` v1 | `slots(world, position, face)` | NeoForge `Capabilities.ItemHandler.BLOCK` for the vanilla container at a position (what a hopper sees, the composter included), as `InvWrapper` or, for a sided container, `SidedInvWrapper` for that face. `NO_FACE` is the null side. -1 when there is none. |
| `moddedmc:containers` v1 permission extension | `player_may_access(world, player, position)` | Read-only check for a live player in the same world, loaded block, native interaction reach, world border, spawn protection and registered block permission callbacks. The caller must separately discover a suitable container and recheck before deferred use. Older hosts fail closed. |
| `moddedmc:containers` v1 discovery extension | `has_handler(world, position, face)` | Route a held-item or key interaction to the next world tick. Detect a loaded native inventory or registered content input, output or paged view without calling the provider. Returns false on invalid faces, unloaded cells and older hosts. This does not authorize the action or guarantee a slot. Recheck access and resolve `at` on the serial tick before moving items. |
| `moddedmc:container_transfer` v1 | `transfer(world, source, source_face, source_slot, expected, destination, destination_face, destination_slot, amount)` | Live exact-preimage transfer between supported vanilla inventories. The complete saved item, count and components must still match the source. Resolve double chests to physical slots, enforce sided slot rules and stack limits, and return the actual moved count (zero for stale, malformed, unsupported or contended participants). Use `containers::require_transfers()` in `Mod::start` to reject older hosts. No cross-file crash durability; no mod-owned block entity or player participant in this version. |
| `moddedmc:container_transfer` v2 | `transfer(world, source, source_face, source_slot, expected, destination, destination_face, destination_slot, destination_expected, amount)` | Exact positive count, with both saved stack preimages (empty bytes for an empty destination). Journal the complete before/after images of distinct loaded physical inventories, or one image for two slots in the same inventory. Resolve ordinary and trapped double chests to their physical halves. Supports stable chest, barrel, shulker, dispenser and dropper records without unresolved loot or external custom data; ticking inventories fail closed. False means no decision was committed. Require `containers::require_journaled_transfers()`. |
| `moddedmc:mixed_item_transfer` v1 | `compare(world, position, face, slot, expected_state, expected, moved, insert, entities, count)` | Exact durable slot transfer with 1–8 loaded content entity participants in the same world. The addressed block state and full logical slot stack must match (empty bytes for an empty slot); `moved` is the exact nonempty saved stack to insert or extract. Choose a smaller amount explicitly when only part fits. The host resolves right-before-left double chest slots, enforces native sided slot rules and capacity, and journals the physical inventory image with the content edits. Initially supports loaded chests, trapped chests, barrels, shulker boxes, droppers and dispensers without deferred loot or plugin data. Ticking and virtual inventories are not admitted by this slice. Reject stale, unavailable, unsupported or insufficient-capacity requests before commitment. The caller accounts for the moved stack in opaque entity replacements and must not debit or credit separately. Once committed, interrupted settlement requires recovery. Require `containers::require_mixed_item_transfer()`; legacy interfaces are unchanged. |
| `moddedmc:mixed_item_transfer` v2 | Same complete v1 layout and arguments | Require `containers::require_ticking_mixed_item_transfer()`. Also admits loaded hoppers, furnaces, blast furnaces and smokers. The host fences the parallel block-entity tick, captures the complete native save image under the inventory lock and persists it with the same content edits. Native sided rules still apply. Existing cook and burn state and recipe XP survive the edit. Changing the furnace input identity resets cooking progress and recalculates the total as in a native slot update. Filling an empty hopper starts its normal transfer cooldown and preserves a longer custom cooldown. Recovery installs the recorded image without rerunning native hooks. Other ticking and virtual inventories remain outside the advertised set. |
| `moddedmc:mixed_item_transfer` v3 | Same complete v2 layout and arguments | Require `containers::require_crafter_mixed_item_transfer()`. Also admits a loaded Crafter. A transfer takes the tick and crafting guards, checks the exact slot and the Crafter's disabled slots and placement rules, then journals the machine and the content changes together. The selected recipe, disabled slots, trigger and remaining crafting ticks survive recovery. A busy machine rejects the transfer without moving items. Crafting and redstone still run in the native tick. |
| `moddedmc:mixed_item_transfer` v4 | Complete v3 prefix and optional adjacent vehicle lookup, simulation and settlement | `containers::require_adjacent_item_transfer()` exposes a scoped alternative for the serial content tick of the same world. A loaded sided block handler, even full or empty, takes precedence. Lookup selects one intersecting vanilla chest/hopper minecart or chest boat/raft with an ordinary loaded inventory. Passengers, private/deferred loot, registered actors, players and arbitrary living inventories are not admitted. Settlement revalidates the selected UUID, cell, face and full native slot; a content participant must be on that face. The existing native root and content cell checkpoints share one decision; callers cannot debit or credit separately. Older hosts retain block-only interactions. |
| `moddedmc:mixed_item_transfer` v5 | One adjacent vehicle slot and an existing owned archive | Use `containers::require_adjacent_archive_transfer()` with the vehicle selection from v4. Only the owning mod's serial world tick can change its existing archive. All supplied content cells must remain loaded, owned and unchanged (at least one on the selected face). The block handler still takes precedence. The exact sided vehicle preimage and archive payment settle together; refusal does not fall back to another vehicle or separately debit a source. |
| `moddedmc:mixed_item_transfer` v6 | Complete v5 prefix and one adjacent vehicle debit with an unchanged archive witness | `containers::require_adjacent_archive_debit()` uses the existing v4 vehicle selection and v5 owned serial tick, physical adjacency and unchanged live member checks. It separately compares the exact current and durable owning archive under the same native debit decision. The witnessed archive is never rewritten; only the selected exact native slot is debited. A blocking owned or native provider, busy vehicle, mismatched slot or stale archive refuses without a second route. |
| `moddedmc:mixed_fluid_transfer` v1 | `compare(world, position, face, expected_state, incarnation, expected_entity, fluid, components, amount, insert, entities, count)` | Exact durable millibucket transfer with digital participants. Cauldron fills/drains and source drains require zero incarnation, empty entity image and empty components; the entire requested quantity must be representable. Source fills requiring unreplayable fluid placement callbacks reject. Registered content tanks require a complete exact provider entity snapshot and an owner-published pure `<package ID>:fluid_transfer_plan` v1 table. It receives state, side, expected NBT, exact fluid ID/components, quantity and direction, and emits a complete replacement NBT at key zero or rejects. No mutation or host calls in the planner. The provider and 1–7 digital entities settle together; plain cells allow 1–8 digital entities. No-op and stale edits, unregistered planners, unsupported resources or partial acceptance reject. Require `fluid_world::require_mixed_transfer()`. Existing live fluid handlers are unchanged. |
| `moddedmc:container_archive_insert` v1 | `insert(world, destination, face, slot, expected, offered, archive)` | Opt-in durable insertion of the entire nonempty saved stack into an exact slot preimage (empty bytes mean an empty slot), paired with the registered archive's expected/replacement bytes. The caller accounts for the debit in the opaque archive. The host flushes the native block entity preimage, journals both participants, and settles before returning true. Supported participants are loaded chests, trapped chests, barrels, shulker boxes, dispensers and droppers without deferred loot or external block entity data. A logical double-chest slot resolves to one physical half. Unsupported, stale, contended or insufficient capacity returns false before settlement. Require `containers::require_archive_insert()`. |
| `moddedmc:container_archive_insert` v2 | `checkpointable`, `extract` | Query whether a logical slot is backed by a supported checkpoint participant, then settle an exact slot debit and the caller's archive credit on the serial world tick. Support is advisory and the host revalidates the endpoint, complete native stack and archive preimages under the transaction. The caller checks permissions and accounts for items. A pending committed decision recovers on restart. Require `containers::require_archive_slot_transfer()`. |
| `moddedmc:container_archive_insert` v3 | Same complete v2 layout and arguments | Require `containers::require_ticking_archive_slot_transfer()`. Exact slot transfers also use native inventory checkpoints for loaded hoppers, furnaces, blast furnaces and smokers. The tick fence and full native before/after images retain cooldowns, cooking and burn state, and recipe XP. Slot admission remains sided. Archive and native images settle together before the live slot changes. |
| `moddedmc:container_archive_stacked_insert` v1 | `insert_stacked(world, destination, face, offered, archive)` | Opt-in durable all-or-nothing insertion into matching stacks then empty slots. The caller's registered archive replacement must debit the entire offered stack; do not save it separately. The host plans under the inventory lock, flushes the complete native block entity preimage, journals the archive and all touched slots together and settles before returning true. Restart replays pending decisions. Supported loaded single chests, trapped chests, barrels, shulker boxes, dispensers and droppers without deferred loot or external block entity data; unsupported, stale, contended or insufficient space returns false. Double chests, ticking inventories and virtual callbacks are excluded. Require `containers::require_archive_stacked_insert()`. Existing container operations retain their behavior. |
| `moddedmc:player_item_transaction` v1 | `compare(world, player, slots, count, entity)` | All-or-nothing exact saved-stack replacement of 1–37 distinct physical player slots (0–35 and offhand 40), with an optional single custom block entity guarded by position, state, incarnation and complete NBT. Empty stack bytes denote an empty slot. Invalid/stale inputs, invalid slot, overstacked replacement, unavailable entity or contended player locks return false with no committed mutation. With a block participant, the host journals the complete player and cell images together, requiring persistent storage and a checkpointable cell; an interrupted committed decision requires restart recovery. Slot-only calls remain live and older hosts provide only live atomicity. Use `player_transactions::require()` in `Mod::start`. The mod owns item accounting inside its opaque entity NBT. |
| `moddedmc:player_item_transaction` v1 appended | `compare_equipped(world, player, slots, count, entity)` | Same transaction and durability rules, with up to 41 distinct physical slots including armor 36–39. Changed nonempty armor replacements must fit the native equipment slot and have count one. Require the appended function with `Transactions::require_equipment()`; legacy compare remains available on the old prefix. |
| `moddedmc:player_item_transaction` v1 appended | `compare_archive(world, player, slots, count, archive)` | Durable exact compare of 1–37 main/offhand slots and a registered saved-data archive's old/new bytes, using the archive transfer journal. Require `Transactions::require_archive_compare()`. Slot-only compare functions retain their live behavior. |
| `moddedmc:player_item_transaction` v1 appended | `compare_item_use(world, player, slots, count)` | Live compare at offset 32. During one staged item-use callback, atomically validate and replace up to 37 distinct main/offhand slots. At least one edit must change a borrowed hand, which is mirrored to prevent later callback writeback. Stale inventory, selection or staged hands fail without committing. Require `Transactions::require_item_use()`. |
| `moddedmc:player_item_transaction` v1 appended | `compare_block_drop(world, player, slot, entity, drop)` | Journal one exact main/offhand slot edit, one exact custom block entity replacement at the same state and a single output stack at the player. The caller accounts for the output, and the host uses the durable publication queue to recover the same entity UUID. The exact slot, staged hand, full block NBT and output stack must validate before committing. Require `Transactions::require_block_drop()`. |
| Rust SDK | `Transactions::exchange_held` | Consume one held item with an optional block entity edit. Supply the exact hand before use, the remaining input and the product. Empty bytes mean no stack. An exhausted hand receives the product. For stacked inputs, a caller-supplied merge checks item, components and capacity, then the SDK tries a free inventory slot and finally a journaled drop. Overflow without a block edit fails. Handle Creative use separately. |
| `moddedmc:equipped_archive_transaction` v1 | `compare(world, player, edit)` | Durable exact-preimage exchange between a registered saved-data archive and 1–41 distinct player slots, including armor and offhand. Uses `ArchiveItemEdit` with an optional selected-slot guard; selection changes, cursor edits and dropped-item edits are not supported. The archive replacement and complete player image share one journal decision, and recovery finishes an interrupted decision exactly once. Changed armor must satisfy the native equipment rules. A supported staged hand must match its expected stack and is mirrored after commit. Reject invalid or stale inputs, contention and unsupported callbacks before committing; a pending committed decision requires recovery. The caller owns item accounting in the opaque archive and must not separately write the replacement. Use the SDK's equipped archive transaction extension; the existing live compare operations are unchanged. |
| | `compare_item_use(world, player, edit)` | Appended at byte 16. Opt in during a legacy content item-use or phased start/finish/release callback. The staged hand copies must match the live inventory, and at least one changed slot must be a borrowed hand (either hand in a phased callback). The same archive and player journal commits both owners; committed hands are mirrored and ordinary callback writeback is suppressed. Only one decision per callback; do not mutate the borrowed stacks before the compare or write the archive separately. A committed decision consumes the callback even if it returns pass. Selection changes, cursor edits, dropped items and nested callbacks are unsupported. Require `EquippedArchiveTransactions::require_item_use()`; older hosts keep the original compare prefix. Direct legacy stack writes and independent mod inventory writes remain live-only. |
| `moddedmc:atomic_give` v1 | `give(world, player, stack)` | Insert an entire nonempty saved stack into a live player's inventory, or return false without changing any slots or dropping overflow, regardless of game mode. Merge matching item and components in selected-slot, offhand, then main-slot order, then fill empty main slots up to native limits. Reject contention, invalid input, wrong world and staged held-stack callbacks. Use `player_transactions::require_atomic_give()`. The caller must handle source debit separately; this is not a cross-file durable transfer. |
| `moddedmc:atomic_give` v2 | `give_archive(world, player, stack, archive)` | Append to the complete v1 prefix. Use a registered saved-data key and exact present, nonempty owner preimage plus a different replacement (empty is a present value). The host computes the same all-or-nothing insertion as v1, and commits the archive debit and complete player pre/post images through the existing durable transfer journal. The caller accounts for the stack in its opaque owner format and must not perform a second debit. |
| | `give_actor(world, player, stack, actor, uuid, payload)` | Same insertion with a native actor's exact UUID and nonempty opaque payload preimage plus a different replacement. The actor must persist the debit in that replacement; the host journals its entity record and the player image together. The caller must not separately remove the same item or overwrite the committed payload. Both v2 calls reject missing/nonpersistent owners, stale preimages, unavailable participants, staged hand or external menu checkpoints and insufficient capacity before committing. Once the durable decision is recorded, an incomplete apply requires restart recovery rather than returning false. Require v2 with `player_transactions::require_durable_give()`; v1 remains live-only for compatibility. |
| `moddedmc:atomic_give` v3 | `give_archive_or_drop(world, player, stack, archive)` | Appended after the complete v2 prefix. Compare and debit the exact archive owner as in v2, insert what fits using the same slot order, and record the remainder as deferred native item publications at the player in the same journal decision. A completely full inventory is allowed. The remainder must fit one native stack (the journal reserves one publication); publication requires the save-wide UUID absence check and no cancellable entity/item spawn handlers. |
| | `give_actor_or_drop(world, player, stack, actor, uuid, payload)` | Same operation using the exact native actor payload. The host retires the durable source and player images before making overflow eligible for the existing durable entity publisher; recovery preserves the same UUIDs and counts. False means no transfer committed; after a committed decision a failed apply requires recovery. The caller must account for the entire stack in its opaque source replacement and must not debit or drop it separately. Require v3 via `player_transactions::require_durable_overflow_give()`; v1, v2 and interaction give retain their existing behavior. |
| `moddedmc:atomic_give` v4 | `give_block_or_drop(world, player, stack, block)` | Appends to v3. Debit a loaded custom block entity using its exact position, state, incarnation and complete saved NBT, keeping its state and identity unchanged. Insert what fits and queue any remainder at the player in the same durable journal decision. Reject stale, unloaded, malformed, unchanged or uncheckpointable cells and invalid or cross-world players before commit. The caller accounts for the complete stack in the replacement NBT; do not separately debit or spawn it. Require `player_transactions::require_durable_block_overflow_give()` and use `give_block` with a `BlockEntityEdit`. The v3 overflow constraints and recovery semantics apply. |
| `moddedmc:native_entities` v1 appended | `set_data_journaled(world, actor, uuid, payload, archive)` | Exchange items in either direction between the exact opaque payload of a persistent native actor and a registered saved-data archive. Both replacements must differ from their exact preimages; an empty payload is valid and absent archive preimages are distinct from present empty bytes. The caller plans conservation in both opaque formats and must durably persist the archive preimage first. The host checks the actor UUID, world, complete entity record and payload, journals the archive and entity images together, and fails stop on a committed decision requiring recovery. False means no transfer committed. Require `Actors::require_journaled_data()`; never repeat the debit or separately overwrite either committed image. Legacy `set_data` remains live-only. |
| `moddedmc:container_conversion` v1 | `register(reg, callback)` | One synchronous callback per mod, registered before a world is loaded, proposing `Pass`, `Defer` or a destination block-state ID and complete named-root Java NBT. For replacement, the callback emits one named-root NBT value with the destination state ID as its sink key. Callbacks are consulted in mod load order, and the first non-pass decision stops the search. The host visits eligible loaded vanilla deferred-loot containers; proposals run without world/inventory locks and are not themselves writes. It validates NBT (at most 2 MiB), ownership of the registered destination state and unchanged source loot table, seed and lock NBT. A change commits only at the active-chunk migration boundary after loaded-neighborhood/post-processing checks and a source state/entity compare, and pending data plus the replacement entity are saved together with the state. `Defer` retains vanilla unopened loot and queues a later attempt. The original prefix supports untouched single vanilla chests. The appended `extended_families()` capability adds untouched single trapped/copper chests, barrels and shulker boxes with deferred `LootTable`, and no nonempty `Items`. Proposals for a locked source must preserve both `Lock` and `lock` exactly. Exposed inventories and double chests are ineligible; the SDK retains support for the original table prefix. This is not a cross-file crash-atomicity guarantee. |
| `moddedmc:container_conversion` v1 | `convert_populated(world, owner, bounds, callback)` | Explicit no-drop conversion of a populated single chest, barrel or shulker in loaded chunks. Optional corners select an inclusive area. A live inventory reference, active screen, changed source image, deferred table, protected cell or custom plugin data prevents replacement. The callback receives the exact saved stack list including slot indices and may return custom metadata for a destination owned by that provider. |
| `moddedmc:container_conversion` v1 | `queue_populated(world, owner, bounds, callback)` | Queue the same conversion over loaded and generated chunks. The host permits one job at a time and holds at most one temporary chunk ticket. The source and destination still pass the live inventory fence. The callback may run asynchronously until shutdown and must be valid for the lifetime of the loaded mod. |
| | `register_ignoring_world_border(reg, callback)` | Appended at byte 24 (32 bytes total on 64-bit hosts). Registers the same proposal callback with the same source and destination fences. The winning mod's proposal may commit outside the world border. All chunks in the 5-by-5 neighborhood must already be loaded regardless of the border, and all other readiness and compare checks apply. Use either registration function once per mod. |
| | `queue_loaded(world, center, radius)` | Byte 32, size 40 on 64-bit. Requeue loaded ticking chunks for normal deferred conversion. Radius zero selects the given chunk and -1 selects the dimension. Returns the queued chunk count or -1. |
| | `stack`, `slot_limit` | `getStackInSlot` as saved NBT, `getSlotLimit` (brewing stand bottles 1). |
| | `insert(..., slot, stack, simulate, out)`, `insert_stacked(..., stack, simulate, out)` | `insertItem` and `ItemHandlerHelper.insertItemStacked`; the remainder goes to `out`. Includes NeoForge's one-bucket furnace fuel limit and `VanillaHopperItemHandler`'s cooldown when filling an empty hopper. |
| | `extract(..., slot, amount, simulate, out)` | `extractItem`, honouring `canTakeItemThroughFace` for a side. During another mod's serial content tick, registered content output callbacks also appear as logical one-item slots and an input callback adds one virtual ingress slot. Offers and extraction accept at most one item per invocation, including simulation; peeks return one item rather than full slot contents. The null face maps to down for these content callbacks. Same-owner and nested cross-mod callback dispatch is rejected to avoid reentrant mod locks. |
| | `furnace_heat(world, position, boost, min_lit, out)` | Read (zero boost and min_lit) or synchronously advance a loaded vanilla furnace, smoker or blast furnace. Mutations outside the world's serial content tick callback return false. Returns kind (1/2/3), cooking progress, total, remaining lit time and lit duration. With positive total, advance at most to total minus one, never reduce existing progress, raise remaining lit time and duration if below min_lit, update the lit block state and mark the entity dirty. `reached_end` is true only if this operation advances to total minus one. Never completes a recipe or loads chunks. Require the appended field with `Containers::require_furnace_heat`. |
| | `page(world, position, face, start, max, out)` | Appended at byte 64. Read up to 256 logical slots starting at `start` (larger requests are clamped), emitting only occupied slots as complete saved stack NBT keyed by logical slot ID. Returns the next index, clamped to the current slot count, or -1 for an unavailable container. Zero max makes no progress. Use `slots` for the current count and `slot_limit` for each slot's limit; pages are live reads, not a snapshot across calls. A page never extracts items. Require `Containers::require_pages()`. Legacy content outputs expose their existing one-item peeks. |
| | `open_chest_for(world, position, ticks)` | Appended at byte 72. Add temporary native viewers to a loaded chest or trapped chest (both halves of a valid double chest) for 1–200 game ticks without opening a menu or extracting items. Overlapping leases extend the same physical viewers until the longest remaining duration expires. Native viewer tracking supplies animation, sound and trapped-chest signal changes. Returns false for unavailable or unsupported blocks, invalid durations or a full lease table. Optional SDK method returns false on older hosts. |
| `moddedmc:item_input` v1 | `add(reg, block, receive)` | Register an item input for a content block staged by the same mod. Hoppers and droppers offer one item as saved stack NBT with the current block state and the receiving face. Return 1 to accept or 0 to keep the item in the sender. A simulation must leave the receiver unchanged. |
| | `add_output(reg, block, slots, take)` | Appended at byte 16; table size 24 on 64-bit hosts. Register 1–256 logical slots of a staged content block for hopper extraction. The callback receives the current state, face, slot, and expected one-item stack NBT; empty expected means read-only peek. Otherwise atomically remove the matching item or return false. On success send one saved item through the sink. A hopper checks available space and plugin cancellation before requesting removal. The Rust SDK's `register_outputs` registers one shared callback for multiple blocks with individual slot counts, using the existing ABI. |
| | `add_output_candidates(reg, block, candidates)` | Appended at byte 24. After registering a fixed output, optionally let hoppers enumerate occupied physical slot IDs before peeking. Emit IDs below 262,144 as sink keys with empty payloads. The host sorts and deduplicates them. Enumeration is read-only and does not replace the guarded take callback. Older hosts and `moddedmc:containers` keep the fixed output slots. The Rust SDK exposes `require_output_candidates` and `register_output_candidates`. |
| | `add_output_view(reg, block, page, limit)` | Appended at byte 32. After registering sparse candidates and the guarded output callback, opt into a live physical view for cross-mod container queries. The page callback receives world, position, state, face, start, max and sink; returns the actual connected output capacity (0–262,144, -1 unavailable), emitting full nonempty saved stacks at unique physical slot keys inside the requested range. Max zero is a count-only query. The limit callback returns the current limit of a physical slot (zero if invalid). The host adds the existing virtual ingress after the live output capacity if input is registered and physical stack access is absent. Hoppers still use sparse candidate IDs and guarded one-item extraction; the physical view never mutates storage or changes that extraction contract. Use `ItemInput::require_output_view()` and `register_output_view`. |
|  | `add_stack_access(reg, block, insert, extract)` | Opt a content block with a physical output view into stack-sized `containers` operations. The view supplies the slot count, stack queries and limits. Insertion accepts either a physical slot or `u32::MAX` for stacked routing, and returns the accepted count. Extraction emits one saved stack from the requested slot up to the requested amount. Each operation must leave state untouched in simulation and commit the full accepted change at once otherwise. Native hoppers and droppers still use the one-item callbacks. |
| `moddedmc:journaled_container_insert` v1 | `register(reg, block, plan)` | Opt in after registering the block's legacy item input. The pure plan receives the state, receiving face, complete current block entity NBT and one saved item. Return false to reject, or true and emit exactly one complete replacement entity NBT at sink key zero. No world writes, effects, or other owner mutations are permitted in this callback. The host checks the full receiver identity, state and image again before the durable decision. |
| | `insert(world, position, face, slot, source_key, expected)` | During another mod's serial world tick, insert one item into the registered virtual ingress slot (`u32::MAX` selects stacked insertion). The registered saved-data source key must contain the exact nonempty saved-stack NBT supplied as `expected`; durably commit the source before offering it. The host computes the one-item debit, stores the remainder (empty bytes when exhausted), and journals it with the complete receiver image. False means no decision committed; once committed, a failed apply requires restart recovery. Do not debit the source again or overwrite the committed remainder. The planner owns accounting in its opaque receiver NBT. Require `containers::require_journaled_insert()` at startup. Legacy `containers` insertion and `item_input` callbacks retain their existing live-only behavior. |
| `moddedmc:journaled_container_extract` v1 | `register(reg, block, plan)` | Opt in after registering the block's legacy item output. The pure plan receives state, face, logical output slot and complete current block entity NBT. Return false to reject, or true and emit exactly one complete replacement entity NBT at sink key zero and one saved item at key one. No world writes, effects, or other owner mutations are permitted; the planner owns accounting in its opaque source NBT. |
| `moddedmc:container_item_plans` v1 | `insert`, `extract` | Run registered pure item planners against an exact loaded content cell image. Insertion proposes a complete native-sized stack or rejects; extraction proposes at most the requested native-sized count from one logical slot and emits the exact moved stack. The host aggregates single-item plans in memory. Both return a complete proposed cell image without mutation. Callers must settle that image with the exact cell incarnation, archive and any carrier custody in a separate durable compare. SDK: `containers::require_item_plans`. |
| `moddedmc:container_mob_extract` v1 | `extract(mob, position, face, slot, expected_stack, amount, expected_state, replacement_state)` | Journal an exact native inventory slot debit and registered mob state replacement together. The caller must account for the complete removed stack and authorize the transfer, including access to both halves of double chests. Supports loaded native chests (double chests resolve the logical slot to one physical half), barrels, shulkers, dispensers and droppers without unresolved loot or custom data in the debited block; stale preimages, mounted mobs and unavailable checkpoints reject without mutation. |
| | `insert(mob, position, face, slot, expected_stack, offered, expected_state, replacement_state)` | Optional append to v1. Insert the whole offered stack into the exact native slot and replace registered mob state under the same durable journal. Empty expected bytes mean an empty slot. Requires the same native inventories and checkpoint admission as extract. |
| | `planned_receiver(mob, position, face)`, `insert_planned(mob, position, face, offered, expected_state, replacement_state)` | Appended after the native insert. Discover another mod's loaded pure journaled receiver without running a legacy callback; then atomically journal one exact offered item and the caller's replacement mob state with the receiver's replacement block-entity image. Same-owner receivers, invalid faces, stale images and unavailable checkpoints reject. Pure planning does not access live world state. Require `containers::require_mob_planned_insert()`. |
| `moddedmc:entity_container_mob_extract` v1 | `slots(source)`, `stack(source, slot)`, `extract(mob, source, slot, expected_stack, amount, expected_state, replacement_state)` | Inspect loaded chest vehicles or chested horses and atomically journal the debit and mod mob state replacement. No loot is generated; stale images, cross-world participants, passengers, unavailable checkpoints and unsupported inventories reject without mutation. The caller authorizes access and accounts for every item. |
| `moddedmc:villager_reputation` v1 | `reputation(villager, player, out)` | Read weighted native villager gossip for a live player in the same world; false for invalid entities. |
| | `extract(world, position, face, slot, destination_key, expected)` | During another mod's serial world tick, extract one item from the registered logical output slot. The registered destination key must already durably contain the exact expected saved-stack NBT (empty bytes for an empty stack). The host checks item and component compatibility and capacity, credits exactly one item, and journals the resulting destination and complete source image. False means no decision committed; a failed apply after commitment requires restart recovery. Do not credit the destination again or overwrite the committed stack. Require `containers::require_journaled_extract()` at startup. Legacy extraction retains its live-only behavior. |
| `moddedmc:block_displays` v1 | `spawn(world, state, display)`, `update`, `set_state`, `remove` | Block displays that are never saved, for blocks that aren't in the world (a moving contraption). The display gives the position, the model translation, a left rotation quaternion, per-axis scale, the transformation blend in ticks (`interpolation_duration`, restarted on each update), the position interpolation (`teleport_duration`) and a brightness override. Content states use their baked model on stock clients. When a placed block hides its carrier under a static display, the host uses a separate baked carrier for the moving display where available. The companion draws the exact packed item model for a static body without a visible baked carrier. The model shares the original display pose and lifetime. |
| `moddedmc:block_displays` v1 extension | `enable_use(world, id)`, `next_click(world, id)` | Enable bounded transient use events for a live display. Each event contains a server-calculated ray clipped by world blocks, entities and the player's block reach, plus the player's position at the time of use. The owning mod must check the hit against its current local geometry before changing state. A display's queue is removed with the display. The SDK checks the appended fields on older hosts. |
| `moddedmc:block_displays` v1 static offset extension | `set_static_offset(world, position, expected_state, offset)` | Move a placed block's existing complete static item overlay vertically, in blocks (finite, from -4 to 4). Zero restores its normal pose. The host checks the exact loaded content state and rejects states without a compatible static item overlay. The offset is transient and cleared on state change, replacement or unload; reapply it when restoring the mod's persisted state. No second display or carrier mutation is needed. Require `block_displays::require_static_offsets()` at startup. |
| `moddedmc:ground_container_insert` v1 | `native(world, position, face, slot, source, expected, receiver, amount)`, `custom(world, position, face, slot, source, expected, amount)` | Atomically debit exactly the requested positive count from a ground item's exact saved stack image and credit a native slot or a registered pure mod insertion plan. A full debit removes the entity. Native insertion requires an exact receiver stack preimage (empty bytes for an empty slot), and supports the same stable native inventory types as archive insertion. Custom insertion applies the existing one-item plan to successive private images; any rejection aborts the entire request. The journal commits both owners before live publication, and recovers partial or full debits after restart. False means no decision committed; do not separately debit the source. Require `containers::require_ground_insert()`. |
| `moddedmc:ground_container_insert` v1 | `block_entity(world, source, expected_stack, amount, edit)` | Credit an owned custom block entity in the same journal as an exact ground item debit. The edit compares the loaded state, incarnation and complete saved NBT. Call from the owning mod's serial world tick and account for the credited items in the replacement. Require `containers::require_ground_block_entity_insert()`. |
| `moddedmc:item_stacks` v1 | `entity_stack`, `set_entity_stack` | Read an item entity's stack, or replace it; an empty stack discards the entity. Stacks are vanilla saved `ItemStack` NBT (`id`, `count`, `components`) as Java named-root binary, at most 160 KiB, so mods can keep them in their own block entity data. These legacy calls alone do not journal a separate receiver mutation; use the ground container insert interface for durable transfers. |
| | `next_click_with_player(world, id)` | Read the same queue with the server entity ID of the player who sent the click. A mod can use it to address a dialog to the clicking player after checking the current hit. The SDK returns player ID zero when the host supplies only the original click data. |
| `moddedmc:journaled_ground_take` v1 | `take_one(entity, destination_key, expected, expected_destination)` | Debit exactly one item from a live item entity matching the full canonical stack NBT and credit the registered saved-data stack key. Initialize and durably save the destination key first (empty bytes for an empty slot); otherwise its canonical stack must match the expected destination, have identical item/components and space for one. The host journals the entity UUID and both exact images, including removal when exhausted, and recovers before startup admission. False means no decision was committed; a failed apply after commit requires restart. Read the credited key after success; do not increment it again. Infinite pickup delay, stale images and unavailable checkpoints are rejected. Require `stacks::require_journaled_ground_take()`. Legacy `take_one` remains live-only. |
| `moddedmc:journaled_ground_take` v1 extension | `compare_archive(entity, key, expected_stack, count, expected_archive, replacement_archive)` | Journal a positive exact item count debit with a mod-owned, initialized opaque archive. Finite pickup delay is allowed, the never-pickup sentinel is rejected, and exhausted entities are removed. The mod is responsible for accounting the transferred items inside the replacement archive. The exact entity and archive preimages must both match. Requires the appended table via `stacks::require_journaled_ground_archive()`; recovery semantics match `take_one`. |
| `moddedmc:journaled_ground_take` v1 extension | `compare_experience(entity, key, expected_orb, amount, expected_archive, replacement_archive)` | Compare exact live and saved XP denomination and count, debit a positive amount, and journal the mod-owned archive replacement with the orb record. A remainder that cannot fit one vanilla orb record is split into the original denomination and a separately journaled fractional orb publication. If a spawn handler prevents a replayable publication, the transfer rejects without credit. Exhausted orbs are removed. Requires `stacks::require_journaled_ground_experience()`; recovery semantics match `take_one`. |
| `moddedmc:journaled_ground_take` v1 custody extension | `snapshot_custody(player)`, `compare_guarded_experience(entity, player, key, expected_orb, amount, expected_archive, replacement_archive, token)` | Capture the exact live player's 41 slots, cursor, selection and current menu identity in a one-use token (sink fields 0–42 as in archive transfer, plus 16 bytes at index 43). The host rejects stale player, menu, cursor, inventory or archive images. Successful comparison journals the orb, archive and revision-only player checkpoint together. The mod must check carrier uniqueness, canonical ownership and nested membership against this snapshot and the exact archive; the host does not interpret opaque archive data. A subsequent snapshot for the same player supersedes the token. False means no decision committed; a failed apply after commit requires recovery. Require `stacks::require_journaled_ground_custody()`. |
| `moddedmc:journaled_ground_take` v1 item custody extension | `compare_guarded_item(entity, player, key, expected_stack, count, expected_archive, replacement_archive, token)` | Use the same one-use player custody snapshot to journal an exact positive ground-stack debit, opaque archive replacement and revision-only player checkpoint together. The item must be in the same world; finite pickup delay is permitted and the never-pickup sentinel is rejected. Stale carrier custody, entity or archive images fail without a committed decision. The mod owns the item accounting and carrier membership checks. Require `stacks::require_journaled_ground_item_custody()`. |
| `moddedmc:journaled_ground_take` v1 placed extension | `compare_placed_item`, `compare_placed_experience` | Settle the exact ground debit and initialized archive replacement while comparing the same-world loaded custom cell's state, incarnation and complete saved NBT. An unchanged cell is a read-only guard held through the durable decision; a changed cell is journaled and recovered with the ground entity and archive, preserving its state and incarnation. Use `BlockEntityEdit` and require `stacks::require_journaled_ground_placed()`. Stale or unavailable cells and nested external checkpoints reject before committing. The mod owns carrier membership and item/XP accounting. |
| `moddedmc:ground_archive_spawn` v1 | `spawn(world, position, motion, offered, archive)` | Atomically compare and debit a registered, durably persisted caller-owned archive image and queue one persistent native item entity with the offered saved stack, supplied motion and default pickup delay. The caller owns accounting in opaque archive bytes and must not debit the source separately. True means the source decision and deferred UUID publication are durable; the entity may appear later. False means no decision committed; a failure after commit requires restart recovery. Invalid stacks, stale sources, contention and cancellable plugin spawn handlers reject before debit. Require `stacks::require_archive_spawn()`. Legacy `item_stacks.spawn` remains live-only; direct native source mutations are not part of this archive interface. |
| | `registry_id(item)` | Appended: resolve a canonical namespaced saved item identifier to its numeric ID in the live registry (vanilla or native custom item, never its carrier). Returns -1 for unknown or unavailable identifiers; zero is valid. The SDK returns `Option<u32>`; require `StacksExtension::RegistryId` at startup. Query after content registration; IDs are for the active registry, not portable across worlds. |
| | `registry_name(id, out)` | Appended: reverse the live numeric item registry ID to its canonical namespaced saved item identifier, including custom items. Emits UTF-8 at sink key zero; returns false for unknown IDs. The SDK returns `Option<String>`; require `StacksExtension::RegistryName` at startup to distinguish unavailable hosts from unknown IDs. |
| | `crafting_remainder(stack, out)` | Appended native crafting remainder query, independent of furnace fuel eligibility. Returns the saved remainder stack at sink key zero, or false if none or invalid. SDK: `StacksExtension::CraftingRemainder`, `ItemStacks::crafting_remainder()`. |
| | `components_empty(stack)` | Appended: tests whether the native effective component map is empty after applying defaults and additions/removals. Returns -1 for an invalid or empty stack. SDK: `ItemStacks::components_empty`, `StacksExtension::ComponentsEmpty`. |
| | `spawn_with_flags(world, position, motion, stack, flags)` | Appended. Behaves like `spawn` with the optional `item_entity_flags::GLOWING` and `EXTENDED_LIFETIME` flags. Extended items start at age −6000 and expire at age 6000. Unknown flags fail. SDK: `ItemStacks::spawn_with_flags`, `StacksExtension::SpawnWithFlags`. |
| `moddedmc:ground_item_outputs` v1 | `replace(entity, expected, replacement, drops, count)` | Compare the full canonical stack image of a live root item entity. Replace its saved stack while preserving the entity's UUID and other state, or retire it when the replacement is empty. The same journal decision queues up to 64 additional native item entities at the source position using supplied velocities and native pickup defaults. The caller owns recipe accounting. Stale sources, unavailable checkpoints and cancellable spawn handlers reject before any debit. True means committed, and an interrupted decision recovers on restart. Require `stacks::require_ground_item_outputs()`. |
| `moddedmc:item_inspection` v1 | `food`, `hunger`, `tool`, `potion_effects`; appended `mending_repair`, `mining_progress` | Read-only native predicates for automation. Food uses the effective food component, hunger reads a live player's food points and saturation, tool reports raw destroy speed and correct-for-drops against a validated runtime block state, and potion effects enumerate effective base and custom effects in native order (unscaled duration and amplifier). Invalid inputs or absent components return false; a valid potion with no effects yields an empty list. The size-gated Mending proposal accepts 1–1024 durability units and returns the actual durability restored plus a canonical saved replacement for a damageable item with native Mending, or zero on failure. The caller must commit the repair cost and exact original item together. The appended `mining_progress` compares the loaded block and exact held stack before measuring native player progress. Neutral mode evaluates the supplied candidate with default player conditions and its native Efficiency enchantment. Inspection performs no live stack debit, effect application, player Mending event, or transaction. |
| | `fuel(stack, remainder)` | Regular furnace burn time from the stack's effective cooking fuel component. Returns zero for a non-fuel or invalid stack. The sink gets the crafting remainder as saved stack NBT when present. Require the appended entry with `StacksExtension::Fuel`. |
| | `has_maxed_enchantment(stack)` | Whether an applied enchantment meets or exceeds its defined maximum. The SDK returns false on older hosts without this appended entry. |
| | `match_components(a, b, components, damage)`, `in_tag(stack, tag)` | Append-only stack queries for effective component-map equality (ignoring damage values unless explicitly requested), independent of item identity, and current item tag membership including datapack additions. Return -1 for invalid stacks; SDK returns `Option<bool>`. Require `StacksExtension::Match`. |
| | `spawn(world, position, motion, stack)` | Vanilla `new ItemEntity`, `setDeltaMovement`, `setDefaultPickUpDelay` and `addFreshEntity`, firing the plugin item spawn event like block drops. Returns the entity id. |
| | `info(stack, out)` | Count, vanilla `getMaxStackSize`, and whether the item places a block. |
| | `component(stack, component, out)` | Vanilla `ItemStack.get(component)`: the patch over the item defaults, as `{value: <component>}` named-root NBT, an empty root for unit components or ones Pumpkin doesn't encode yet. False when absent. Appended: require `StacksExtension::Component`. |
| `moddedmc:displays` v1 | `spawn_item(world, stack, display)` | An item display that is never saved, for things that aren't entities (items on a belt). The display gives the position, a left rotation quaternion, a uniform scale, the `ItemDisplayContext` and the client's position interpolation in ticks. Returns its id. |
| | `update`, `set_item`, `remove` | Move or restyle it, change its stack, or take it down. `update` returns false once the display is gone (its chunk unloaded); spawn a new one then. |
| `moddedmc:displays` v1 extension | `spawn_text`, `update_text`, `set_text`, `remove_text` | Unsaved vanilla text displays, scoped to the loaded world and an opaque capability held by the spawning mod. Spawn and update require a loaded destination chunk. Literal UTF-8 text is limited to 4096 bytes, with an RGB color. The transform supports translation, unit quaternion, per-axis scale, interpolation and packed brightness (fullbright: `15 << 4 \| 15 << 20`). Billboard, line width, ARGB background, opacity, alignment and shadow/see-through/default-background flags are configurable. Stale or wrong-world handles return false; respawn after chunk unload. SDK: `stacks::require_text_displays()` checks the complete appended table. |
| `moddedmc:displays` v1 extension | `set_item_billboard(world, id, mode)` | Appends to the text display table. Changes the vanilla billboard constraint of a live transient item display in the same world. Use 0 for fixed, 1 for vertical, 2 for horizontal, and 3 for center. Require `stacks::require_item_billboards()`. |
| `moddedmc:displays` v1 extension | `update_item_interpolated(world, id, display, duration)` | Appends to the item billboard table. Updates a live same-world item display, setting transform interpolation duration (0–1200 ticks) independently from the existing position interpolation, and explicitly resends the zero-delay start metadata on each update. Invalid transforms, duration, stale IDs or another world return false. Require `stacks::require_item_interpolation()`; the previous table prefix and update behavior are unchanged. |
| `moddedmc:displays` v1 extension | `spawn_item_transformed(world, stack, transform, context)` | Appends to the interpolation table. Spawns an unsaved item display in a loaded chunk using the complete `BlockDisplay` transform, including translation, per-axis scale, quaternion, interpolation and brightness. Returns its normal item display ID; remove with the existing display interface. Require `stacks::require_item_transforms()`. |
| | Animated impact display metadata | An item display's existing `moddedmc:impact` custom-data compound supports optional `start_radius` (blocks, linearly interpolated to `size`) and `quadratic_fade` (nonzero selects full opacity minus squared lifetime progress and whole-tick frame selection). `flat` selects a horizontal textured quad. Existing fields and ABI layout remain unchanged. |
| `moddedmc:mobs` v1 | `add_mob(reg, definition)` | Stage a mob's id, vanilla living carrier and base attributes. Stock clients see the carrier. Mob and named actor ids share the command registry. Use `summon demo:owl ~ ~ ~`, `execute summon demo:owl` and `@e[type=demo:owl]`. The carrier type filter remains available. |
| | Command spawns | The host applies the species defaults before loading optional NBT. The command position wins. A conflicting `data.moddedmc.mob` or a `Passengers` field rejects the single-entity spawn. The spawn hook receives `COMMAND` once. Without NBT the host runs base initialization and skips carrier-specific spawn logic. |
| | `spawn(world, kind, position)` | Spawn a registered mob type, or a vanilla mob by id. Returns its entity id, or -1. A registered mob starts at full health for its `max_health` and drops the loot table `<namespace>:entities/<path>` of its id when it dies, not its carrier's; ship it in the mod's `data/`. |
| | `kind(entity)` | The registered type of a mod mob, or empty. It is kept in the entity's custom data (`data.moddedmc.mob`), so it survives restarts; a mob whose type is no longer registered reads as empty. |
| | `state(entity, out)`, `set_state(entity, bytes)` | The mod's own bytes on a mod mob, at most 64 KiB, saved with it (`data.moddedmc.state`). False for anything that isn't a mod mob. |
| | `compare_state_archive(entity, expected, replacement, archive_key, archive_expected, archive_replacement)` | Appended: require `MobsExtension::JournaledState`. Journal an exact mod mob state and a registered, already durably saved archive together. Unset mob state compares equal to empty bytes; empty archive bytes are a present value. Both owners must change. Supports loaded registered root mobs without passengers. Stale or unavailable images return false before a decision; a committed apply failure stops the host for restart recovery. The caller owns conservation in the opaque images and must not separately write either replacement. Legacy `set_state` remains live-only. |
| | `on_death(reg, kind, callback)` | Appended. Require `MobsExtension::Taming` for this and the remaining mob calls. Run a callback before the death drops of a registered mob kind or `minecraft:player`. |
| | `uuid(entity, out)`, `by_uuid(world, uuid)` | Read a 16-byte entity UUID or find a loaded entity by UUID in this world. |
| | `health`, `heal`, `passengers`, `tame_effect` | Read current and maximum health, heal a living entity, list direct passenger IDs in seat order, or broadcast the vanilla taming status. |
| | `set_no_gravity`, `set_on_fire`, `reset_hurt_cooldown` | Set the gravity flag, ignite an entity for a duration (zero extinguishes it), or reset a living entity's damage cooldown. |
| | `player_input`, `game_mode`, `message` | Read a player's latest movement key bits or game mode, or send plain text to chat or the action bar. |
| | `make_persistent` | Prevent a mob from naturally despawning. Pumpkin saves the flag with the mob. |
| | `add_spawn(reg, definition, check)` | Appended. Require `MobsExtension::NaturalSpawns`. Add a mob type the mod registered to the biome spawn pools (vanilla `MobSpawnSettings`) for a biome id or `#tag`: a `MobCategory` name, weight, group size and `spawn_location`. Updated hosts accept biome expressions such as `#tag&!#excluded\|minecraft:desert` (intersection, exclusion, alternatives), resolving current merged datapack tags. An optional `config/<mod-id>/spawns.json` maps registered mob IDs to overrides, e.g. `{"alexsmobs:roadrunner":{"weight":9,"min_count":1,"max_count":2}}`. Zero weight removes selection; single-entry mobs can override `biomes`. For multiple entries, `mob-id@0`, `mob-id@1`, etc. override individual entries by registration order. Specific keys take precedence; mob-wide keys cannot override the biome expression of a multi-entry mob. Missing fields and invalid entries/files use defaults. Snapshots refresh on datapack generation changes (`/reload` included); already selected groups may retain their size, but candidates are checked against current pools. The natural spawner and chunk generation pick from vanilla and mod entries by weight; a registered mob with one consistent category counts against that category, ordinarily retains the carrier's despawn behavior, optionally uses its carrier's spawn rules, then `check` with the position, biome, summed vanilla weight and whether it is chunk generation. Older hosts do not support expressions. |
| | `spawn_location::ON_GROUND_DEFAULT_MOB` | Opt into the standard ON_GROUND terrain and chunk-generation heightmap for a custom mob with no special block affinities or fire immunity. Uses the registered body dimensions when available. The optional carrier rule and mod predicate remain separate. Older hosts reject this location value. |
| | `award_advancement(player, advancement, criterion)` | Appended. Require `MobsExtension::Advancements`. Grant one criterion of an advancement, vanilla or from a mod's datapack, to a player, as vanilla `PlayerAdvancements.award` does; the advancement completes when its requirements are met. True when this call granted it. |
| | `register_criterion_trigger(reg, id)`, `fire_criterion_trigger(player, id, payload)` | Appended. Require `MobsExtension::CriterionTriggers`. Register a unique non-vanilla resource ID during registration; fire it with a JSON object. Condition fields must match the payload, except `bounds` on a condition with `type: minecraft:custom` and a stat `value`: the host evaluates its inclusive min/max against the nonnegative integer `count` in the payload. Empty conditions match any payload. True means the event was accepted, even if no criterion was newly granted. |
| | `death_source(mob)` | Appended. Require `MobsExtension::DeathSource`. Available during the synchronous `on_death` callback for that mob. Returns the lethal damage type registry ID and optional direct and causing entity IDs; these are distinct from historical kill credit. |
| | `register_custom_stat(reg, id)`, `custom_stat(player, id)`, `increment_custom_stat(player, id, amount)` | Appended. Require `MobsExtension::CustomStatistics`. Register a unique non-vanilla resource ID during mod registration. Read or increment the player's persistent named counter. An unawarded registered counter is zero. Increment returns the committed total, saturates at i32::MAX, and returns the current total for a zero increment. Unknown IDs, negative amounts and non-player entities fail. Named counters are saved in player data by resource ID and sent to the companion's General statistics list separately from the vanilla Java statistics packet. The SDK's `fire_custom_stat_criterion(player, trigger, stat)` reads the current committed total and sends it as `count`. The host applies the advancement's inclusive bounds for the registered custom trigger. |
| | `on_advancement_completed(reg, handler)` | Appended. Require `MobsExtension::AdvancementCompletion`. Observe each completed player advancement with its world, player and resource ID after the progress lock is released, before native rewards. The callback may fire another registered criterion; already-completed progress does not complete again. |
| | `spawn_conversion(world, kind, position)` | Appended. Require `MobsExtension::ConversionSpawn`. Spawns a registered logical mob with native base spawn initialization and conversion reason, without carrier-specific spawn effects. Returns an entity ID or -1. |
| | `add_carrier_breeding_goal(reg, kind, priority, speed)` | Appended. Require `MobsExtension::CarrierBreeding`. Registers logical breeding even for a carrier without a baby form. The existing age, love and feeding operations then support the logical animal; age, growth, love, breeder UUID and cooldown are persisted, and offspring are created by logical kind. Carrier rendering and movement remain independent. |
| | `configure_stable_seats(mob, offsets, count)`, `mount_stable_seat(mob, rider, index)`, `stable_passenger_seat(mob, rider_id)`, `mob_clicked_hit(mob, out)` | Appended; require `MobsExtension::StableSeats`. Configure 1–16 finite entity-local offsets (each axis within 64 blocks) on a registered live mod mob, preserving valid assigned passenger indices. A forced mount still reserves the requested vacant index, obeys the configured capacity, rejects cross-world or cyclic rides and respects native mount events. The caller supplies species admission rules. Query returns -1 if no stable assignment; interact-at hit is entity-relative and scoped to that exact mob callback. Absent hits return false. No changes to actor seat interfaces. |
| | `kill_credit(EntityRef) -> i32` | Appended at byte 184. Vanilla living entity kill credit, including the last attacker within the native timeout; -1 if absent. |
| | `player_sleeping(EntityRef) -> i32` | Appended at byte 192. Vanilla player sleeping state: 1 asleep, 0 awake, -1 for a non-player. |
| | `award_experience(WorldRef, Vec3, u32) -> bool` | Appended at byte 200. Spawn experience orbs at a finite position with a positive total value. |
| | `award_stat(EntityRef, Str, Str, i32) -> bool` | Appended at byte 208. Increment a player's statistic by a positive amount, using the category and registry key (e.g. `minecraft:custom`, `minecraft:animals_bred`, or `minecraft:used` and a registered mod item ID). Custom item counters retain their own server-side IDs and are persisted separately from carrier counters; vanilla statistics packets omit those custom IDs. |
| | `boolean_gamerule(WorldRef, Str) -> i32` | Appended at byte 216. Read a named boolean rule: 0 false, 1 true, -1 unknown or non-boolean. Uses the host's current keys (e.g. `minecraft:mob_drops`, formerly `doMobLoot`). All five appended SDK calls return `None` if unavailable; mutating calls return `Some(false)` on rejection. |
| | `last_hurt_mob(EntityRef, *mut i64) -> i32` | Appended at byte 224. Last living target damaged by the entity (cleared when the target dies or leaves the world); writes the overworld game time of the hit, or returns -1 without writing if absent or not living. |
| | `last_hurt_by_mob(EntityRef, *mut i64) -> i32` | Appended at byte 232. Remembered living attacker (subject to the vanilla attacker timeout); writes the overworld game time of the hit, or returns -1 without writing if absent or not living. Require `MobsExtension::CombatHistory` for both calls; SDK returns `Option<(i32, i64)>`. |
| | `remember_attacker(EntityRef, EntityRef) -> bool` | Append-only extension. Records a living attacker's identity and the current game time in the victim's native combat memory, without applying damage. Both entities must be living. Require `MobsExtension::RememberAttacker`; SDK returns `Option<bool>`. |
| | `on_merchant_close(reg, kind, callback)` | Appended at byte 240. Require `MobsExtension::MerchantClose`. Stage one callback per registered mob kind: `fn(world, player, merchant)` when the player's screen opened by `open_trades` closes and the merchant is still loaded. All handles are borrowed for the call. |
| | `pet_owner(entity, out_uuid)` | Byte 248. Native mob owner UUID (16 bytes), if present. |
| | | Registered logical pets on non-tamable carriers may also expose a saved native owner through `update_native_pet`. The existing callback signature and table layout are unchanged; logical sit state and owner alliance queries work without carrier-specific metadata. |
| | `set_rider_offset(rider, vehicle_id, offset)` | A registered mod mob can position its own feet relative to its current direct vehicle in world axes, including a vanilla player. The offset must be finite and bounded to 64 blocks per axis. It affects native rider positioning and mounted teleportation and is cleared on dismount; other passengers are unaffected. |
| | `team(entity, sink)` | Byte 256. Native scoreboard team name, copied to the sink if present. |
| | `allied(entity, other)` | Byte 264. Native entity alliance query. |
| | `set_seat_offset(entity, index, offset)` | Byte 272. Override a registered mod mob's passenger attachment, relative to its yaw. Indices 0–15; finite offsets within 64 blocks per axis. |
| | `set_dismount_offsets(entity, offsets, count)` | Byte 280. Copy up to 512 ordered local candidate offsets. At dismount, rotate by current yaw and test native safe floor/clearance; fall back to native dismount search if none qualify. An empty slice clears the candidates. Require `MobsExtension::PetsSeats` for all five hooks. |
| | `rig_bone_position(mob, bone, reporter, out)` | Byte 288. Copy a fresh client-reported world-space position into `Vec3`. `reporter` is a borrowed optional UUID pointer (null accepts any permitted reporter); false on absent, expired, out-of-range or mismatched reports. Requires `MobsExtension::RigBones`. The cache is transient, rate limited, limited to tracked mod mobs and 16 blocks from the mob, with native-owner and first-rider checks. Samples expire after 250 ms. |
| | `active_raid(WorldRef, EntityRef) -> bool` | Byte 296. A native active, non-stopped raid exists at the entity position. Returns false while the raid registry is unavailable. |
| | `raid_member(WorldRef, EntityRef) -> bool` | Byte 304. A living native raider matches a registered wave member by UUID in an active, non-stopped raid in this world. Returns false while the raid registry is unavailable. Both require `MobsExtension::RaidContext`; SDK returns `None` on an older host. |
| | `spawn_controlled_projectile(WorldRef, Str, i32, Vec3, Vec3) -> i32` | Byte 312. Spawn an owned fireball, snowball or arrow in a loaded chunk with native movement and impact disabled; returns ID or -1. |
| | `step_controlled_projectile(EntityRef, Vec3, *const c_void, ProjectileFilter, *mut Vec3) -> i32` | Byte 320. Sweep velocity against collider blocks and living entities accepted by the synchronous borrowed filter `unsafe extern "C" fn(*const c_void, EntityRef) -> bool`. Writes nearest impact/end position; -1 failure, 0 miss, 1 block, 2 entity. No native impact effects. Renew every tick; abandoned carriers expire after three native ticks, including after load. |
| | `hurt_from(EntityRef, EntityRef, EntityRef, Str, f32) -> bool` | Byte 328. Damage a target with independent direct and causing entities in the same world. These three calls require `MobsExtension::ControlledProjectiles` (336-byte prefix). |
| | `on_projectile_impact(Reg, ProjectileImpactFn) -> i32` | Byte 336. Stage one callback per mod; it receives the borrowed world, projectile, nullable entity or block, exact impact position and world-border flag before native hit or deflection effects. Return true to cancel. Requires `MobsExtension::ProjectileImpacts`. |
| | `step_effect_projectile(EntityRef, Vec3, f64, bool, *const c_void, ProjectileFilter, *mut Vec3) -> i32` | Byte 344. Sweep a persistent interaction carrier against blocks and filtered living entities, with adjustable entity margin (0–1) and optional block-first ordering. Same output and status as controlled step; does not use a lease. Requires `MobsExtension::EffectProjectiles`. |
| | `step_effect_projectile_contact` | Advances a persistent interaction actor with an entity-first sweep clipped by solid blocks. Returns its exact end or impact coordinates, entity ID, or terrain block and update-order face. A world-border hit has no terrain block. The borrowed filter selects targets and can admit nonliving entities. The call does not apply damage or remove the actor. Require `MobsExtension::EffectProjectileContact`. |
| | `projectile_knockback`, `try_random_teleport`, `try_cure_zombie_villager`, `apply_instant_effect`, `spawn_falling_block` | Require `MobsExtension::ProjectileImpactActions`. Apply resistance-scaled knockback with an optional immunity timer, try a safe teleport, start Weakness-gated conversion, apply a vanilla instant effect, or spawn a stateless native falling block without taking a block from the world. The caller supplies the applicable impact, effect or conversion parameters. |
| | `can_spawn_falling_block` | Require `MobsExtension::FallingBlockPreflight` before depending on a registered lazy-default state as a native falling block. The state check refuses liquids, air and any eager block entity. Pass a loaded source position before taking an actual block: its state must still match, and a materialized lazy default must contain only its identity and coordinates, not a gameplay payload. Passing no source describes already detached stateless material. Preflight does not take or reserve a block; use the normal protected world mutation for any actual removal. |
| | `tame_status(entity, family)` | Require `MobsExtension::TameStatus`. Reads the native tame flag for an abstract horse (0) or tamable animal (1), independent of its owner. The SDK returns `None` for other entities and on older hosts. |
| | `power_beam_wires(WorldRef, EntityRef, *const Pos, usize) -> bool` | Byte 352. Replace a source's transient wire positions, or release with an empty slice; renew each tick. The host unions contributions and recalculates dust on the serial tick, including released wires. Requires `MobsExtension::BeamWires`. |
| | `set_multipart_regions(EntityRef, *const MultipartRegion, usize) -> bool` | Byte 360. Replace up to 64 transient world-axis-aligned boxes relative to a managed mob or opted-in actor's origin. Each has f64 min/max vectors and an f32 melee damage multiplier. Empty restores ordinary targeting. Requires `MobsExtension::MultipartRegions`. |
| | `on_spawned(Reg, Str, MobSpawnedFn) -> i32` | Byte 368. Per-kind callback after successful natural/chunk-generation insertion (reason 0/1), with a process-local group ID and whether an earlier member claimed it. Return true to claim the group. Command, egg and explicit API spawns do not invoke it. Requires `MobsExtension::SuccessfulSpawns`. |
| | `replace_trade_offers(mob, offers)` | Byte 376. Replace a villager carrier's saved Offers compound (NBT with a Recipes list) without opening a merchant screen; false for invalid arguments. Requires `MobsExtension::TradeRestock`. |
| | `movement_collided(EntityRef) -> bool` | Byte 384. Native horizontal or vertical movement collision, for procedural flight pose damping. Requires `MobsExtension::MovementCollision`. |
| | `step_controlled_projectile_hit` | Byte 392. Same sweep as `step_controlled_projectile`, with optional additional output pointers for the actual target entity ID and multipart damage multiplier on entity hits. Requires `MobsExtension::ControlledProjectileHit`; table size 400 bytes. |
| | `step_controlled_projectile_contact` | Byte 512. Opt-in native actor admission in addition to living targets; exact nearest target ID, published region index (or -1), multiplier, hit position and terrain block/border. With the block-impact flag, dispatch native block projectile behavior and the ProjectileLand game event without the carrier's own damage or removal. Requires `MobsExtension::ControlledProjectileContact`; earlier sweep operations remain living-only. |
| | `step_controlled_projectile_with_margin` | Sweep against native pickable entities and damageable mod actors. A margin of zero uses exact native boxes. Renews the controlled lease without dispatching impact effects. Requires `MobsExtension::ControlledProjectileMargin`. |
| | `controlled_projectile_block_callback` | Dispatch native block behavior after the caller confirms an impact. The mod owns damage, removal and the projectile-land event. Requires `MobsExtension::ControlledProjectileBlockCallback`. |
| | `controlled_projectile_may_interact` | Check native owner and world permission for the projectile to change a loaded cell. Requires `MobsExtension::ControlledProjectileBlockPermission`. |
| | `previous_projectile_hit` | Read-only previous-frame sweep before a selected contact. Returns the world-space hitbox and its region multiplier. Requires `MobsExtension::PreviousProjectileHit`. |
| | `on_death_tick` | Byte 520. Register one callback per logical mob kind, called synchronously with the native death animation counter (starting at 1), before removal. Independent of the immediate death callback. Requires `MobsExtension::DeathTicks`. |
| | `take_riding_jump(mob, rider)` | Byte 528. Consume the latest horse-style released jump charge (0–100) from the mob's current first player passenger, within two player ticks of receipt. Returns -1 when absent, stale or invalid; zero is a valid charge. Requires `MobsExtension::RidingJump` (size 536 bytes). The owning mod checks eligibility and applies its own movement. |
| | `set_ground_side_dismount(mob)` | Byte 536, size 544. Select the native horse-style dismount search for a registered mod mob. At dismount, scan the rider's main-arm side then the other side, using live widths, yaw, vehicle bounds, passenger poses and floor/collision checks; fall back to the vehicle position. Setting custom dismount offsets replaces this policy. Requires `MobsExtension::GroundSideDismount`. |
| | `on_death_drops_journaled(reg, kind, plan)` | Byte 552, size 560. Opt in a saved root mob to durable mod-owned inventory drops, including after loading a saved corpse. Death ticks enqueue the mob; the next serial server tick runs the pure planner outside the entity mutation guard. It receives the logical kind and canonical saved entity NBT and emits up to 64 saved stacks at consecutive sink keys starting at zero. The host atomically removes the root record and queues each stack as a separate persistent item UUID. It defers ordinary corpse removal until the decision succeeds. The planner must account for the entire mod-owned inventory and may be retried; never separately debit or drop those contents, remove the corpse in legacy callbacks, or include native loot/equipment. Mounted roots, invalid stacks and cancellable spawn handlers cannot commit. Failure after commit or exhaustion of the death counter stops the server for recovery rather than losing contents. Existing death callbacks keep their behavior. Require `MobsExtension::JournaledDeathDrops` and register using `Mobs::on_death_drops_journaled`. |
| | `age(entity, out)`, `set_age(entity, ticks)` | Bytes 400 and 408. Native ageable carrier's signed growth age: negative is baby, zero is adult ready to breed, positive is cooldown. An adult reports the longer of its growth timer and native breeding cooldown. Setting age synchronizes that cooldown and updates native baby metadata and hitbox. Unsupported carriers reject the operation. Custom adult dimensions follow carrier baby proportions and the SCALE attribute. |
| | `love_ticks(entity, out)`, `set_love_ticks(entity, ticks)` | Bytes 416 and 424. Native animal love timer; positive means in love, zero clears the timer and breeder credit. Negative ticks and positive ticks for nonzero age are rejected. Direct state update, without player attribution, item consumption or enter-love event. |
| | `is_breeding_food(entity, item)` | Byte 432. Checks the carrier animal's native food predicate for the registered item ID, without consuming it. Unknown items and unsupported carriers return false. Require `MobsExtension::AgeAndBreeding` for all five operations; table size 440 bytes. |
| | `add_breeding_goal(reg, kind, priority, speed)` | Byte 480. Replaces the carrier's native breeding goal for this logical species with the selected priority and speed. Only same logical species can mate; the embedder creates offspring with the same registered kind. A failed factory never falls back to the vanilla carrier. |
| | `feed_breeding(entity, player, stack)` | Byte 488. The mod validates its own breeding food first. Uses native animal growth and love interaction, player breeding credit, and creative-aware consumption on the mutable callback stack. False means no native interaction occurred. Require `MobsExtension::LogicalBreeding` (size 496 bytes). |
| | `set_egg_lay_table(reg, kind, table)` | Byte 496. Override the native chicken carrier's egg-laying loot table for a registered logical kind. Native age checks, saved timer, randomized reset, sound and drop event remain active. Require `MobsExtension::EggLaying` (size 504 bytes). |
| | `on_bred(reg, kind, callback)` | Byte 504. Initialize approved logical offspring after age initialization and before insertion. The callback receives the world, initiating parent, mate and baby. Require `MobsExtension::OffspringInitialization` (size 512 bytes). |
| | `on_spawn_context(reg, kind, callback)`, `spawn_with_reason(world, kind, position, reason)` | Bytes 760 and 768. Require `MobsExtension::SpawnContext`. Register one callback for a logical mob type owned by the mod. It receives the stable `vanilla_spawn_reason` code and a borrow of the native mob RNG after successful insertion. Natural and chunk-generation spawns run it once after entity-added listeners and before the group callback (`on_spawned`). It never runs on loading or transfer. Legacy logical `spawn` reports `EVENT`. An explicit `spawn_with_reason` rejects load, dimension travel and invalid reasons. It runs native finalization for vanilla mobs and base mob initialization for logical mobs. It does not run natural placement checks or supply a breeding mate or natural spawn group. Actual logical mating calls `on_bred` before publication and reports `BREEDING` through `on_spawn_context`. |
| | `spawn_pool_weight(world, position, category, excluded_namespace)` | Byte 880 on 64-bit hosts. Require `MobsExtension::SpawnPoolWeight`. Sum positive weights of entries with positive maximum group size in the current vanilla and registered mod biome pools. Uses the configured pool after spawn overrides. Pass an empty namespace to include all entries. Excludes vanilla entries when the namespace is `minecraft`. Returns -1 for an invalid world or category. |
| | `biome_spawn_entries(world, origin, category)`, `biome_spawner_position(world, origin, destination, category, kind)` | Require `MobsExtension::BiomeSpawner`. Read positive native and registered rows (logical kind, weight, declared count bounds and physical dimensions) from the exact loaded biome after spawn overrides. A successful empty category is distinct from an unavailable query; the caller decides whether to fall back to another category. The preflight validates the currently eligible row at loaded terrain using its own rules and native spawner admission, not unrelated natural caps, and never publishes a mob. |
| | `open_trades(mob, player, offers)` | Appended. Require `MobsExtension::Trading`. Open a villager carrier's vanilla trading screen for a player. Non-empty `offers`, vanilla's saved `Offers` compound as NBT, first replace the carrier's offers; the carrier then counts uses and saves them. False when the mob isn't a villager. |
| | `villager_workstation(mob, block)`, `villager_ensure_offers(mob)`, `villager_advance_career(mob)`, `villager_cycle_offers(mob, player)` | Bytes 440, 448, 456 and 464. Require `MobsExtension::VillagerMerchant`. Resolve the default block state's native POI and held job site (air removes it); preserve experienced villagers and nitwits. Populate initial offers from the native trade registry, append the next career level when XP permits, or reroll the player's exact current merchant screen only at zero XP with no active offer. The native screen computes player reputation and Hero of the Village discounts. Mods own the workstation, restock and cycle configuration. All operations return false on invalid or ineligible entities. |
| | `villager_saved_update(world, at, saved, workstation, advance, out)` | Byte 472; table size 480 bytes. Requires `MobsExtension::VillagerSavedMerchant`. Prepare a stored vanilla villager using native trade generation at a loaded station position without spawning it; empty workstation preserves the profession. Return updated named-root NBT, preserving unrelated saved fields and earlier offers. The caller commits the returned snapshot with its own station transaction. Native exploration-map offers may allocate map data in the supplied world. |
| | `start_bed_sleep(mob, bed_head)`, `stop_bed_sleep(mob)`, `mob_sleeping(mob)` | Bytes 560, 568, 576; require `MobsExtension::BedSleep` (584-byte prefix). Start a living, unmounted non-player mob sleeping at the head of a loaded, intact, unoccupied bed within two blocks at night. Native bed occupancy, sleeping pose and position are updated together. Wake explicitly or on damage, daylight, bed loss or removal. State is transient. Query returns 1 asleep, 0 awake, -1 for a non-mob; SDK returns `None` for invalid/older hosts. |
| | `configure_raider_patrol(mob, target, leader, can_join_raid)`, `raid_wave_leader(mob)` | Bytes 776 and 784. Require `MobsExtension::RaiderPatrol`. Configure a living native raider without a raid assignment using a world-bounded target for its native patrol goals. A leader must be eligible and receives the native captain banner. Passing false for leader preserves the existing leader by rejecting the request. Retry if equipment is busy. The native entity saves its patrol and raid eligibility state. Callers own spawn, persistence and initial weapon equipment. The leadership query checks a living raider against the active raid's wave membership and recorded leader. It returns false while the raid registry is unavailable. |
| | `close_to_village(world, pos, sections)` | Byte 792. Require `MobsExtension::VillageProximity`. Query native village proximity from a loaded, in-bounds cell. Distance is zero to six 16-block sections, including diagonals. The native POI index counts occupied village POIs and may consult stored records outside the loaded chunks. No terrain loads. Returns 1 within range, 0 outside or -1 for invalid or unavailable input. |
| | `on_villager_work(reg, callback)` | Byte 584; require `MobsExtension::VillagerWork` (592-byte prefix). Stage one observer per mod, committed only on successful registration. Receive borrowed world and villager after native job-site work and trade processing, outside the brain lock; the boolean is true only when offers actually restocked. |
| | `villager_poi(villager, kind, out)`, `set_villager_alarm(villager, alarm)` | Bytes 800 and 808. Require `MobsExtension::VillagerBrain`. Read a living native villager's current-dimension Home (0), Job Site (1) or Meeting Point (2) memory without loading or claiming the block. False means the memory is absent, from another dimension or the entity or selector is invalid. Start the native Hide activity and record the current game tick as a bell alarm. Ending the alarm clears the hiding memories and requests Meet, which falls back to the default activity if there is no meeting point. Native behavior and scheduling still govern movement and the duration of hiding. No POI tickets change during these calls. |
| | `raid_environment_allows_start(world, pos)` | Byte 816. Require `MobsExtension::RaidEnvironment`. Read the native `gameplay/can_start_raid` environment attribute at a loaded, in-bounds cell. Returns 1 when allowed, 0 when disallowed or -1 for unavailable input. This reports the environment permission independently of gamerules and player eligibility. |
| | `configure_raider_patrol_state(mob, target, leader, can_join_raid)` | Byte 824, size 832. Require `MobsExtension::RaiderPatrolState`. Applies the same native patrol state and validation as `configure_raider_patrol` while preserving all equipment. Does not acquire the equipment lock or send an equipment update. Returns false for a rejected request or an older host. |
| `moddedmc:mob_ai` v1 | `add_goal(reg, definition)` | Stage a goal for a registered mod mob type: a key, a vanilla priority, `goal_control` bits (`MOVE`, `LOOK`, `JUMP`, `TARGET`) and a callback. Every mob of the type gets it as it joins a world, spawned or loaded. The callback is asked each tick with a `goal_phase` (`CAN_START`, `CONTINUE`, `START`, `STOP`, `TICK`), the world and the mob; only the answer to `CAN_START` and `CONTINUE` counts. Goals with `TARGET` run in the target selector. |
| | `replace_goals(reg, kind)` | Mobs of the type drop their carrier's own goals and targets before getting the mod's. |
| | `walk_to(mob, target, speed)`, `stop(mob)`, `navigating(mob)` | Path to a position at a multiple of the movement speed, drop the path, or ask whether one is being followed. |
| | `look_at(mob, position)` | Turn the head toward a position this tick. |
| | `set_target(world, mob, id)`, `target(mob)` | Set or clear (-1) the attack target by entity id, or read it (-1 when none). |
| | `on_hurt(reg, kind, callback)` | Appended; require `MobAiExtension::Combat`. Hear every hit a mob of the type is about to take, with the damage type id (`minecraft:fall`) and the amount before armour, as vanilla `hurt` starts. Returning false cancels the hit. One callback per type. |
| | `last_hurt_by(mob, timestamp)` | Appended. Vanilla `getLastHurtByMob` as an entity id (-1 when none), and `getLastHurtByMobTimestamp`. |
| | `attack(world, mob, target, amount)` | Appended. The mob hits a loaded entity with vanilla's mob attack damage source. True when it took the hit. |
| | `damage_source(causing, direct)` | Appended; require `MobAiExtension::DamageSource`. In a mob hurt or worn hurt callback, write the causing entity (e.g. shooter) and direct entity (e.g. arrow) ids to the output slots, -1 for either absent. Returns false outside these callbacks. |
| | `on_hurt_final(reg, kind, callback)` | Appended; require `MobAiExtension::HurtFinal`. Receives the post-armor and magic amount, whether it would exhaust absorption and health, and the current absorption. Returns an adjusted nonnegative amount before absorption and health loss. Non-finite results leave damage unchanged. The damage source is available for this callback too. One callback per type. |
| | `on_heal(reg, kind, callback)` | Appended at offset 112; require `MobAiExtension::Heal`. Receives the proposed healing amount before ordinary healing, returns false to consume/cancel it. |
| | `on_armor_wear(reg, kind, callback)` | Appended at offset 120. Requires `MobAiExtension::ArmorWear`. Observes accepted non-armor-bypassing damage after cooldown adjustment, before armor and toughness are read. |
| | `add_vanilla_tempt(reg, kind, item, priority, speed, can_scare)` | Appended at offset 128. Require `MobAiExtension::VanillaTempt`. Register a native temptation goal for a vanilla type or a registered logical mob by its own ID. Supply one exact registered item ID per call and a positive finite speed. Logical mobs group items with identical priority, speed and scare settings into one ingredient list. Vanilla registrations stay separate and never leak to a mod using the same carrier. The goal checks both hands on spawned and loaded mobs and does not change breeding food. |
| | `add_navigation_goal(reg, kind, goal, priority, speed)` | Appended at offset 136. Require `MobAiExtension::NavigationGoals`. Stage native `ESCAPE_DANGER`, `BABY_ESCAPE_DANGER`, `WANDER`, `WATER_AVOIDING_WANDER`, `MOVE_TOWARDS_RESTRICTION`, `OPEN_DOOR` or `FOLLOW_PARENT` on a registered mod mob type, including loaded mobs. Speed must be positive and finite. `BABY_ESCAPE_DANGER` (22) replaces the carrier's native escape goal and checks for negative age only at the start of the route. Growing up does not interrupt a route. `FOLLOW_PARENT` replaces the carrier's native parent goal and ranks only adults of the same logical species. Older hosts can reject an unsupported goal. |
| | `add_random_swimming(reg, kind, priority, speed, interval)` | Appended at offset 144 on 64-bit hosts. Require `MobAiExtension::RandomSwimming`. Stage native random swimming for a registered mod mob type, including loaded mobs. Positive finite speed and positive interval in game ticks; uses the carrier's navigator, native random position scoring and water pathfindability. |
| | `add_vanilla_goal(reg, definition)` | Offset 152. Stage a managed goal on a vanilla mob type, including loaded mobs. It can replace a native goal of equal priority when the native goal can stop. Other managed goals keep their usual priority ordering. |
| | `strafe(mob, forward, sideways)`, `set_aggressive(mob, active)`, `can_see(mob, target)` | Offsets 160, 168 and 176; prefix size 184 on 64-bit hosts. Native movement input, mob aggression and cached line of sight. Require `MobAiExtension::VanillaGoals` for all four operations. |
| | `add_spawn_goal(mob, def)` | Offset 184. Attach a goal to the individual vanilla mob during its scoped spawn callback. Require `MobAi::require_spawn_goal()`. |
| | `prepare_horse(horse, owner)` | Offset 192. Require `MobAiExtension::MountedMobControl`. Tames and saddles a living adult horse for the UUID behind `owner` (`*const [u8; 16]`, nil for unowned; null fails); refuses a horse owned by someone else. On this extension, navigation, stop, navigation state and look requests on a controlling mob passenger drive its living mob vehicle through native controls. |
| | `navigation_score(mob, pos, out)`, `navigation_reaches(mob, target, distance)` | Offsets 200 and 208. Require `MobAiExtension::NavigationQueries`. Read native walk preference and path malus, or try a path without changing the mob's route. |
| | `add_vanilla_target(reg, definition)` | Offset 320. Register a native nearest-target goal for a vanilla mob and a logical mod mob. Set priority, reciprocal check interval, visibility and navigation checks, and whether only untamed hunters can search. SDK: `require_vanilla_target`, `add_vanilla_target`. |
| | `add_vanilla_avoid(reg, definition)` | Offset 216. Stage a native avoidance goal on every vanilla mob of the specified kind, targeting only the specified logical mod species. The definition selects goal or target selector, priority, distance and slow/fast speed. SDK: `require_vanilla_avoid`, `add_vanilla_avoid`. |
| | `random_ground_position(mob, horizontal, vertical, animal_preference, out)` | Offset 256, table size 264 on 64-bit hosts. Require `MobAiExtension::RandomGroundPosition`. Sample a destination using the mob's native ground navigation restrictions and path malus. Both radii must be in 0–64 blocks. Select ordinary animal grass and light scoring with `animal_preference`. Return false for an invalid mob, invalid radii or no suitable loaded destination. |
| | `random_ground_away(mob, horizontal, vertical, avoid, out)` | Optional MobAiExtension::RandomGroundAway. Samples with the native DefaultRandomPos away-direction cone, restrictions and mob RNG; rejects missing mob, out-of-range inputs or a result outside loaded terrain. Horizontal and vertical radii are 0–64. |

#### Named natural spawn populations (`moddedmc:named_natural_spawns` v1)

Use `mobs::require_named_natural_spawns()` for a released mod category such as
`alexscaves:deep_sea_creature`. The `moddedmc:named_natural_spawns` V1 table adds a
biome entry and an associated startup category policy together. The C ABI
`add(reg, definition, policy, pack_limits, check)` takes the same `SpawnDefinition` spawn
placement, weight and group count as the vanilla-category form, but its
`category` string is an owned namespaced identifier. `NamedSpawnCategoryPolicy`
gives an independent cap before eligible chunk scaling, the despawn distance,
and native friendly/persistent scheduler flags. `NamedSpawnPackLimits` sets the
logical class's positive cluster cap (at most 64) and whether to apply the
carrier's additional native school stop. It is independent of the biome's
randomized group count and remains fixed when a local spawn config changes
the weight or group-size range. The SDK takes
`Spawn<'_, NamedSpawnCategory<'_>>`; ordinary `Spawn<'_>` callers do not change.

All entries of one mob using a named category must use the same named category
policy and pack limits; the same name across different mobs shares a single cap. Conflicting
settings, another namespace, unknown mob types or exhausted category ids are
rejected during staging. The Host admits up to 56 additional categories
(positive cap at most 10,000, distance 1–1,024). A failed mod registration
publishes none of its staged category rows. The engine counts live and
cold-restored eligible mobs with their registered category rather than their
carrier. Normal loaded-chunk, biome, persistent-creature scheduling, cap,
admission and group checks still apply; this does not force spawn, load chunks,
or change a carrier's separate required-persistence behavior.


Require the tables from `Mod::start` and register definitions in `Mod::register`. Requesting `moddedmc:content` or `moddedmc:items` during startup moves that mod's registration before world load. Legacy mods continue to register on the first tick. State numbers are runtime handles. Store names and properties in mod-owned data. Mods with a placement hook can choose one of the placing block's states from the clicked face, look direction, sneak state and loaded neighbors.

For precise player placement, require `moddedmc_api::content::placement::require()` (interface
`moddedmc:block_placement` v1). After staging a block with no legacy placement
callback, register one selector and one replacement predicate. The context
includes the original clicked block, original clicked face, local hit XYZ
relative to that block, candidate position, existing and default state IDs,
player yaw/pitch/sneak, same-block replacement and source-water flags. The
replacement predicate runs only for the same native block item, first on the
clicked block and then on the adjacent candidate when appropriate. Compare
`position` and `clicked_position` to distinguish the two queries; do not infer
the original face from the engine's opposite-facing placement direction.
Callbacks must not mutate the world or debit items. The selector returns an
owned state ID, or `None` to reject the placement before collision, world mutation
or item consumption. Invalid IDs and callback panics reject rather than falling
back to the default state. Existing legacy placement callbacks are unchanged.

Optional exact-state face support flags are down, up, north, south, west, east
in bits 0–5 and down/up center support in bits 6–7. They affect native pane/wall
connections and sturdy-face queries independently of the collision/outline boxes
registered in `State`. For waterloggable shapes, stage corresponding dry/wet
states with matching physical fluid flags, set water-fill eligibility for each
state, and opt into water ticks on wet neighbor-shape updates. A dry state
without a wet counterpart cannot accept water even when its override allows it.
The mod chooses the result of a same-block merge (including whether it remains
wet). These native server properties do not establish stock-client collision or
render-model parity; validate those separately. Custom copper families preserve
exact raw property maps on matching state transitions, including non-vanilla
enum values.

A block with a native lower placement selector can call
`content::placement::require_double_height()` to add a read-only upper selector
at offset 32 of the placement table. The selector receives the world, lower
position, chosen lower state and upper state preimage. Return an upper state
for the same block. No result rejects the placement. Native Java placement
authorizes both cells, checks their loaded preimages and the original placing
hand, then commits the pair and its one-item debit. Other placement paths
decline a registered pair until they can provide the same participants.

### Explicit admitted cell placement (`moddedmc:admitted_cell_placement`)

Require `multi_entity_cas::require_admitted_placement()` (v1) when a mod
selects an explicit placement plan, for example restoring a carried storage
group. `AdmittedCellPlacement::place` accepts 1-41 exact physical slot edits,
1-8 distinct loaded cells and an optional exact persisted archive edit, using
the same preimages and replacement images as journaled multi-cell placement.
Each cell must initially be replaceable and have no block entity. The caller
chooses the destinations and owns item accounting and additional gameplay
conditions. The host checks native build permissions, spawn protection,
build bounds and world border for every destination. Protected source states
are refused. A protected destination requires an exact, changed archive edit
registered by the same mod that owns the block. Mixing protected destinations
from different owners fails the entire plan.

The nonzero `collision_mask` selects which cells need native placement
obstruction checks. Bit i corresponds to cell i in the plan. Bits outside
the plan are invalid. This supports both groups that check every cell and
groups whose original placement only checks their primary cell. The host
holds the relevant native entity-position checkpoints and world-border
guard through the exact cell, slot and archive journal decision. A stale,
invalid, obstructed or contended plan returns false without committing.
Existing `multi_entity_cas` v2 placement retains its behavior. See `tests/scenarios/host-admitted-cell-placement.txt`.

V2 adds `multi_entity_cas::require_archived_pickup()?.remove(...)`.
Return a custom group to inventory using one decision for one to eight exact cells,
player slots and a changed, existing archive owned by the same mod as every
cell. The server checks player reach, build limits, protection, state, block
entity incarnation and NBT. Each cell returns to air or its water source.
The mod accounts for returned stacks. No world drops are produced.
Archive-free removal still refuses protected cells.

V3 adds `multi_entity_cas::require_plain_placement()?.place(...)` for a
single plain vanilla destination. Supply loaded before and exact after
states and a native face hint. Normal native player admission and block
item planning must produce that exact one-cell plan. The result must be a
dry vanilla full cube with no block entity; fluids, slabs, protected or
nonreplaceable cells, and different native results are refused. In Survival
the matching block item is paid exactly once from main inventory and any
guard is a separate unchanged hotbar item. In Creative the unchanged
hotbar guard is required and no payment is taken. Native collision and
world-border checks hold through settlement. This is not an arbitrary
block-state writer and does not re-invoke the player click observer.

The Rust SDK exposes them through `moddedmc_api::content`, `moddedmc_api::items`, `moddedmc_api::stacks`, `moddedmc_api::interaction`, `moddedmc_api::effects`, `moddedmc_api::mobs` and `moddedmc_api::mob_ai`. See `mods/create` for registration, placement, loading saved NBT and processing batches, and `mods/saints-dragons` for mob types.

Native carrier goal control is an optional append-only ABI 1 suffix at
`HostApi::mob_goal_control` (offset 152 on 64-bit hosts). Call
`mob_ai::require_goal_control()` during startup to check both the host and
table sizes. Older hosts still serve all existing named interfaces.

`HostApi::actor_path_malus` (offset 160 on 64-bit hosts) returns the actor's
native navigation malus at block coordinates in its own world. Negative values
are blocked, zero is preferred and positive values penalize the path. NaN means
the actor has no navigation or the value is unavailable. The SDK's
`Entity::path_malus(Pos)` returns None for that case or an older host whose
table ends before this field.

| Operation | Contract |
| --- | --- |
| `add(mob, kind, priority, speed, target_type)` | Add a native goal to a registered mod mob. Lower priority numbers take precedence. `SWIM`, `LOOK_AROUND`, `LOOK_AT_ENTITY`, `MELEE_ATTACK`, `WANDER`, `LEAP_AT_TARGET`, `ESCAPE_DANGER`, `FOLLOW_PARENT`, `RANDOM_SWIMMING`, `MOVE_TOWARDS_RESTRICTION` and `ZOMBIE_ATTACK` use the ordinary selector; `REVENGE` and `ACTIVE_TARGET` use the target selector. Speed is a positive finite movement multiplier (vertical impulse for leap); random swimming uses a 40-tick interval. Active target accepts a vanilla entity type or empty for any attackable target. `LOOK_AT_ENTITY` requires a vanilla entity type and uses speed as the look range, with vanilla 0.02 chance and normal eye targeting. Other parameters are ignored. Older hosts may reject newer goal kinds. |
| `remove(mob, kind, priority)` | Retire all native goals of the specified class and priority, or all priorities with -1. Returns the number removed. |
| `clear(mob, targets)` | Retire all native goals in the ordinary or target selector. Registered mod callbacks survive; running native goals stop through Pumpkin's scheduler lifecycle. |
| `set_target(world, mob, id)`, `target(mob)` | Set a valid loaded attack target in the mob's own world, respecting Pumpkin target events, or clear with -1. Read returns the current valid target id or -1. |
| `on_target_changed(reg, kind, callback)` | Register one observer per mod mob type. Called synchronously after an explicit target identity change is committed, with previous and new ids (-1 for absent). No callback for an unchanged target. References are borrowed; changes caused by the callback may trigger another notification. |
| `target_predicates(mob, id)` | Returns the native `native_target_predicate` bits: valid living candidate, can attack, melee reach, within home, invisible, persistent anger towards candidate, line of sight. Zero for an absent or invalid candidate. Last-hurt id and timestamp remain available through `MobAiExtension::Combat`. |

Native goal edits affect the live mob; repeat them on a newly loaded carrier if
needed. Native target eligibility and lifecycle remain in Pumpkin. A target that
becomes invalid without a setter call is filtered by the read operation; the
observer reports committed setter changes rather than polling entity validity.

`MobAi::start_target_goal` runs admission and start synchronously for a registered
TARGET-only callback goal. Require `MobAiExtension::ImmediateTargetGoal`. The
selector checks priority, allowed interruption and control ownership, and
rejects a dead or NoAI mob, an already running goal or a busy selector.
The goal still chooses and commits its target in its callbacks.

The entities v1 suffix reads native carrier class and pose through
`Entity::is_animal` (byte 792), `Entity::is_enemy` (byte 800) and
`Entity::is_crouching` (byte 808). Animal uses the native Animal implementation
Stable seat occupants are at byte 776 and the native controlling passenger is at byte 784. Native Animal, Enemy, and crouching-pose queries follow at bytes 792, 800, and 808. The equine queries identify and control native abstract horses. The arrow-hit operation sends the native feedback to the shooter after an accepted player hit. Animal uses the native Animal implementation
and Enemy uses the native targeting class. Crouching reads the live pose,
which can differ from the sneak input flag. These methods return None on
older hosts. A logical species may have a different class from its carrier.

### Ground item pickup across cells (`moddedmc:ground_item_cells` v1)

Call `compare(world, entity, cells, cell_count, key, stack, count, expected, replacement)` to settle one pickup.
Commit one exact ground item debit, an initialized archive change and 1 to 8 distinct loaded custom block entities in one journal decision. Use `stacks::require_ground_item_cells()` and `multi_entity_cas::Participant`. Each cell must match its state, incarnation and complete saved NBT in the source world. Unchanged cells remain pinned as guards even if all replacements are unchanged. Stale, duplicate or unavailable cells and nested external checkpoints reject before debit. Recovery replays changed cells, the archive and the ground entity together. The caller owns item accounting.

Version 2 adds `compare_contact` with the same arguments. Use `stacks::require_ground_item_contact()` only after checking physical contact with the collecting block. This path admits the never-pickup delay and preserves it on any remainder. Remote collection still uses the v1 operation, which rejects that delay.

V3 also accepts a fully discarded offer with one exact unchanged member and a read-only present canonical archive. Use `stacks::require_ground_archive_debit()` for the owned finite-delay scan and `stacks::require_ground_contact_archive_debit()` for actual intersection with the member. The caller still admits the resource and count. The host rechecks the physical owner tick, member incarnation and archive namespace, and compares the archive under the existing save fence without rewriting it. The contact path tests the live native item box while the entity is fenced; it does not grant a remote scan permission to consume the never-pickup sentinel. V1 and V2 are unchanged.

### Mixed processing inputs (`moddedmc:mixed_item_batch` v1)

In a serial world tick, a single ordinary Barrel, Chest or Trapped Chest accepts a complete batch through one face together with the connected content block's actual state change. Each positive credit names a distinct logical slot, its exact preimage and the full component-bearing stack being added. All content participants must belong to the module executing the tick. The Host pins the native inventory, checks sided acceptance and capacity, and commits the batch and all participant changes together. When the caller requests an empty machine, all 27 slots must still be empty at commit, including those not receiving a credit. An unloaded, double or unopened loot chest, stale slot, invalid face, or refused input transfers nothing. Do not retry a rejected batch with successive single-slot writes. Single-slot and linked archive services are independently negotiated and unchanged.

Use `containers::require_paired_mixed_item_batch()` for v2. It also accepts either side of one real reciprocal ordinary or trapped double chest as a single 54-slot receiver, with the native right half followed by the left. A full incoming vector uses one decision and all 54 slots must pass an Empty lock. Both halves stay pinned; a broken, unloaded or unopened peer refuses without paying either half. Version 1 and the separate transfer/debit contracts are unchanged.

### Guarded native archive transfers (`moddedmc:guarded_archive_transfer` v1 / v2)

Use `containers::require_guarded_archive_transfer()` for a placed inventory whose contents live in saved data. `compare_at` journals one exact native slot change and one changed archive together. The loaded carrier must match its state, incarnation and complete NBT and stays unchanged. The caller accounts for the moved stack in the archive and supplies the complete slot preimage (empty bytes for an empty slot). Set `insert` to credit the native slot, or clear it to debit the slot. Native inventory and side rules match mixed item transfer v3.

Use the journaled hopper callback for hopper and dropper requests. A successful call settles both ends. Stale, unavailable or duplicate participants, invalid stacks, unchanged archives and nested external checkpoints reject before either end changes. Recovery replays the slot and archive together.

The optional v2 `compare_carrier_at` additionally accepts a reciprocal right/left pair of the same registered content block. Supply its canonical right half first and the physical left second, including each full before-image and incarnation. Both cells must still be loaded, have the same profile and facing, and belong to the module holding the existing archive key. Their waterlogged properties may differ. The native inventory still accounts for one ordinary stack delta, the archive changes once, and neither guard is written. A v1 Host refuses the two-guard case; it remains valid for ordinary one-cell transfers. This is not a generic write to two blocks or an item-destruction operation.

### Guarded native item consumption (`moddedmc:guarded_item_debit` v1)

The call takes the same arguments as mixed item transfer v2 and only accepts extraction.
Require `containers::require_guarded_item_debit()` when a rule deliberately consumes items, including a voiding filter. Compare the entire native slot and 1 to 8 distinct loaded content preimages under the same checkpoint. All content cells may remain unchanged. The native debit and any changed cells use one durable decision. Insertion, stale preimages, unavailable participants and duplicate positions reject. Regular mixed transfers still require a content change.

Version 2 additionally exposes `containers::require_guarded_archive_debit`.
The caller deliberately disposes of an exact native offer during the real
direct Hopper transfer or the owning serial tick beside the payer. All
member cells are read-only. A present owner archive must match both the
current and durable revisions, with no unresolved overlapping transaction.
The native slot debit is the only journal edit; the witness cannot credit,
replace or erase an archive.

### Connectionless player (`moddedmc:connectionless_player` v1)

A mod can create an owned survival action context for a loaded world, giving it
a stable, non-player UUID and display name. The context never joins the player
list, acquires a chunk ticket, creates a tracked player entity or writes player
data. The SDK `connectionless_player::Actor` releases the context on drop.
Keep its handle only while the corresponding machine is loaded; recreate it
with the same persisted identity after loading. An identity cannot be leased
twice concurrently or match an online player.

`perform` borrows the current main-hand stack (canonical saved stack NBT, or
empty bytes), finite eye position and rotation, and a typed action: block use
with face and local hit cursor, item use, entity interaction or attack by
runtime ID, native block destroy progress with explicit elapsed ticks (zero
dispatches a left click without destroy progress), or
cancel. Native actions fire their existing events, use survival restrictions,
and retain the native tool, enchantment and damage calculations. The caller
chooses its target, cadence and XP policy. A cancel or handle release clears any
outstanding break animation. The actor opens no menus.

Return zero means validation or acquisition failed before dispatch. A dispatched
action returns rejected, pass or applied, emits the resulting main hand at sink
key zero (including an empty hand), exact non-hand remainder and captured
synchronous native item drops at positive keys, and the captured native XP
amount. The caller must commit these outputs to its own inventory/world and
save the inventory independently. Outputs are scoped to the calling simulation
thread and world; unrelated background drops remain in the world. The table
does not model delayed, asynchronous effects as captured synchronous outputs.
For item-use callbacks that return no native result, applied means the use was
dispatched without cancellation, not a guarantee that a block or item changed.

### Recipe selection (`moddedmc:recipe_selection` v1)

`selected_recipe(player, out)`: The effective recipe definition ID in the active 2×2 or 3×3 crafting, Crafter, smithing, furnace, blast furnace or smoker menu, including its default match. The sink receives one UTF-8 ID at key zero, using the same identities as the crafting choice enumeration. No match, missing identity, unsupported menu, spectator, replaced machine or a changed recipe catalog returns false without emitting an ID. This query does not select or consume a recipe. SDK: `recipe_selection::require()` and `RecipeSelection::selected_recipe()`.

### Native goals for registered mobs (`moddedmc:mob_goals` v1 and v2)

The independent v2 table is available through `mob_ai::require_timed_goals()`.
It has a size at offset 0, `add_target` at 8 and `add_stroll` at 16 (24 bytes
on 64-bit hosts). Each borrows a live registry and registered species ID.
Goals attach to fresh and restored mobs. Use the v1 table for the other goals.

- `add_target(reg, kind, priority: u8, target, interval: u16, visible: bool, reachable: bool)`
  installs the native nearest-target goal for an exact vanilla mob or player
  ID. Logical mobs sharing its carrier do not match. The species' active
  filter applies during selection and tracking. Zero checks every selector
  pass. Other intervals are reciprocal search chances in game ticks.
- `add_stroll(reg, kind, priority: u8, speed: f64, interval: i32)` installs a
  navigation goal with a positive finite speed and positive interval in game
  ticks. It retains registration order among other navigation goals.

Use `mob_ai::require_goals()?` and `MobGoals::add(reg, kind, priority, goal)`
during registration. The species must already be registered. Every fresh or
restored instance gets its own native goal after carrier goal replacement.
Lower priorities run first. The regular selectors arbitrate controls and
interruption. No callback or per-tick poll is needed.

The table has a size at offset 0 and `add(reg, kind, definition)` at offset 8
(16 bytes total on 64-bit hosts). `NativeGoalDefinition` is 40 bytes.
Its fields are `goal` (u32 at 0), `priority` (u8 at 4), `option` (bool at 5),
`speed` (f64 at 8), `distance` (f32 at 16), `stop_distance` (f32 at 20)
and `target` (borrowed Str at 24). Use zero or empty values for unused fields.

| Goal | Parameters |
| --- | --- |
| Swim (0), look around (3), sit when ordered (16) | None |
| Melee attack (1) | Speed and long memory in option |
| Leap at target (4) | Upward motion in distance |
| Revenge (5) | Alert allies in option |
| Look at entity (12) | Vanilla target ID and range in distance |
| Follow owner (17) | Speed, start distance and stop distance |
| Beg (18) | Range in distance |
| Owner hurt by target (19), owner hurt target (20) | None |
| Untamed target (21) | Vanilla target ID or empty for all mobs except players. Option requests line of sight. The species' active target filter applies. |
| Try to find water (23) | None. A grounded mob outside water directs its move control toward the first water block within two blocks horizontally and up to two below its feet. |

Speeds, ranges and leap motion must be finite and positive. The follow stop
distance must be finite, nonnegative and less than the start distance.
Unknown classes and invalid required parameters fail registration. Use a
carrier with the matching native capabilities, such as a tamable animal for
sitting. The registration does not give the mob an owner or tame it.

### Mob steering (`moddedmc:mob_steering` v1)

`mob_ai::require_steering()` provides `set_speed(mob, speed)`. A custom
movement controller can set the speed and forward travel input together
before the native travel step. The host accepts finite speeds from 0 to
64 for registered mobs. Invalid actors and inputs return false without
changing either value.

`smooth_swimming(reg, kind, control)` installs a native smooth swimming
controller on each spawn and reload. The 20-byte `SmoothSwimming` struct
contains two i32 turn limits in degrees (0 to 180), two finite f32 speed
multipliers (water and land, 0 to 8), and a bool for gravity. The host
rejects invalid parameters, unknown kinds and duplicate registrations.
The table is 24 bytes on 64-bit hosts with size at 0, `set_speed` at 8
and `smooth_swimming` at 16.

The independent v2 table has a size at offset 0 and
`aquatic(reg, kind, speed: f32, yaw_limit: f32, lava: bool)` at 8
(16 bytes on 64-bit hosts). Use `mob_ai::require_aquatic_steering()?.register`
for a species that always uses an aquatic move control. The host installs a
fresh control on spawn and load before the first goal can set a target.
Speed must be greater than zero and at most 8. Yaw is in degrees from 0
through 180. Both must be finite. The lava flag enables buoyancy in lava.
Only one controller can be staged per species in a registration, including
the v1 smooth controller. For species that switch controllers during play,
use the existing per-instance `set_aquatic_control` at each transition.

The independent v3 table has a size at offset 0 and `ground(reg, kind)`
at 8 (16 bytes on 64-bit hosts). Use `mob_ai::require_ground_steering()?.register`
for a walker that would inherit special flight or other carrier movement.
The engine installs ordinary move control on spawn and load, uses the gravity
attribute, and falls back to living travel. Explicit travel and control callbacks
still take precedence. This does not change navigation, goals or fall damage.
Only the registering mod can select ground steering. Duplicate registrations
and combinations with the v1 or v2 swimming controllers are rejected.

The same host supports `MobNavigator::RegisteredFluidSwimmer` (7) in
`configure_navigator` and `set_navigator`. This profile allows water,
breaching and collision-free registered fluids with `can_swim` enabled.
Lava is blocked. Existing profiles retain their original fluid rules.

`MobNavigator::AmphibiousSwimmer` (8) follows swimming waypoints on a
shallow-preferring amphibious path. It accepts random destinations above
non-air blocks, including open water, and has zero water path penalty.
Pass it to `configure_navigator` at registration before using it with
`set_navigator`. Older hosts reject the unknown profile.

### Per-instance goals for registered mobs (`moddedmc:mob_goals` v3)

Use `mob_ai::require_stateful_goals()?.add::<G>(reg, &goal)` during registration,
handling lookup and registration errors separately. Implement
`mob_ai::StatefulGoal` for a `Default + Send + Sync + 'static` type. The SDK
requires the world and entity tables. Each selector entry gets a fresh
instance on spawn or load. Stop and restart preserve its fields. Put counters,
destinations and other temporary values here. Keep persistent facts such as
taming and inventory in entity data.

The independent table has size at 0 and `add(reg, kind, key: u64, priority: u8,
controls: u32, factory)` at 8 (16 bytes total on 64-bit hosts). Registration
borrows the species ID and copies the factory. Already registered logical
species and the existing `goal_control` flags are required. Stateful and shared
callbacks run in registration order at the same priority in the same selector.
The debug key never identifies an allocation.

`GoalFactory` is 24 bytes on 64-bit hosts. Its three C function pointers are
`create()` at 0, `call(state, phase, world, mob)` at 8 and `destroy(state)` at
16. The mod allocates and frees its own opaque state. A null creation result
skips that entry. The selector owns each successful allocation exclusively.
It can move between tick workers and borrows the state, world and entity
synchronously for each phase. Only the can-start and continuation results
are used. Dropping the selector entry returns its allocation once, even if
it never started. Creation and destruction must work without world access.

### Registered cloud groups

The appended Effects v1 `spawn_registered_cloud_group` field is
availability-checked with `Effects::require_registered_cloud_group`. It
combines one to eight distinct named non-instantaneous effects with one
physical shrinking radius, application schedule and native actor. The
stock appearance is either the selected effect color, Squid Ink, or Glow
Squid Ink, never arbitrary packet data. The native save reopens the
effect group and elapsed radius together; existing single-effect saves
and calls remain valid. A missing destination chunk is never loaded.

### Logical family retaliation

A staged `NativeGoal::FamilyRevenge` uses the ordinary native Revenge
selector plus an opt-in, bounded list of registered logical mob IDs. ABI
callers provide two to eight distinct IDs in the definition's
comma-separated target field, including the source species. No vanilla
carrier ID is permitted. The hurt mob must first accept its actual
attacker, and idle admitted peers within the native follow-range box
receive the ordinary nearby-retaliation target reason. Existing
carrier-family and unalerted Revenge goals are unchanged.

### Native directional mob queries

Require the `MobAiExtension::DirectionalSensing` v1 suffix before using its
two appended calls. `random_ground_toward` uses the native mob's navigation
sampler and walk preferences, a bounded horizontal and vertical distance,
and a finite horizontal half-angle from zero to pi. Like the existing
`random_ground_away`, its returned cell must already be loaded. Neither
operation changes the mob's path. `eye_visibility` checks native visual
occlusion between the exact two borrowed eyes in the same world, including
players; the caller still supplies any facing or gaze test.

### Global mob target veto

`moddedmc:mob_target_veto` v1 is a named table (16 bytes on 64-bit hosts;
`register` at byte 8). Require it with `mob_ai::require_target_veto()`, alongside
the world and entities interfaces, and register one callback per mod with
`TargetVeto::register`. Registration is staged and published only when the
mod's registration succeeds.

The callback receives the borrowed world, attacking mob, proposed target and
`abi::target_reason` code before the native target is committed, including
vanilla mobs, native target and retaliation goals, Brain target acquisition and
mod target setters. All filters must allow the change; false retains the old
target (or none), and no committed-change observer fires for a denial.
Clearing or refreshing the same target does not call the filter. Direct setters
without a native reason use UNKNOWN. Callbacks must be synchronous and read-only;
do not mutate entities, change targets or reenter AI. Borrowed handles expire
when the callback returns. An SDK panic or missing borrowed context allows the
change. Without any successful registrations the engine does not install the hook.

The appended active-target filter at byte 16 extends the table to 24 bytes.
Require it with `TargetVeto::require_active_filter()` and register it with
`register_active_filter` with a registered mob kind. It runs for each eligible proactive candidate before
nearest-target selection and for the current target of a running proactive goal.
A denial skips the candidate or ends the goal. Revenge and direct assignment
retain their existing rules. The filter is synchronous and read-only.

## Item display alternatives (`moddedmc:item_display_alternatives` v1)

Call `stacks::require_item_display_alternatives()` and use `decorate` to copy
a saved stack with an alternate pose for a fixed transient item display.
A supporting client uses the alternate pose when its namespaced preference is
disabled. The preference defaults to enabled. Use the decorated copy as the
display stack and keep the original for inventory transactions.

The `minecraft:custom_data` entry `moddedmc:item_display_alternative` contains
`preference`, `translation`, `left_rotation`, `scale` and `context`.
`translation` offsets the display origin in world axes by up to 16 blocks per
axis. `left_rotation` replaces the rotation with a unit XYZW quaternion.
`scale` sets a uniform scale from 0 through 64. `context` uses vanilla item
display context IDs.

## Native registered-effect cloud

Negotiate `Effects::require_registered_cloud()` before spawning a single native
area-effect cloud for an already registered, non-instantaneous effect. The
bounded `RegisteredCloudSpec` sets the stock cue color, native duration and
amplifier, lifetime, wait, reapplication period and radius. The actor shrinks
over its lifetime, scans its loaded footprint at the native five-tick interval,
applies the full duration with itself as source, and saves its effect identity,
age and radius across reload. The effect is non-ambient with visible particles
and icon, and does not blend. Invalid or missing definitions fail closed.
The caller supplies gameplay authority; this is not a dropped-item damage
callback and does not promise a mod-specific particle.

## Native brewing (`moddedmc:brewing` v1)

`moddedmc:brewing` v1 is a 24-byte table with `add_recipe` at byte 8 and
`add_named_effect` at byte 16. Use `brewing::require()` during mod startup.
Recipes accept two saved one-item NBT stacks and a reagent item ID. Matching uses
the input item and all its effective components, ignoring stack count. The recipe
runs after stock brewing and before dynamic datapack recipes. The native stand
handles the brew timer, fuel, inventory admission, reagent use and remainder.
Registrations are staged before worlds open and duplicate matches are rejected
when item IDs are installed.

A mod may bind one native effect to each PotionContents `custom_name` starting
with its mod ID and a dot. Use that name and the appropriate custom color in the
recipe's potion output. Drinking, splash, lingering and arrow paths all read the
registered effect and use native duration rules. This representation needs no
custom effect registry ID on the wire.

Brewing v2 independently negotiates a 16-byte read-only table using
`brewing::require_matching()`. Its `vanilla_result(world, input, reagent, out)`
reads complete saved native stacks and returns the winning saved output at key 0,
using the same built-in rows as the placed stand. It never returns a registered or dynamic recipe.
This preview does not mutate items, consume fuel, fire the brew event, or admit
an otherwise invalid inventory operation. Callers own their machine-specific
recipe eligibility and must re-evaluate against live inputs before payment.

### Registered native brewing (`moddedmc:registered_brewing` v1)

`brewing::require_registered()` independently negotiates
`moddedmc:registered_brewing` v1. Its `result` uses the same bounded stack
and sink contract, but consults only the explicitly installed native recipe
registry. The input item and all components must match, and the reagent
matches by ID; counts are not debited. A machine that accepts both sources
should prefer an eligible stock result. Dynamic recipes, world events and
inventory mutation are out of scope.

## Remote entity view (`moddedmc:remote_view` v1)

The `moddedmc:remote_view` v1 service sends a companion camera attachment to a
same-world player without changing their server position or game mode. Only the
player attached to a live lease can submit input for it. Mods start and end a
lease against the same subject and poll `input` for bounded look angles and the
client's aimed entity ID. Validate range, line of sight and interaction with the
aimed entity before acting. The host ends the lease on death, dimension changes,
disconnect, target removal or two seconds without input.

## Borrowed Java camera (`moddedmc:borrowed_camera` v1)

An opt-in lease projects the same-world subject through stock Java, not the
engine's moving spectator camera. It does not teleport the viewer or change
their game mode. A viewer may hold only one lease; companion Remote View stays
on its own input protocol and cannot replace a borrowed view. Renew against
the two exact live actors with `movement_keys`; this reports native WASD/jump
state, not a new client-authored target. Ending restores the viewer's own view.
Death, disconnect, dimension/target changes or two seconds without renewal
close it without carrying a camera across worlds.

## Firework payload damage

The appended `projectile_world` v2 `firework_payload` call at byte 64 applies native
firework damage from a loaded source entity using the supplied stack's
`minecraft:fireworks` explosions. The two optional source IDs identify the
causing entity and the attached entity. The attached entity receives full damage.
The v2 `clear_piercing` operation at byte 72 resets native arrow or trident
piercing. The SDK checks the v2 table size before using this slot.
Other living entities within five blocks use the native distance falloff and
collider visibility checks. The caller owns the projectile and its visuals.

## Scheduled native block ticks (`moddedmc:block_ticks` v1)

`moddedmc:block_ticks` v1 schedules the callback installed on a staged custom
block by `BlockTicks::register::<B>`. The optional `ScheduledBlock::PLACED`
callback runs when the block type changes to that block, after the new state
is present. Falling blocks and native sliding doors keep their own scheduler
behavior and cannot register this callback. `schedule(world, position, delay)`
uses the native chunk queue with normal priority and accepts 0 through
`i32::MAX` ticks in a loaded chunk. The optional `schedule_with_priority`
field at offset 32 accepts native priorities from `-3` (extremely high) to
`3` (extremely low). Use `BlockTicks::require_priority` to negotiate it.
A pending tick for the same position and block type retains its deadline
and priority. Saves keep the remaining delay. Due callbacks run synchronously
in priority and scheduling order with the current block state if the block
type still matches. World handles are borrowed for one call.

`ScheduledBlock::NEIGHBOR_CHANGED` installs a synchronous neighbor-change
callback on a block registered for scheduled ticks. Require the appended
`register_neighbor` entry with `BlockTicks::require_neighbor()` during startup.
The callback receives the live block state and may update it or schedule a tick.
Shape updates still use the independent `Content::on_neighbor_shape` callback.

## Mining overflow (`moddedmc:mining_overflow` v1)

`MiningOverflow::register(reg, item, slots)` enables native overflow for a custom
item staged by the same mod. Slot count must be in 1 through 54. A player mining
with this item and a completely occupied main inventory first fills compatible
existing stacks and then saves remaining native rolled drops in the tool's
`minecraft:container` component. Normal loot and experience still run. Every
third player tick can return contents to available main inventory slots. Native
durability breakage and dropped-item destruction spill the saved contents.

## Registered world liquids

Stage the filled item with `items::Items::add_item` before calling `NativeFluids::register`. The host stages the
named block with vanilla liquid `level` values 0 through 15. Level 0 is a source, levels 1 through 7
represent amounts 7 through 1, and levels 8 through 15 contain falling fluid. Its bucket and
dispenser interactions place or collect whole sources. The shared sided fluid service exposes
a source as 1000 mB and a flowing cell of that family as an empty slot that accepts a full source.

`NativeFluidProperties` supplies a tick delay of 1 to 255, level decrease of 1 to 8,
slope distance of 0 to 8, source conversion, blast resistance and an RGB tint. Density and viscosity are metadata.
The still and flow sprite IDs reference texture resources without file extensions. The pack
renders translucent flat surfaces by level, with animated textures when the assets supply
animation metadata. The companion uses an empty collision and outline shape for the carrier.
The liquid block can use the existing block-fire registration interface.

`NativeFluids::register` and the v1 table keep their original layout and behavior. Mods that
need entity physics or placement effects call `require_placement()` and register a
`NativeFluidDefinitionV2` through the appended `FluidWorldV1Placement` table, which extends the
bucket-vaporize table. A fluid uses either `set_bucket_vaporize` or a v2 placement callback, not both.
Its `NativeFluidPropertiesV2` embeds the complete v1 properties and adds block light level,
fall-distance modifier, entity push/swim/drowning flags, and the experience-vaporization metadata.
Light level must be 0 through 15 and the fall-distance modifier 0 through 1; an entity in several
fluids uses the smallest modifier, and 0 resets its fall distance. Fluids registered through v1
keep their water-like behavior: zero light, a fall modifier of 0, swimming and pushing, and no
drowning.

The optional placement callback returns a pure `NativeFluidPlacementPlan`. The host invokes it
twice with the same target, offered millibuckets, placement source and optional player, and
requires identical results before committing anything. `PASS` places a normal source block and
requires exactly 1000 mB. `HANDLED` consumes exactly the offered amount, skips source-block
placement, and lets the host spawn the requested experience orbs and play the requested sound.
`REFUSE` accepts zero and leaves the target untouched. A partial acceptance is refused. A fluid
with `experience_vaporize_on_placement` set must provide a callback; the callback can return
`PASS` when its configuration disables vaporization so normal flowing and bucket collection
continue to work. The direct `NativeFluidPlacement::place` operation uses the same path as player
bucket and dispenser placement. Simulation validates the target and callback result without
changing blocks, inventory, sounds or entities.

## Resident fluid reactions (`moddedmc:fluid_reactions` v1)

`fluid_world::require_reactions()` registers a directional
`(resident source ID, neighboring source ID, product block ID)` rule.
At least one entry must be the package's registered native fluid; the other
can be another of its native fluids or vanilla water/lava. The same family
matches source and flowing states. Placement and neighbor updates inspect
loaded neighbors above, north, south, west and east, in that order. The
first matched rule replaces only the resident with the product's default block
state and emits the native mix effect. The existing vanilla lava rules take
precedence on each face. A waterlogged solid can be a neighbor, never a
resident. Nothing is scanned or changed when no package registers a rule or callback.

A package can also register `ResidentFluid::after_update` for its own fluid.
That callback receives the original loaded position even if the fluid was
consumed by a reaction, so Acid can corrode the same horizontal neighbors
after mixing. It does not intercept bucket payment or world loading.

Version 2 adds `register_by_state` (SDK: `fluid_world::require_reaction_variants()`):
one directed rule can choose one default product for a resident source and
another for a flowing member of that same family. The original v1 registration
still uses one product for both states. The neighboring fluid's level never
selects the product. Create uses this for Obsidian from source Lava, versus
Limestone or Scoria from flowing Lava next to its two food liquids.

## Paired player slots (`moddedmc:player_pair_slots` v1)

`compare(world, first, first_edit, second, second_edit)` compares and replaces one main-inventory or offhand slot for each of two distinct players in the same world. Each edit supplies the exact saved stack before and after the change. Both replacements share one journal decision. The SDK entry point is `player_transactions::require_player_pair_slots`.

## Cross-world paired player slots (`moddedmc:cross_world_player_pair_slots` v1)

`compare(first_world, first, first_edit, second_world, second, second_edit)`
accepts two distinct live players in their respective loaded worlds. Both
worlds must belong to the same live server and save root. It uses the same
exact saved-slot preimage checks and single recoverable journal decision as
the same-world interface, with empty bytes representing an empty slot. A
stale preimage, unavailable player, incompatible save, or active staged hand
use rejects the operation without publishing either inventory replacement.
The SDK entry point is `player_transactions::require_cross_world_player_pair_slots`.

## Menu layout (`moddedmc:menu_layout` v1)

`show` sends the same vanilla multi-action dialog as `Player::show_menu` with an
explicit column count and button width in pixels. Existing callbacks keep their
action IDs. The SDK's `Player::show_menu_with_layout` uses the default layout
when the host lacks the interface.

## Player item transactions during block use

`player_item_transaction` compare operations can also run inside a single
non-nested content block `useItemOn` callback. A changed held slot must match
both the live slot and the callback's staged stack, including its count and
components; the selected slot must still be the same. After a successful held
slot commit, the callback stack reflects the committed replacement, the action
is consumed, and the engine does not write back a stale copy. Further changes
to that hand in the callback must use another exact transaction; direct stack
mutation, held-block placement and the callback's give helper are refused.
Item-on-block callbacks (including pre-use) may edit slots disjoint from both
hands, provided the selected slot has not changed. Other borrowed-hand phases,
nested hand callbacks, `atomic_give` and actor transactions retain their
fail-closed policy.

## Copper weathering (`moddedmc:weathering_copper` v1)

`register(reg, ids)` accepts eight distinct IDs of blocks already staged by the same mod:
unaffected, exposed, weathered and oxidized, followed by their waxed equivalents. All
eight must have the same state selectors, use the default content entity, and have no
mod-defined random tick. Unwaxed blocks participate in vanilla oxidation and
lightning cleaning with vanilla copper. Honeycomb and axes use the vanilla waxing,
scraping and unwaxing paths, preserving matching state properties. The family is
rebuilt from the registration before each world opens.

`BlockPhysics::set_landing_bounce` sets separate vertical restitution for living and nonliving entities. Both coefficients must be in [0, 1]. Sneaking suppresses rebound; the registered fall-damage rules remain separate. The Host includes the living value in the logical shape catalog, so the unmodified game with Companion predicts the same local-player landing without affecting unregistered carriers. Require `require_landing_bounce` before registering it.

Use the `moddedmc:pathfinding_rails` block tag only when an original block returns the native Rail path type for mobs. It changes cached land navigation, not minecart tracks, placement or connection tags.

## Item defaults (`moddedmc:item_defaults` v1)

`moddedmc:items` v1 appends `crafting_remainder(Reg, Str, Str) -> i32`.
Set the remainder of an already staged standalone item to a known non-air
vanilla or registered custom item ID. Unknown items and duplicate declarations
fail. Each consumed crafting ingredient returns one remainder using native
crafting-grid handling. Omission leaves custom items without a remainder.
Require `Items::require_crafting_remainder()` at startup. The original
unversioned item-definition pointer layout is unchanged for existing packages.

This pre-world interface starts with its byte size and exposes
`add_item(Reg, *const ContentItemDefinition, Str) -> i32`. The last argument
is named-root binary `ItemStack` NBT for one item of the declared vanilla
carrier. Explicit persistent components in the NBT override the carrier's
defaults. The host rejects component removals. Explicit per-stack changes still
apply, and the Java wire stack includes the default overrides so the client
receives the same tool and durability values. Use `items::require_defaults()`
at startup to require the interface.

The appended `add_item_with_removals(Reg, *const ContentItemDefinition, Str)`
entry additionally accepts explicit component removals (for example,
`"!minecraft:cooking_fuel": {}` in the stack's components compound).
Removed carrier defaults are absent from native items and projected as
removals on the Java wire stack. Explicit per-stack changes still take
precedence. Item model removal is rejected. Use
`items::require_defaults_with_removals()` to require this extension;
the original add-item and block-default entries retain their behavior.

Registered custom status effects can be declared in the native
`minecraft:consumable` component's `on_consume_effects` list. An `apply_effects`
compound contains `probability` (float) and an `effects` list of compounds with
`id` (registered namespaced string), `duration` (int ticks), `amplifier` (int),
`ambient`, `show_particles`, and `show_icon` (byte booleans). The server retains
the full list in persistent item data, applies it on successful native
consumption, and uses native effect stacking, expiry and removal. A canceled
use or a mismatched held stack does not apply the effects. Stock Java clients
receive only vanilla effects and their matching component checksum; groups
containing exclusively server-only effects are omitted. The full server-side
stack remains authoritative, including in inventory moves and save/reload.

The appended `set_block(Reg, Str, Str) -> i32` operates on an already
staged block owned by the caller. Pass a one-count `minecraft:paper`
named-root stack with explicit persistent components, since native block items
use the paper wire carrier. Its own registry ID, block placement mapping and
model remain unchanged. Unknown/foreign blocks, duplicate registration,
wrong carrier/count, invalid NBT, removals and item-model overrides fail.
Require `items::require_block_defaults()` during startup to reject older hosts.
Default components are inherited by unpatched stacks on the server and projected
onto the Java wire stack.

For a custom record, set `minecraft:jukebox_playable` to an inline song
definition and ship the same definition in `data/<namespace>/jukebox_song/`.
The song specifies `sound_event` (a compound containing `sound_id` and an optional
`range`), `description`, `length_in_seconds`, and `comparator_output`. The
matching datapack entry supplies the synced song ID for position-specific
jukebox playback and ejection. The host adds the referenced sound event and audio
to the resource pack and resolves description keys from the song namespace's
language files. Shipped definitions, audio and translations take precedence over
the local release jar. Audio and event references can use a different namespace.

### Effect breathing policy (`moddedmc:effect_breathing` v1)

`effects::require_breathing()` configures an effect staged by the calling
registry. `EFFECT_PREVENTS_AIR_RECOVERY` retains the signed native counter
when the breathing phase would replenish it; submerged depletion still
runs. `EFFECT_IMMUNE_TO_ORDINARY_CURES` preserves that effect through ordinary
consumable cures, not expiration or explicit removal. Other effects and
entities use their old breathing behavior.

`state` reads the actual living entity's signed air, maximum and natural
or effect-protected water breathing. `set_signed_air` accepts -20 through the
borrowed entity's maximum and updates the native counter (Java player air is
synchronized). No effect policy is attached to a vanilla or foreign definition.

## Native food and stuck movement

- `moddedmc:player_food` v1 appends `finish_consumable(EntityRef, Str, Sink) -> bool` at offset 16. It completes a detached single consumable on a live player or mob and emits the actual remainder at sink key zero. The caller owns the item debit and remainder. Invalid stacks and players who cannot eat the supplied food return false before effects. Require `interaction::require_consumable_finish()`.
- `moddedmc:player_food` v1 appends `finish_archive` at offset 24. Require `interaction::require_food_archive()`. The player must be live, the archive already durably saved, and the one-count food must pass native eating checks. The synchronous planner receives the canonical native remainder and returns its complete replacement archive with either accounted remainder or player inventory and deferred overflow. The archive debit, hunger, saturation, remainder and projected player effects commit together. Random teleport projects the accepted position and clears a mounted player's saved vehicle link in the same decision. Status-effect and teleport admission handlers run before settlement. Recovery applies the saved player state without rerunning those decisions. The planner must leave live state untouched. Native rejection, unsupported consume effects and failed persistence have distinct results. Startup recovery settles committed images before admitting the player.

- `interaction::require_durable_potion()` negotiates `moddedmc:player_food` v4.
  `finish_potion_archive` commits duration effects, instant healing and supported
  nonlethal instant damage to players with one exact saved archive edit on the serial world tick. The
  caller supplies the potion-to-bottle archive replacement or the unchanged
  creative archive. Native effect and healing vetoes determine the committed
  result. Lethal damage, instant damage to mobs, nonstandard potions and
  non-checkpointable targets are rejected before a debit. Client sound,
  statistics, advancements and game-event notifications run after settlement.
  Durability covers the participating files. Plugins own persistence for side
  effects they perform independently from the native result.
- `interaction::require_durable_consumable()` negotiates `moddedmc:player_food` v5.
  `describe_consumable` reports the native use time and exact noncreative
  remainder. `finish_consumable_archive` compares the complete saved archive
  and commits supported living effects and food balance with the archive debit.
  Splash potions report one tick and an empty remainder. The host journals
  publication of the fixed-impact projectile or the queued native action for
  teleport, instant damage and villager conversion before running its effects.
- `moddedmc:player_food` v1: `eat(EntityRef, u8, f32, bool, Str) -> bool`.
  SDK: `interaction::require_player_food()?.eat(player, nutrition,
  saturation_modifier, always_edible, custom_stat)`. Requires a borrowed
  live player entity. Uses native `can_eat` and `hunger_manager.eat`; the
  modifier is multiplied by twice the nutrition to yield saturation points.
  Food and saturation clamp to native limits and the health packet is sent.
  Optional custom stat identifier must be known before the operation mutates
  anything; a successful call requests one increment through the native stat path (including native plugin behavior).
  False means no mutation. This does not remove inventory items, mutate
  blocks or emit game events: those policies stay in the calling mod.
- `moddedmc:stuck_movement` v1: `apply(EntityRef, u32, Vec3) -> bool`.
  SDK: `entities::require_stuck_movement()?.apply(entity, state, multiplier)`.
  Use the actual collision state in an entity-inside callback. Invalid state,
  negative/nonfinite or all-zero vectors fail. The operation invokes the
  native movement multiplier and native immunity checks; true means the
  request was accepted, not that an immune entity was slowed. The native move
  consumes the multiplier, rather than installing a persistent status effect.

## Placed consumables (`moddedmc:placed_consumable`)

`interaction::require_placed_consumable()?.finish` consumes one detached
stack for a live noncreative player on the serial world tick. Pass a complete
registered content block entity preimage and its replacement, including the
source debit and any remainder. Use `require_durable_consumable()?.describe`
to read the native use time and remainder. The caller owns the use schedule
and any handling of the remainder.

The host compares the loaded cell state, incarnation and saved NBT and journals
its replacement with the native player result. Queued native actions and
projectiles are published after the source commits. This operation rejects stale
cells, unsupported consumables and active player or menu checkpoints.

Version 2 adds `interaction::require_placed_consumable_cells()?.finish`.
Pass 1–8 distinct loaded content cells, including unchanged guards. At least
one replacement must change the source. With `return_food_container` false,
account for the whole remainder in the replacements. For food with a native
container, setting it true returns that container to the player's inventory
and drops any excess. Leave the container out of the cell replacements in
that case. The meal, inventory, sources and overflow share one decision.

Version 3 adds `interaction::require_placed_consumable_archive_cells()?.finish`
for a source whose stock lives in its mod's saved archive. Pass the existing
archive preimage and debit, with one to eight distinct, unchanged loaded cell
preimages from the owning mod. The call must run inside that mod's serial
tick in the target world. It fences those source cells through the native
decision without rewriting them or probing unloaded chunks. Account for
the native remainder in the archive unless using the same food-container
fallback as version 2. A stale cell, archive, or target pays nothing.

## Player hand swings (`moddedmc:player_swing` v1)

The first word holds the table size. The second holds
`swing(player, main_hand: bool) -> bool`. Call `player_swing::require()` to
send a native swing to the borrowed player and observers in the same world.
Pass true for the main hand and false for the off hand. Invalid handles,
connectionless actors, and native swing-policy denials return false. A swing does not use an item or start an
attack. Send it after a successful interaction when the client needs the
server to initiate the animation.

## Block pathfinding (`moddedmc:block_path` v1)

The table holds its byte size and `inspect(world, pos, mode) -> i32`, one
word each. Mode 0 selects land, 1 water and 2 air. Bit 0 reports the native
block state's pathfinding rule for that mode. Bit 1 reports the water fluid
tag on the same state. A waterlogged stair, for example, contains water but
blocks a swimming path. The host returns -1 for an unknown mode, an invalid
world or a position outside loaded terrain. It never requests a chunk.
Use `block_path::require()?.inspect(world, pos, PathType::Water)` to get
both facts. The navigator still handles body clearance and route costs.

## Block break progress (`moddedmc:block_break_progress`)

The `moddedmc:block_break_progress` v1 table contains its byte size, `allocate() -> i32`
and `set_stage(world, id, pos, stage: i8) -> bool` at consecutive word offsets.
Use `block_break_progress::require()` and allocate one negative id per independent
miner. Keep it only for the process lifetime. Stages 0 through 9 show the native
crack overlay to clients tracking the chunk. Send -1 at the old position on
completion, cancellation or removal. Invalid stages, nonnegative ids and positions
outside the build limit return false. This operation only updates the overlay.

## Compostability and wandering trader pools

The pre-world interface `moddedmc:block_light` v1 starts with its byte size and
provides `set_emission(reg, state_selector, level)`. After staging a block,
register native luminance for an exact state (0–15); duplicate overrides and
unknown selectors are rejected. Omitted states retain their physical template's
emission. The server lighting engine uses this value independently of the
wire carrier. Require it via `block_light::require()`.

The pre-world interface `moddedmc:block_fire` v1 starts with its byte size and
provides `set(reg, block_id, spread_chance, burn_chance, ignited_by_lava,
infinite_burn)`. The two unsigned 16-bit values are native fire odds (not
percentages). Zero disables the corresponding behavior; lava ignition and
infinite burning are independent. Registration applies to every state of a
staged block; duplicate and unknown definitions are rejected. A true infinite
burn flag keeps fire above the block burning in every dimension. Existing
dimension-specific infiniburn tags continue to apply. Require it via
`block_fire::require()`.

The pre-world interface `moddedmc:projectile_world` v1 has 32 bytes on
64-bit hosts. Require it with `projectile_world::require()`.

The v3 suffix preserves v1/v2 offsets and adds `arrow_ammo_kind` (byte
80) and `spawn_native_arrow` (byte 88). Require it with
`projectile_world::require_native_arrows()`. The classifier distinguishes an
ordinary uncolored arrow from spectral, potion-colored and registered custom
ammunition using the same native stack/effect information as the carrier.
The launch borrows a live shooter in the loaded world, exact saved ammo,
optional weapon context, position, velocity, native damage multiplier and
pickup policy. It leaves the native arrow in charge of gravity, collisions,
effects, pickup and save/load, with no controlled lease. It returns an entity
ID on admission. It does not debit inventory. A multi-shot port must settle
its actual hand/ammunition changes before releasing the world tick and discard
already-admitted arrows if its payment is rejected.

The v4 suffix preserves all three earlier tables and adds `throw_splash`
(byte 96 on 64-bit hosts). `projectile_world::require_native_splash()` borrows
a living, same-world shooter and one exact saved Splash Potion stack. A
loaded launch position within four blocks of the shooter, nonzero direction,
speed and inaccuracy initialize the ordinary native bottle. Native collision,
effect dilution, source ownership and save/load remain on the projectile; the
call neither debits stock nor applies an immediate effect to a selected target.

- `register_dispense(reg, item, callback)` binds one action to an item already
  staged by the calling mod, including a block with its own item. Duplicate
  actions, unknown items and blocks with no item or an item alias are rejected.
  A block with an action cannot subsequently be made itemless or aliased.
  The synchronous callback receives the borrowed world, dispenser block
  position, vanilla face ID (down/up/north/south/west/east = 0–5), and an
  immutable canonical saved stack. Return the count consumed (0 means failure).
  The engine checks the selected slot preimage and holds its inventory lock
  through the callback and debit. Never read or mutate that dispenser's
  inventory from the callback, directly or indirectly. A count exceeding the
  available stack fails; callbacks must return a valid count after effects.
  Failed callbacks play the dispenser fail sound; successful ones debit only
  that slot and play the normal dispense effects. Unregistered items and
  droppers retain native behavior.
- `prime_tnt(world, position, fuse, igniter)` atomically replaces a loaded
  TNT block with native primed TNT using a fuse of 1–32767 ticks (the native
  saved fuse range). The igniter
  is a loaded entity ID in that world or -1 for none. Native gamerule,
  cancellation, sound, game event, motion, persistence and explosion paths apply.
- `spawn_ownerless_controlled(world, kind, position, velocity)` is the existing
  controlled projectile lease path without a shooter. Returns -1 on failure.
  Owned spawn semantics are unchanged.

### Exact-state landings (`moddedmc:state_landing` v1)

Call `block_physics::require_state_landing()` before worlds load. The table
contains its size and `set(reg, exact_state, distance_scale, damage_scale)`.
Register once per state owned by the calling mod. Both factors must be finite
and nonnegative. The host first delivers any landing callback with the original
distance. It then scales the distance before the entity's safe-fall threshold
and applies the damage factor afterward through native fall damage. Only that
state overrides the template and block-wide damage policy. These factors still
apply when sneaking suppresses rebound.

### Block landing damage

The pre-world interface `moddedmc:block_physics` v1 appends
`set_landing_damage_multiplier(reg, block_id, multiplier)` at byte 16 (table
size 24). Register once on a block staged by the calling mod; all its states
share the override. Finite nonnegative multipliers are accepted: 0 prevents
fall damage, 0.5 halves damage before native rounding, and 1 uses normal
damage. The engine applies the multiplier to the distance above the entity's
safe-fall threshold, with its ordinary damage attributes and protections.
This replaces the inherited template's landing distance reduction for that
block only; unregistered blocks and bounce behavior are unchanged. Require
`block_physics::require()?.require_landing_damage_multiplier()?` at startup
before using the extension.

| Interface extension | Function | Contract |
| --- | --- | --- |
| `moddedmc:block_physics` v1, byte 24 (size 32) | `set_state_predicates(reg, exact_state, piston, opacity, mask, values)` | Piston: 0 normal, 1 destroy, 2 block, 3 ignore, 4 push-only; opacity: 0–15. 255 inherits either. Mask bits 0–3 select solid, redstone conductor, solid render and can occlude; values must be a subset of mask. Register once per staged exact state. Omitted values inherit the physical template. SDK: `block_physics::require()?.require_state_predicates()?` and `set_state_predicates`. Face and center support are independently set through `block_placement::set_face_support`. |
| `moddedmc:block_physics` v1, byte 32 (size 40) | `set_connection_overrides(reg, exact_state, pane_mask, pane_values, wall_mask, wall_values)` | Independently override pane/iron bar and wall attachment on each horizontal face of a staged exact state. Bits 0-3 denote north, south, west, east of the target block. A selected bit forces its corresponding value (0 denies, 1 allows); unselected bits retain normal tag and face-sturdiness rules. Values must be subsets of their masks; register once per state. Does not alter sturdy faces, collision, or other gameplay. SDK: `block_physics::require()?.require_connection_overrides()?` and `set_connection_overrides`. |
| `moddedmc:block_physics` v1, byte 40 (size 48) | `set_sound_profile(reg, block, break, step, place, hit, fall, volume, pitch)` | Set five independent vanilla sound event identifiers (optionally prefixed with `minecraft:`) for all states of a staged custom block, once per block. Volume and pitch must be finite and nonnegative. Overrides the sound template without changing other physical properties. SDK: `block_physics::require()?.require_sound_profile()?` and `set_sound_profile` with `SoundProfile`. |
| `moddedmc:block_physics` v1, byte 48 (size 56) | `set_falling(reg, block)` | Enable vanilla falling behavior on a staged custom block. Placement and neighbor updates schedule the normal persistent block tick, and the engine moves the exact state using a native falling block entity. SDK: `BlockPhysics::require_falling()` and `set_falling`. |

| `moddedmc:block_physics` v1, byte 56 (size 64) | `on_step(reg, block, callback)` | Attach to a staged custom block. Receives a borrowed world, exact state, position, and entity along with the engine's careful-step check. Runs from the native supporting-block step event. SDK: `BlockPhysics::require_step()` and `on_step`. |
| `moddedmc:block_physics` v1, byte 64 (size 72) | `set_mining_experience(reg, block, min, max)` | Stage an inclusive experience range once on a registered block. Both bounds are nonnegative 16-bit values and the minimum must not exceed the maximum. The native block drop path applies its normal eligibility, Silk Touch and block experience event rules. SDK: `BlockPhysics::require_mining_experience()` and `set_mining_experience`. |
| `moddedmc:block_physics` v1, byte 80 (size 88) | `on_piston_block_entity_policy(reg, callback)` | Register one synchronous callback per mod. The callback receives the exact logical state ID. Return true to permit the block entity to move after native piston checks. Any registered policy may opt in. The engine carries server-side data through animation and save/reload. SDK: `block_physics::require()?.require_piston_block_entity_policy()?` and `on_piston_block_entity_policy`. |
| `moddedmc:block_physics` v1, byte 88 (size 96) | `on_piston_connection_policy(reg, callback)` | Register one synchronous policy per mod. The callback receives exact logical state IDs for a moving block and its neighbor plus the face from the first to the second (down/up/north/south/west/east = 0-5). Return 0 for native behavior, 1 to connect or 2 to deny the connection. Denial takes precedence when multiple mods register. All resulting blocks use native piston movement checks and the push limit. SDK: `BlockPhysics::require_piston_connection_policy()` and `on_piston_connection_policy`. |
| `moddedmc:block_physics` v1, byte 104 (size 112) | `on_land(reg, block, callback)` | Attach to a staged custom block. Receives the borrowed world and entity, supporting block position and exact state, and measured fall distance in blocks. Runs before the native supporting-block damage calculation. SDK: `BlockPhysics::require_land()` and `on_land`. |
| `moddedmc:block_physics` v1, byte 112 (size 120) | `piston_motion(world, to, out)` | Read the in-flight block at a loaded destination. Returns its source cell, exact state ID and previous and current tick progress from 0 to 1. A retracting sticky piston reverses the travel direction. Returns false for the head, base, a finished move or an unloaded destination. Require `BlockPhysics::require_piston_motion()` before using `piston_motion`. |

| `moddedmc:block_physics` v1, byte 96 (size 104) | `set_falling_with_entity(reg, block, enabled, callback)` | Register one landing decision for a staged content block with a block entity. Enabled blocks schedule native support checks. Takeoff journals removal of the exact loaded cell and publication of a native falling actor carrying the complete entity NBT. `Landing::commit` consumes that actor and places the exact block state and relocated NBT into an unchanged destination cell. An optional caller-owned, already-persisted saved-data preimage is compared and replaced in the same decision. A rejected commit leaves the actor available to retry. A fall that cannot place its block produces no item. Disabling takeoff still lets existing actors land. SDK: `BlockPhysics::require_falling_with_entity()` and `set_falling_with_entity`. |

For furnace fuel, use the native `minecraft:cooking_fuel` default component
with its integer `burn_time` (ticks). Supply it through
`items::require_defaults()` for standalone items or
`items::require_block_defaults()` for block items; see Item defaults below.
Do not use a combustible visual carrier to approximate the burn duration.

The pre-world interface `moddedmc:compostability` v1 starts with its byte size
and exposes `register(Reg, Str, f32) -> i32`. Register a custom item or block
item after adding its definition in the same registration transaction. The
chance must be finite and between zero and one inclusive; repeated definitions
are rejected. The native composter uses this probability for both player and
hopper input, including vanilla's guaranteed first layer. This is a
server-side value, not a vanilla wire component, so probabilities such as
0.9 remain exact. Other items retain their vanilla component behavior.
Require it via `items::require_compostability()`.

The pre-world `moddedmc:vanilla_item_overrides` v1 table has size (byte 0),
`compost(Reg, Str, f32) -> i32` (8), `fuel(Reg, Str, u16) -> i32` (16),
and `remainder(Reg, Str, Str) -> i32` (24). Require it in startup with
`items::require_vanilla_overrides()`. During registration, pass a canonical
`minecraft:` identifier.

`components(Reg, Str, Str) -> i32` is appended at byte 32. Require it with
`VanillaItemOverrides::require_components` in startup. The final argument is
one saved stack of the same vanilla item with explicit component overrides or
removals. The server applies them as defaults and sends the corresponding Java
wire changes. Explicit stack components take precedence and the registered
defaults stay out of the saved stack patch. Later registrations win per
component.

For the original overrides, pass a canonical
`minecraft:` item ID other than air. Compost probabilities must be finite and
within [0, 1]; fuel is normal furnace ticks (zero disables fuel, blast furnaces
and smokers use half the duration). Remainder accepts a vanilla item ID or an
empty string to explicitly suppress all crafting remainders (SDK: `None`).
Unspecified properties retain vanilla behavior. Overrides apply to native
player and automated operations and host queries, not wire components.
Any mod may opt in; the last successful registration in host registration
order wins independently for each item/property, including repeated calls
within one mod. Failed registration transactions publish no overrides.
Overrides are process-local and rebuilt on restart from enabled mods.

### Anvil recipes (`moddedmc:anvil_recipes` v1)

Request `anvil::require_recipes()` at startup. The 16-byte table contains
its size at byte 0 and `register(Reg, AnvilPreviewFn, AnvilTakenFn)` at
byte 8. Implement `anvil::AnvilRecipe` to handle two occupied input slots.

- Preview borrows the two saved stacks, a rename-present flag and the
  validated UTF-8 name. It can run repeatedly, including in hosted anvil
  queries, and must have no side effects. Return `None` to pass. The first
  valid response in registration order wins, with vanilla as the fallback.
- The synchronous `AnvilCommitFn` sink accepts one saved output item, a
  positive level cost, the entire left count and a positive right count
  that fits the input. The native result slot enforces the Survival cost
  limit and consumes the specified items and levels on take.
- The take observer borrows a player entity, both original inputs and the
  output after a native anvil combination completes, including vanilla
  combinations. Preview, cancellation and rename-only operations do not
  fire it. The menu remains locked. Do not re-enter it or edit inventory.

### Anvil rules (`moddedmc:anvil_rules`)

Require v1 through `anvil::require()`. The table starts with its size in
bytes. `repair_material(Reg, Str, Str) -> i32` at byte 8 accepts an input
item ID and one replacement ingredient ID. Register each ingredient in
turn. An empty ingredient ID disables material repairs for the input and
takes precedence over ingredient registrations. Ingredients resolve after
item registration. If none resolve, the anvil uses its vanilla material
rules.

`prevent_wear(Reg, Str) -> i32` at byte 16 accepts an item tag ID with its
namespace. An empty ID exempts operations with an empty right slot. The
rule checks the right stack before an input is consumed and preserves the
native experience and inventory transaction.

### Stored item placement (`moddedmc:stored_item_placement` v1)

Call `hotbar_placement::require_stored()` and use `place` during an
item-on-block callback. The table contains size at byte 0, `place` at
byte 8 and `insert` at byte 16 (24 bytes total). The placement descriptor holds the single source item and
expected hand as saved stacks at bytes 0 and 16, a position pointer and
count at 32 and 40, and a hand image pointer and count at 48 and 56.

Supply up to 256 clicked positions within eight blocks per axis of the
original click, in attempt order. The original face and hit are retained.
Each successful placement commits its native cell changes and the next
hand image in one journal. A blocked target skips to the next position
without consuming a hand image. The host stops on a changed hand or when
all images have been used and returns the number of placements committed.
For Creative, supply the unchanged hand for each permitted placement.

`insert` targets the native inventory at the original clicked position.
Each 56-byte entry carries the slot at byte 0, expected destination at 8,
offered stack at 24 and replacement hand at 40. The host checks access and
commits each complete offer with its hand replacement. It returns the
number committed before any stale image, unsupported slot or failed write.

### Hotbar placement (`moddedmc:hotbar_placement`)

Require v1 through `hotbar_placement::require()`. The 24-byte table has the
size at byte 0, `is_block_item(Str) -> bool` at byte 8 and
`place(EntityRef, StackRef, *const HotbarPlacementEdit) -> bool` at byte 16.
The edit contains the physical source slot at byte 0 followed by its saved
stack at byte 8, the active hand preimage at byte 24, and its replacement
at byte 40. All saved stacks use Java named-root NBT. An empty replacement
clears the active hand.

Call `place` during the item's admitted block-use callback. The native
planner uses the active hit and actor. It validates block placement,
collision, spawn protection and plugin events. It supports plain vanilla
blocks and the audited native placement behaviors, including stairs, slabs,
logs, doors, barrels and shulker boxes. The host commits the full cell plan
and both exact slot preimages together. Survival consumes one source item.
Creative keeps the source. A failed comparison leaves both slots and the
destination unchanged.

### Block selection boxes (`moddedmc:block_selection_shape` v1)

`content::require_selection_shape()?.read(world, pos)` returns the block's
empty-context selection boxes in block-local coordinates. This includes
position-dependent offsets and native outline overrides. It excludes fluid
shapes, even in waterlogged blocks. A layer of snow has a selectable outline
and no collision. Air returns an empty list. Unloaded cells return `None`
without loading chunks.

The two-word table contains its size and `read(world, pos, out, capacity)`.
The call writes up to `capacity` boxes, returns the total count or -1 if
unavailable, and accepts a null buffer for a count query.

### Block replacement selection (`moddedmc:block_replacement_selection`)

Require v1 through `interaction::require_block_replacement_selection()`.
The size-prefixed original two-word prefix selects a state for the exact active
block-use hand, without mutating a cell or spending the stack. The caller
supplies the original clicked cell or its face-adjacent selector cell,
and an absolute hit position (converted into a bounded native cursor).
The native state selector uses the actual player and hand. The resulting
state must survive at the original clicked cell. The output is the
runtime state, default saved block entity NBT when required, and the
native placement sound name. Only replayable entity images are returned;
currently barrel/shulker and registered content entities are supported.
No normal placement callback, item-component copy, secondary placement,
sound or item debit occurs. The caller must journal the exact source
cell and inventory changes and play the sound after commitment.

The optional append-only `select_plain_at` method requires an active server-clipped
`PreUseRay` and the original clicked state, exact held-stack snapshot and
explicit loaded destination preimage. It uses the ray's actual player, hand
and hit face. Native build, border, spawn-protection and block permission
checks apply to both the click and destination, and native placement state
and survival are selected at the destination. This variant refuses cell
entities and returns a plain state and sound only. It performs no write or
payment. The native cell/slots transaction must still compare the exact
destination and account for the cost and any displaced item.

### Native block rules (`moddedmc:native_block_rules`)

Require v1 through `native_block_rules::require()`. The 24-byte table
contains its size at byte 0, `support(Reg, u8, Str, bool) -> i32` at byte
8, and `sponge_limits(Reg, u8, u16) -> i32` at byte 16. Rules are staged
before world initialization with the owning package's registration. V2
has the same table layout and adds the live floor coral fan survival check.
Require it through `native_block_rules::require_survival()`.

The support selector is 0 for concrete-powder hardening and 1 for floor
coral fan neighbor moisture. V2 adds selector 2 for live floor coral fan
survival. The block ID names the cell directly below the
subject. The result replaces the native check for that support block.
Unmatched checks use the vanilla result. Wall fans and the fan's own
waterlogging retain their normal handling.

Sponge limits set the positive maximum search distance and number of water
cells absorbed per operation. The native sponge still controls neighbor
search, water removal, sounds and plugin events. The last successful
registration wins for each support rule and for the sponge limits.

The pre-world interface `moddedmc:wandering_trades` v1 starts with its byte
size and exposes `register(Reg, *const WanderingTradeDefinition) -> i32`.
Use `wandering_trades::require()` and register after defining any custom items
used in the trade. Cost and result item IDs and nonzero counts, max uses,
experience, and a finite nonnegative price multiplier describe one fixed
offer; pool 0 adds to common trades and pool 1 adds to uncommon trades.
Offers join the native pool (including datapack replacements) before its
normal random sampling; they do not add extra guaranteed offers or replace
vanilla offers. Counts must fit the respective item stack limits; offers
whose items or counts cannot resolve when a trader generates offers are
omitted. Existing saved offers are unaffected. Both interfaces commit only
after successful mod registration.

| Interface | Operation | Contract |
| --- | --- | --- |
| `moddedmc:villager_trades` v1 | `register(Reg, *const VillagerTradeDefinition) -> i32` | Pre-world registration; table size 16 bytes, register at byte 8 on 64-bit hosts. Add a fixed trade to a vanilla profession's level 1–5 pool. Cost and result are registered item IDs (custom items must be defined first), with nonzero counts, positive max uses, nonnegative XP and finite nonnegative price multiplier. Entries are sampled without replacement by native offer generation, including datapack pools; the number of selected offers is unchanged. Identical entries are deduplicated. Unresolvable items or counts exceeding stack limits are skipped. Native demand, pricing, restock and saved offers remain intact. Require via `villager_trades::require()`. Registration commits only on success. |

The appended `moddedmc:block_world` v1 field `is_thundering(world)` reads the
world's thunder state. Require `WorldExtension::Weather` before using it.
`dimension_id(world)` returns the loaded world's static dimension identifier.
Require `WorldExtension::DimensionId` before using it.

### Committed player block placements (`moddedmc:player_block_placements` v1)

`player_block_placements::require()?.observe(registry, callback)` registers an
observer for successful Java player block-item uses.
It covers vanilla and registered content items. The callback receives the
borrowed world and player, final block position and runtime state, and a bool
that is true for the main hand. The hand stack has been settled when the
observer runs. The callback may act on the world or player through the usual
SDK interfaces. It runs once per successful placement action, using the
primary position for multi-block items.

### Armor-set fire immunity (`moddedmc:armor_set_fire_immunity` v1)

`worn_armor::require_fire_immunity()?.qualify(registry, head, rule)` registers a
pure rule scoped to one worn head item. A complete set's current head,
chest, legs and feet are lent as canonical stack NBT after the native
equipment lock has been released. No persistent grant is stored: losing
or emptying a required item immediately restores ordinary fire behavior.
An admitted rule extends native fire immunity, including ordinary fire and
lava contact, ignition, and the burning visual. Non-fire damage still follows
ordinary native damage rules.

### Worn fluid motion (`moddedmc:worn_fluid_motion` v1)

`worn_armor::require_fluid_motion()?.adjust(registry, rule)` receives the real
worn footwear ID and an immediate fluid frame. Water rules run before travel;
lava rules run after the native move but before drag. The read-only context
includes inputs, collisions, pose, flight, eye depth and the previous lava
floor contact. An accepting rule may alter finite velocity and the pre-water
ground bit. Other writes are ignored; dry travel and entities without worn
footwear are not dispatched. Clients that predict custom movement should
apply the same rule to their local actor.

### Committed player block mining (`moddedmc:player_block_mining` v1)

`player_block_mining::require()?.observe(registry, callback)` registers one
observer for the primary cell of a successful native player mining action. The callback
receives the borrowed world and player, position, removed state, and saved
main-hand stack from before the break (empty bytes if no item). It runs once
the removal and its world-side output have committed and mutation locks have
been released. The caller may still perform ordinary tool-wear bookkeeping.
Instant and progressive mining use the same callback; aborted starts, vetoes,
secondary cells (e.g. the other half of a door), ordinary replacement and
non-player destruction do not invoke it. Observing
does not cancel the break or substitute for its native drops. For a committed
actor-owned dig, the pre-break stack is the explicit tool rather than the
owner's current main hand.

### Actor Item Return (`moddedmc:actor_item_return` v1)

`settle` compares the exact loaded actor, UUID and saved payload. Give the admitted
portion of one saved stack to the supplied live player and publish the rest as a
real native item at the actor, or explicitly pass no recipient for a loose-only
return. The caller prepares the exact debited actor payload and owns its accounting.
The existing durable actor transaction commits the payload, optional inventory
credit and single ground publication together. A refused call leaves all owners
untouched. A successful call authorizes actor retirement without a second drop.

`retire_to_ground` instead compares the exact loaded actor and payload, then
removes its native save record and publishes the whole bounded stack batch at
that actor in the same decision. There is no recipient or independent discard;
local feature tracking and cues remain the caller's responsibility.

### Actor-owned tool mining (`moddedmc:actor_tool_mining` v1)

`player_block_mining::require_actor_tool()` lets a player-directed ability use
its own exact saved tool without temporarily replacing the owner's hand.
`inspect` reads a loaded cell, the effective legacy dig speed, hardness and
native material sound profile. The controlling player supplies Efficiency,
effect and equipment state; the moving actor supplies submerged and grounded
state. Inspection does not start a dig, load a chunk or settle any payment.

`mine` takes the state ID seen by inspection and the same single canonical
stack. The ability remains responsible for its actor lease, targeting, range
and progress. The engine applies the player's native permissions and the
expected-cell comparison, uses the explicit tool for native harvest and loot,
and returns the worn stack. An empty successful post-image means that the tool
broke; a refusal does not spend the tool. Registered custom break handlers
which require a real equipped hand are not invoked for these explicit-tool
requests.

### Automated block-item placement

`moddedmc:block_world` v1 appends `place_block_item` at byte 648 (64-bit
prefix size 656). Require `WorldExtension::PlaceBlockItem` at startup.
The Rust entry point is
`World::place_block_item(pos, face, hit, yaw, pitch, stack)`.
Supply exactly one item as named-root saved ItemStack NBT, including its
components. The face is the vanilla clicked face (down, up, north, south,
west, east), the hit is relative to the target cell in [0, 1], and angles
are in degrees. The target must be loaded and inside the build limit and
world border. It never redirects placement to a neighboring cell.

The engine uses a temporary survival actor that is not admitted to the
world's player roster, does not watch chunks, and has no connected client.
Native block selection, replacement, survival, obstruction, component
application, block placement hooks and neighbor updates still apply.
Non-block items, fluid buckets and fireworks are not accepted by this
operation; their native use strategies are separate. There is no player
advancement or source-inventory decrement.

The return value authorizes settlement of one item from a source the caller
has already reserved. A rejected operation must release the reservation.
This API is not a durable cross-storage/world transaction: a mod must not
perform an unreserved placement followed by a fallible extraction, and must
not claim crash-atomic settlement without a shared durable transaction.

For a source inventory stored in one to eight registered content block
entities, `WorldExtension::JournaledBlockItemPlacement` adds
`place_block_item_journaled` at byte 656 (prefix size 664). Pass exact
`multi_entity_cas::Participant` preimages and replacements accounting for
one item; do not debit separately. Native placement checks select the
destination state before the shared journal commits source and destination.
An unsupported operation, stale source, unchanged debit or occupied target
returns false without a debit. A committed but incomplete transfer requires
restart recovery. This initial journaled path deliberately admits only an
empty destination and vanilla blocks without registered placement behaviour
or block entities. Other placements remain live-only; do not route them
through this restricted transaction or silently fall back to an unjournaled
placement for a durable inventory.

`WorldExtension::JournaledBlockItemPlacementPlan` adds
`place_block_item_plan_journaled` at byte 664 (prefix size 672). Its arguments
are identical to the original journaled entry. Native placement selects
the complete destination plan before settlement. Replaceable passive vanilla
cells, both halves of vanilla doors, and fresh barrels or shulker boxes with
item-supplied block-entity data and components are supported. Each destination
has its exact state preimage and complete saved postimage in the same transfer
journal as the source edits. All destination cells must be loaded, distinct
from each other and from source participants. No arbitrary placement hook is
run after the decision. Unsupported behaviours, custom placement callbacks,
existing vanilla inventories, protected cells and stale preimages reject
without consuming anything. The original single-cell entry remains unchanged.
Crash recovery applies the recorded state and canonical entity images rather
than repeating placement hooks or debiting a second item. Live notifications
are issued only after the complete plan is installed. Do not fall back to the
non-journaled entry when a plan is rejected.

`WorldExtension::DimensionMinimumY` adds `min_y(world)` at byte 672
(table size 680). It returns the dimension's minimum build Y, including
custom dimensions, or `i32::MIN` for an invalid world handle.

The appended `moddedmc:block_world` v1 fields `in_biome(world, pos, biomes)`,
`surface_height(world, x, z, heightmap)` and `can_see_sky(world, pos)` answer
spawn placement questions: whether the loaded biome is a biome id or `#tag`
(1, 0, or -1 when unloaded), vanilla `Level.getHeight` for a `heightmap` type
(`i32::MIN` when unloaded or unknown), and vanilla `Level.canSeeSky`. Require
`WorldExtension::Surface` before using them.

## Mob storage (`moddedmc:mob_storage` v1)

`save(entity, out)` writes a live registered mob's or vanilla villager's named-root NBT with its
UUID and mod data, excluding passengers. Vanilla villagers that are sleeping,
riding, or carrying passengers are rejected. It never removes the entity.
`restore(world, kind, nbt, at)` restores that registered carrier or vanilla villager and UUID at an
unoccupied, loaded position and clears movement and fall distance. A live or
dormant duplicate UUID in any dimension, an incomplete entity-region UUID
index, invalid data, or rejected spawn returns -1. The engine reconstructs
the dormant UUID index from entity regions on startup and reserves identities
during asynchronous chunk unloads. This guard is not a cross-file crash
transaction for removing or giving a capsule. The SDK exposes
the calls through `mobs::require_storage()`. The saved data is limited to 64 KiB.

The v1 table also appends `lookup(world, uuid, out_chunk, out_dimension)`.
`mobs::require_lookup()` returns a live or dormant location (save-relative
dimension folder and signed chunk coordinates), absent, or unknown. An
incomplete index, in-flight unload, or duplicate UUID returns unknown. No
chunk is loaded or activated; the result is a snapshot, not a reservation.

The appended `clone_snapshot(kind, nbt, original_uuid, out_uuid, out)` is
available through `mobs::require_clone()`. It validates the saved carrier
and UUID and copies the snapshot with a fresh UUID, leaving the original
unchanged. It never spawns or reserves an entity. Callers must keep the new
UUID distinct from their own archived entities.

`moddedmc:interaction` v1 appends `on_use_item(reg, callback)`
(`InteractionExtension::ItemUse`). One callback per mod receives the held
content item, world and player, and the look angles for the action. It edits
the borrowed hand stack through the existing stack calls. Success or consume
writes the hand back. Pass and fail leave that slot alone.

`moddedmc:entities.damage` (`EntitiesExtension::Damage`) adds `Entity::hurt`.
It resolves a registered damage type, including types defined in mod datapacks,
and applies damage without an attacker through the normal entity damage path.
The return value reports whether the hit took effect.

`moddedmc:entities.player` (`EntitiesExtension::Player`) exposes a borrowed
player handle for a player entity, so item and entity callbacks can use the
SDK's dialog and other player methods. The handle shares the entity callback's
lifetime. A player callback can also borrow the player's current world and entity
through `Player::with_entity_context`.

`moddedmc:interaction.player_placed` (`InteractionExtension::PlayerPlaced`)
notifies a mod after a player successfully places one of its registered blocks.
The callback borrows the world and player and receives the placed state and
position. The block entity has been initialized when the callback runs.
Commands and world generation use their own placement paths.

`moddedmc:interaction.block_item_placed` (`InteractionExtension::BlockItemPlaced`)
registers one `on_block_item_placed` callback per mod for successful Java player
placement of its content block items. It supplies the world, player, final
position and state, the placing hand, original stack NBT (before consumption),
and the mutable remaining stack after the survival decrement (unchanged count
in creative). Edit the supplied stack rather than the inventory slot; it is
written back to the placing hand after the callback. Failed or denied placements
do not call it. A consumed last item has count zero; use the original NBT to
restore placed block entity data in that case. All borrows are callback-scoped.

## Controlled arrow recovery (`moddedmc:arrow_recovery` v1)

Require the interface with `arrow_recovery::require()`.
`step_recoverable_arrow` sweeps a leased vanilla arrow against loaded
collision shapes and filtered living entities. The mod supplies the
ammunition it has debited as an exact one-item saved stack. Empty bytes
select a plain arrow. The spectral arrow carrier accepts spectral ammunition.
The ordinary carrier accepts plain and tipped arrows.

A real block contact can embed the arrow and return it to native simulation
with survival pickup enabled. Border and entity contacts leave it controlled.
The mod stops driving or discarding an arrow after an embedded result.

`arrow_recovery::require_typed()` requires the appended spawn and effect
entries. The spawn entry takes a serialized vanilla arrow stack and a bow or
crossbow, chooses its native carrier and keeps it under a controlled lease.
Empty ammunition selects a plain arrow. Call the effect entry after the mod
accepts and commits damage. Pumpkin handles the original stack's potion or
spectral effects and uses the arrow's native owner as the source.

The optional damage entry follows the two typed-arrow operations at byte
32 (table size 40 on x64). Use arrow_recovery::require_damage() to apply
native damage enchantments from the retained firing weapon to the base
damage before velocity and contact multipliers. It returns an option and
does not change the victim or arrow.

## Arrow ammunition (`moddedmc:arrow_ammo` v1)

`bind(reg, item, velocity_multiplier, water_inertia, after_hurt)` makes an item
staged by this mod with the `minecraft:arrow` carrier usable in bows and
crossbows. The velocity multiplier is finite and positive. Water inertia is
between 0 and 1. A successful hit against a living entity invokes
`after_hurt(item, target)` synchronously after normal arrow damage and effects.
The item id and target reference live for the call. The SDK requires
`moddedmc:entities` for a usable target reference and uses one callback per mod
for its bound arrows. The projectile saves its ammunition stack and pickup
rules with the chunk.

The appended `bind_post_hit(reg, item, callback)` field adds contextual effects
after the existing successful-hit callback. The callback receives the target,
the arrow's unscaled base damage and the target's native underwater breathing
ability. The host applies the returned active blocking item wear to players
and any positive finite bonus as ordinary arrow damage with the actual
projectile and its owner, retaining vanilla invulnerability handling.

## Secondary block use (`moddedmc:secondary_block_use` v1)

`interaction::require_secondary_block_use()` exposes `use_at(ray, pos, expected)` during a
validated pre-use block hit. The target must be loaded, match the expected runtime state,
and lie within four blocks along each horizontal axis and one vertically from the hit.
The host checks the same player, world and hand, border, spawn protection and block
permissions. Native dispatch uses the live hand at the block center facing up, including
the cancellable interaction event and normal item fallback. It neither offers another
pre-use ray nor counts another physical click. Only a consumed action returns true.

## Player hand wear (`moddedmc:player_hand_wear` v1)

`equipment::require_hand_wear()` exposes `damage(player, main_hand, expected, amount)`.
Pass the canonical saved stack from a live hand snapshot such as `PreUseRay.stack_nbt`.
The host rejects staged hand uses, mismatched stacks, empty or oversized snapshots
and amounts outside 1 through 1024. It applies the native player durability path
to the matching hand, including creative immunity, enchantments, plugin events
and break effects. The return value reports whether the item changed.

### Native guard-disrupting hit (`moddedmc:entities` v1 suffix)

`Entity::hurt_by_disabling_shield` uses the existing loaded attacker and native
damage type. It ends the player's actual active hand and starts that item's
ordinary cooldown only if the same incoming hit would be blocked: native delay,
facing, attacker piercing and damage-type rules still apply. This preview does
not wear the held item, dispatch blocking effects, or alter ordinary hits. It
holds no inventory lock across damage, and a peer without the suffix returns
`None` so the caller may retain its prior behavior.

## Worn and held equipment (`moddedmc:equipment` v1)

The hook calls stage a hook for an item this mod registered. Each item takes at
most one hook of each kind. The SDK passes one handler per mod for each kind,
and the handler receives the item id. Require the table with
`equipment::require()` in `Mod::start`.

- `on_worn_hurt(reg, item, callback)`: before a player wearing `item` in a head,
  chest, legs or feet slot takes damage. The callback borrows the world and
  player, the four armor item ids in head, chest, legs, feet order
  (`minecraft:air` when a slot is empty), the damage type id, the amount and the
  player's fall distance. It returns the damage to take. A negative value
  cancels the hit. A player wearing several hooked items gets each distinct
  item's hook in that slot order, each with the amount the last one returned.
- `on_weapon_hit(reg, item, callback)`: during a direct melee hit by a player
  holding `item` in the main hand, after the `moddedmc:interaction` melee
  modifier and before the target's defenses. The callback borrows the world,
  attacker and target, the damage type id and the amount, and returns the
  damage to deal. A negative or non-finite result keeps the original amount.
- `worn_armor(player, out)`: read the player's four namespaced armor item IDs
  in head, chest, legs, feet order, with `minecraft:air` for empty slots. The
  sink receives one newline-separated UTF-8 value at key 0; false for a
  non-player or invalid handle. This is an appended optional field; the SDK
  returns `None` on older hosts that do not provide it.
- `on_successful_weapon_hit(reg, item, callback)` (offset 32 on 64-bit): once
  after a successful direct player melee hit on a living target, including a
  lethal hit, with the borrowed world, held item ID, attacker, target and
  actual net health plus absorption lost. It is not called for rejected hits,
  sweep targets, projectiles or damage invoked by another callback. Require
  `Equipment::require_successful_weapon_hit` at startup.
- `living_armor(entity, out)` (offset 40 on 64-bit): the same four IDs and
  sink format as `worn_armor`, for any living entity. Nonliving entities
  return false; the old player-only query keeps its original semantics.
  Require `Equipment::require_living_armor` at startup.
- `stack_slot(stack)` (offset 48 on 64-bit): Pumpkin's native preferred equipment
  slot for a saved stack, resolving the effective equippable component including
  custom item defaults and stack patches. Returns -1 for invalid or empty stacks;
  indices 0–7 are main hand, feet, legs, chest, head, offhand, body and saddle.
  Require `Equipment::require_stack_slot` at startup.
- `stack_prevents_armor_change(stack)` (offset 56 on 64-bit): resolve the
  effective enchantment effects through Pumpkin, including the native
  prevent-armor-change effect. Returns 1 for prevented, 0 for allowed, or -1
  for invalid or empty stacks. Require `Equipment::require_armor_change`.
- `living_held_item(entity, main_hand, out)` (offset 64 on 64-bit) and
  `living_held_stack(entity, main_hand, out)` (offset 72):
  read a living entity's native main hand (true) or offhand (false), including
  the player's selected hotbar slot. Emit the namespaced item ID or canonical
  Java named-root stack NBT at sink key zero, respectively. Return false
  without emitting for empty hands, invalid handles or nonliving entities.
  Obtain the borrowed entity by ID with `Entities::with_entity`. These
  operations do not mutate inventory or equipment. Require
  `Equipment::require_living_hands()` at startup.
- `set_living_equipment(entity, slot, stack, suppress_drop)` (offset 80):
  replace a living non-player's native slot, using the indices from
  `stack_slot`. Zero bytes clear the slot. A nonempty input must decode
  to a valid saved stack with its count within the stack limit. The host
  updates equipment attributes and tracking clients. `suppress_drop` sets
  the native drop chance to zero for mod-owned inventories. False preserves
  the current chance, including any earlier suppression. Clearing or switching
  item types in an active hand stops its use. Updates to the same item type,
  such as shield wear, retain elapsed use.
- `start_living_use(entity, main_hand, ticks)`, `stop_living_use(entity)`,
  and `swing_living_arm(entity, main_hand)` (offsets 88, 96 and 104):
  act on living non-players. True selects main hand, false offhand.
  Zero ticks selects vanilla duration, including for bows and crossbows.
  Blocking items always use the native duration and shield delay. Repeating
  a start on the active hand preserves elapsed use. Starting another hand
  while busy fails. Stop cancels without a release action. Swing broadcasts
  the animation and leaves the combat decision to the caller.
- `on_blocking_hit(reg, id, defending_mob, callback)` (offset 152) runs after native hand, delay, direction, pierce and damage-type checks. It reports the original damage, blocked amount, durability cost, attacker, direct source, and native disable duration. A matching owned mob handler takes precedence over a matching owned item handler. The callback can reduce the blocked amount and set nonnegative wear. Native code applies wear and disable to the original hand after it returns. The handler may update mod-owned policy state. It must leave native equipment and damage untouched.
- `attack_strength(entity)` (offset 160) reports the player?s native attack charge from zero to one at zero interpolation. Invalid and non-player handles return -1.
- `damage_active_shield(entity, amount)` (offset 216) checks a player's live active hand and shield-blocking component, awards the shield-use statistic and applies native durability damage to that hand. It synchronizes or clears active use after wear or breakage. Require `Equipment::require_damage_active_shield` at startup.
- `living_use_details(entity)` (offset 144) returns the same active-hand flags, elapsed ticks, remaining ticks and dominant-arm preference. Idle timers are zero.
- `living_use_state(entity)` (offset 112): `-1` for invalid or nonliving,
  `0` for idle, `1` for main hand or `2` for offhand. Bit `4` reports
  native blocking after the blocking delay. The query also accepts players.
  Require `Equipment::require_living_actions()` for the five operations.
- `on_spawn_equipment(reg, kind, callback)` and
  `roll_spawn_equipment(world, entity, table, out)` (offsets 120 and 128,
  prefix size 136 on 64-bit hosts): observe native mob equipment population
  after default slots have been filled. The callback borrows the new mob and
  world, and receives a random sample in `[0, 1)`. Saved mobs skip the hook
  when loaded. The loot call uses the actual mob and position as selector
  context and emits the first nonempty saved stack at key zero. Require
  `Equipment::require_spawn_equipment()` at startup.
- `on_vanilla_spawn(reg, kind, callback)` (offset 136, table size 144):
  require `Equipment::require_vanilla_spawn()`. Stage a handler for a vanilla
  mob ID, e.g. `minecraft:zombie`. After fresh publication, default equipment
  and type goals are present; the handler receives the borrowed world, mob,
  stable `vanilla_spawn_reason` code and native RNG. Draw as many values as
  needed with `SpawnRandom::next_u64` or `next_f32`. Only registered types
  dispatch, and saved entities do not reroll on load. Native goal control's
  `add` accepts the current vanilla mob during this callback only.
  `MobAiV1::add_spawn_goal` (offset 184, table size 192) attaches an individual
  callback goal during the same scope; require `MobAi::require_spawn_goal()`.
  Individual goals are transient, so persistent behavior must be restored by
  type goals or other persisted state. The existing equipment and type-goal
  registration hooks retain their semantics.
- `on_equipment_drop(reg, item, callback)` at offset 248 registers a pure probability rule for an owned item. The rule receives saved stack NBT, whether the killing cause is a player, and the native Looting level. A result from zero through one overrides the native equipment chance and preserves the exact stack on success. NaN selects ordinary equipment behavior.
- `regional_difficulty(mob)` at offset 232 reads native effective regional difficulty at the mob's position.
- `damage_after_absorb(target, attacker, damage_type, damage, absorption_after)`
  (offset 168 on 64-bit): apply source-specific armor, toughness, attacker
  armor-effectiveness enchantments, resistance and damage protection. Consume
  the target's absorption without damaging its health or armor. Return the
  remaining damage and write the remaining absorption to the output pointer.
  Invulnerable targets return zero damage; invalid inputs return NaN.
  The attacker may be null. Require `Equipment::require_damage_after_absorb()`.
- `on_blocking_hurt(reg, item, callback)` (offset 176 on 64-bit): dispatch
  incoming damage while a living entity is blocking with the registered
  content item, before native direction, damage reduction and durability
  checks. The callback receives the world, item, blocker, optional causing
  entity, whether the cause and direct source IDs coincide, damage type
  and amount. It returns extra durability damage for that active hand
  (zero or negative does nothing). The host checks that the hand and item
  still match after the callback. Native blocking continues normally.
  Require `Equipment::require_blocking_hurt()`.
- `on_causing_weapon_hurt(reg, item, callback)` (offset 184 on 64-bit):
  observe incoming damage to a living target from a living causing entity
  holding this registered main-hand item, including mobs and indirect damage.
  The callback receives the world, item ID, attacker, target, source ID and
  raw damage before native blocking and mitigation; return finite nonnegative
  adjusted damage. Runs before `on_blocking_hurt`. Require
  `Equipment::require_causing_weapon_hurt()`.
- `blocking_use_duration(reg, item, ticks)` (offset 192 on 64-bit):
  register a nonnegative maximum blocking duration for an owned content
  item. Applied to stacks with the native blocks-attacks component, including
  their native blocking delay calculation. Vanilla items retain their duration.
  Require `Equipment::require_blocking_use_duration()`.
- `player_attack_aimed(player, bonus_reach)` (offset 200 on 64-bit): execute
  the native player melee attack on the nearest pickable living target along
  the view ray before an outline block hit, excluding the player's own
  riding group. Base reach is 4.5 blocks (5 in creative mode). Returns false
  if no target was selected. Require `Equipment::require_player_attack_aimed()`.
- `player_stack_cooldown(player, slot, ticks)` (offset 208 on 64-bit):
  resolve the nonempty inventory stack's native use-cooldown group.
  With -1 return whether it is ready; with nonnegative ticks replace
  the cooldown even if already active. Invalid player, slot or duration
  returns false. Require `Equipment::require_player_stack_cooldown()`.
- `EntitiesV1::is_attackable(entity)` (offset 408 on 64-bit): whether the
  entity is living, alive and can be hit (excludes spectators and marker armor
  stands). Damage immunity is checked by
  the damage operation itself. Require `EntitiesExtension::Attackable`.

The optional equipped-slot suffix reads the actual canonical stack, including its
components. An empty/unsupported slot returns no stack; the saddle is read from
native equipment, not from a saved flag. Negotiate both methods with
`Equipment::require_living_slot_wear`. `wear_armor_slot` attempts one native
durability roll (1–1024 points) on the same head, chest, leg or foot stack. A
changed slot, Creative/Spectator player, unbreakable item, cancelled damage or
Unbreaking can return false: do not reroll or substitute a raw damage write.

## Held native map waypoints (`moddedmc:held_map_waypoint` v1)

Use `interaction::require_held_map_waypoint()` inside the actual clicked content block's
item-use callback. `toggle` verifies that the current hand offers a native Filled Map
with an existing saved map ID. The source key is the actual clicked block and the local
sprite name is qualified by the block owner's namespace. The icon can be drawn at a
different supplied anchor, such as the corresponding rail beside a Station.

A successful toggle changes the shared native map rather than the held stack. An
unchanged marker toggles off; a changed snapshot from the same source replaces it
subject to the normal chart bounds and marker cap. Other maps and the player's
inventory remain unchanged. A Java client without an overlay sprite receives the
ordinary native red-X waypoint and its caption.

The optional source-refresh suffix adds registration at offset 16 on 64-bit hosts.
Use `interaction::register_map_waypoint_source` during mod registration for one
owner-local sprite. The host asks its owner about an already marked, loaded source
only when an unlocked map repaints the saved target's column. The source lookup
can retain temporary unavailability, remove a missing source, or return its current
anchor and caption. A new caption at the same anchor refreshes in place; a changed
anchor removes the old marker without marking its new location. This needs no new
saved-map schema, never changes pixels or other owners' decorations, and leaves
older hosts' mark/unmark prefix compatible.

## Held face patterns (`moddedmc:held_face_pattern` v1)

During a content block's native item-use callback, `replace` accepts nine positions and their
destination states. All nine must form the complete 3 by 3 plane centered on the actual click,
perpendicular to its face. Each loaded source must still be the original clicked state. Source
and destinations are distinct entityless states of the same registered owner. Protected cells,
stale hands, duplicate or missing positions, and refused native build permissions cannot pay.

One unit of the actual selected or offhand stack pays for the whole change. Creative retains it.
The caller chooses the pattern and handles only successful uses as completed. No arbitrary slot,
block entity, archive, drop, or new save record is accepted; rollback uses the existing block and
player checkpoint. Older hosts do not expose this optional operation.

## Fish buckets (`moddedmc:fish_buckets` v1)

`bind(reg, item, mob)` associates an item carried by `minecraft:cod_bucket` with a custom mob carried by cod, salmon, tropical fish, or pufferfish. Both definitions must already be staged by the same mod. Each item and mob can participate in one binding. Pumpkin handles water-bucket pickup, release, and the carrier's bucket data, including health, name and persistent flags. The item and released fish keep their registered mod identities.

`bind_lava(reg, item, mob)` (offset 16 on 64-bit) uses the same mob carriers and metadata with a `minecraft:lava_bucket` item carrier. Pickup requires a lava bucket and release places lava rather than water. Dispensers release bound mobs with their saved metadata and return an empty bucket. Require `FishBuckets::require_lava` at startup; older hosts retain the water-only prefix.

`preserve_data(reg, item, key, restored)` appends at offset 24 on 64-bit hosts.
After binding an item, a mod may nominate one named entity data compound from
the bound mob's namespace. The native pickup path includes it in the bucket
component. Player and dispenser release restore it before the mob is published
and invoke the registered callback synchronously. Old buckets without the
compound still use the carrier's default restoration. Require
`FishBuckets::require_preserved_data` before using this operation.

`retain_main_hand(reg, item, item_tag)` appends at offset 32 on 64-bit hosts.
After binding an item, opt into transferring the actual native main-hand stack
through the standard fish bucket. The bound fish saves it only when it matches
the item tag; release validates the current tag and exact stack and never
overwrites a new actor's nonempty hand. Components are preserved, not synthesized
from a mod payload. Legacy buckets and unconfigured fish still work without a
saved hand. This is independent of the retained owner compound and does not save
a mod's transient timer. Require `FishBuckets::require_retained_main_hand`
during startup before using the operation.

## Fish buckets (`moddedmc:fish_buckets` v2)

Require `mobs::require_native_fish_buckets()` during startup. The v1 table
remains available for water, lava and saved mod data.

`bind_native(reg, item, mob, fluid_bucket)` pairs a fish item carried by
`minecraft:cod_bucket` with the filled bucket of a registered native fluid.
Stage the item, the fish species and the fluid in the same registration before
binding them. A fluid identity alone cannot place a liquid. A fluid bucket
cannot also be a fish item. The same fluid can serve multiple species.

Pickup requires that exact filled bucket. Hand and dispenser release place the
registered liquid, restore the fish's bucket data and return an empty bucket
under the normal survival rules. If the fluid's vaporization hook handles the
liquid, the fish is still released. The v1 `preserve_data` hook also works with
these bindings.

`bind_variants(reg, items, mob, fluid_bucket, variant_key)` binds an ordered
list of 2 to 256 distinct items carried by `minecraft:tropical_fish_bucket`.
Pickup reads `Variant` from the species' namespaced entity compound at
`variant_key`. A missing value selects the first item and out-of-range
integers clamp to the nearest index. Release writes that index back, even
when a bucket came from a command. Use a different key for `preserve_data`.

`air_supply(reg, mob, submerged, released)` optionally sets two positive air
tick counts on a staged fish species. The first is replenished on immersion
and applies to newly spawned and reloaded fish. The second applies only on
bucket release, including in a dimension where the liquid evaporates. This
does not grant immunity to fluid damage. Each species can be configured once.

## Spawn eggs (`moddedmc:spawn_eggs` v1)

Require `mobs::require_spawn_eggs()` during startup. `bind(reg, item, mob)`
associates an already staged custom item, carried by a vanilla spawn egg, with
an already staged custom mob from the same registration. An item can be bound
only once. The mob's own carrier determines native spawn behavior.

Pumpkin handles block use, source-fluid raycasts, dispensers, and ordinary and
trial spawners. It consumes the egg according to native rules, with creative
hand use exempt. Entity use only spawns offspring of the exact registered kind
when its carrier supports a baby form; mobs sharing a carrier remain distinct.
Custom spawners save the vanilla display carrier and the registered kind in
`SpawnData.entity."pumpkin:custom_spawn_kind"` (trial spawners store the same
field in their spawn potentials). A missing mod kind never silently becomes
a vanilla carrier. Replacing the spawner with a vanilla egg clears the custom
kind. Custom baby geometry beyond the carrier's own age support requires the
age/dimensions extension.

`spawn(world, pos, stack)` (offset 16 on 64-bit) uses the serialized item stack
format of `moddedmc:item_stacks` to spawn one creature at the center of the
given loaded block, at its base Y coordinate. Require `SpawnEggs::require_spawn`
at startup. The host resolves native egg type overrides and custom bindings
and applies the native spawn-item initialization, name, variants and entity
data without a player. Invalid stacks, privileged entity data, unloaded or
out-of-bounds positions, peaceful restrictions and cancelled spawns return
false. The operation never debits the stack: consume one egg only on true.
Older hosts still support the registration-only prefix.

## Structure mobs (`moddedmc:structure_mobs` v1)

Structure templates can name any registered mob by its namespaced id. The host creates
the mob with its registered carrier and attributes at the template's transformed
position. The host applies the template's rotation, health and persistence flag.

During registration, `on_load(reg, kind, callback)` attaches an initializer to a mob
staged by the same mod. Before the mob joins the world, the initializer receives its
borrowed handle and the named-root template entity NBT, up to 64 KiB. Mods can copy
their own saved properties onto the entity during the call. The normal mob spawn,
binder restore and chunk reload paths already have their own state and skip this hook.

The appended `add_spawn` callback registers a staged mob in a structure's natural
spawn override. For this callback, `SpawnDefinition.biomes` holds a structure ID
or tag expression. Within matching pieces, the new entries join the vanilla
structure pool for that category, or create one if the structure has none.
Use `StructureMobs::require_natural_spawns` to require the appended callback.

## Juvenile retention (`moddedmc:juvenile_retention` v1)

`mobs::require_juvenile_retention()?.enable(registry)` enables persistent
growth resets for marked baby animals and tadpoles. `eligible` checks for
an unmarked ageable baby or tadpole. `retain` marks it once. Non-animal
ageables can carry the marker but grow normally. Resets are independent of
vanilla golden dandelions and pause when the module is absent.

## Custom breeding (`moddedmc:custom_breeding` v1)

`mobs::require_custom_breeding()?.enable(registry, kind)` gives a registered
species persistent growth, love and cooldowns even on a carrier without a
baby form. It removes the carrier's ordinary BreedGoal. Register either this
mode or a live birth goal for a species. The mod supplies courtship and any
egg or delayed offspring.

Call `finish_pair(parent, mate, experience)` from that goal. Two different,
living, ready parents of the same custom species must be in love in the same
world. The host sends the breeding event without a child, ends love and
starts the usual 6000 tick cooldown for both parents even on cancellation.
Only a successful pair awards the breeder and drops the approved experience
under the mob drops rule. Record an egg only when the call returns true.

## Pig litters (`moddedmc:pig_litters` v1)

`mobs::require_pig_litters()?.set_litter(registry, [low, high], bonus)`
sets the inclusive native pig litter size. Both endpoints must be positive.
`Some([min, max])` enables golden carrot temptation and feeding and rolls
an independent bonus per parent fed one during this love period. Either
range accepts reversed endpoints. Only one module can register the rule.
Logical carrier breeding keeps its own offspring factory.

## Armor stand defaults (`moddedmc:armor_stands` v1)

`mobs::require_armor_stands()?.enable_arms(registry)` sets the initial arm
flag on new armor stands. Explicit `ShowArms` values take precedence.
The native stand handles equipment exchange, disabled slots and drops.

## Entity loot (`moddedmc:entity_loot` v1)

Use `container_loot::require_entity_loot()` for loot outside a death or a
container opening. Both calls roll a named table from the active datapacks
at the entity's precise position, with fresh randomness and world conditions.

- `roll_at(entity, table)` uses only the world and origin for a chest-style roll.
- `roll_gift(entity, table, tool, luck)` also sets the loot subject, the optional
  tool with its components, and luck. The ABI uses a zero-length tool for absence.

The sink receives occupied stacks in generation order as named-root NBT.
An empty successful roll returns an empty vector. Invalid identifiers, missing
tables, malformed tools and non-finite luck fail without emitting stacks.
The caller owns inventory updates and spawning any drops.

## Equine swimming (`moddedmc:equine_swimming` v1)

`mobs::require_equine_swimming()?.set_lift(registry, distance)` moves occupied
equines upward by the specified number of blocks each tick, respecting collisions.
The mount must be in water with water in the block directly below. The first
registration owns the rule and the distance must be positive and at most one.

## Mob death rules (`moddedmc:mob_death_rules` v1)

`mobs::require_mob_death_rules()?` provides two independent registration options.
`vexes_die_with_owner(registry)` inflicts generic kill damage on a live vex
when its loaded summoner is dead or dying. Missing or unloaded owners are ignored.
`guaranteed_villager_infection(registry)` converts eligible villagers on Normal
and Hard before the random roll, without transferring equipment. The conversion
retains trades, gossip, profession and experience and plays the infection event
at the villager. Neither option changes the difficulty setting.

## Slime splits (`moddedmc:slime_splits` v1–v2)

`mobs::require_slime_splits()?.magma_on(registry, damage)` selects magma cube
offspring when a vanilla slime dies to the specified built-in damage type.
Use a namespaced id such as `minecraft:hot_floor`. The decision is made at
the lethal hit and saved through the death animation. Other deaths, modded
carriers, and slimes too small to split keep their usual behavior.

Version 2 adds `mobs::require_registered_slime_splits()?.spawn_child(parent, position, initialize)`
for a dying registered mob's own logical species. The child gets a fresh native
identity in the parent's world, and inherits only native persistence, the rich
custom name, NoAI and invulnerability. The synchronous initializer runs on the
prepared actor before any world publication, so it can set the released size,
health and rotation. Returning false publishes nothing. Scoreboard tags,
effects, equipment, passengers and arbitrary custom data are not copied. This
prepares one child, not an atomic whole-cohort or cross-restart settlement.

## Living falls (`moddedmc:living_falls` v1)

`mobs::require_living_falls()?.register(registry, callback)` adjusts the distance
and vertical velocity used at the start of living fall damage, before immunity
and passenger propagation. The callback receives the namespaced mod mob id or
vanilla carrier id and a `LivingFall` by value. Return the input to leave a fall
unchanged. Adjustments run in registration order. The host ignores a result
with nonfinite values or a negative distance. Horizontal motion is preserved.

## Dragon fight drops (`moddedmc:dragon_fight_drops` v1)

`mobs::require_dragon_fight_drops()?.add(registry, tick, previously_killed, item)`
adds one item during the managed End dragon's death animation. Register the item first.
The saved animation counter selects the tick (1 to 200), and the fight's previous
victory flag distinguishes first kills from repeat kills. The drop appears at the dragon's
position with native random motion, immediate pickup and a cancellable item spawn event.
It is independent of the normal death loot table. Unmanaged dragons do not trigger it.

## Native mob advancement membership (`moddedmc:vanilla_mob_advancements` v1)

Request `mobs::require_vanilla_advancements` before worlds load. During registration,
`set_membership` accepts only a mod's already staged logical mob, once per kind.
Monster Hunter adds an alternative to the existing vanilla kill group and a separate
required Monsters Hunted group. Two by Two adds a separate required native offspring
criterion. The namespaced logical ID is the criterion name; carrier kills and births
remain separate. No rule can replace a vanilla criterion, reward, parent or display.
The native tree and its active rules are fixed at startup, not on a resource reload.

## Mob loot (`moddedmc:mob_loot` v1)

`MobLoot::suppress` assigns the empty death loot table to a registered mob.

`MobLoot::on_kill` at byte 56 registers a callback on a logical killer type.
The server provides the world, killer and victim before the native death loot
roll. Returning true selects the empty table for a mob victim. Separate
equipment drops and experience still use the native death flow.
The override is saved with the mob. Equipment drops and experience have their
own rules.

The append-only `MobLoot::select_default` operation selects a different native
entity loot table from the registered mob's namespace while its original
registered default is active. Call it from the death callback when choosing by
mob state; an explicit override (other than the identical default ID) or
suppression is left alone, and the native seed, damage context, Looting and
mob-drop rules remain in the native loot path. Older hosts expose only suppress;
use `require_select_default` during startup to require the appended field.

The appended `killer_looting_bonus(reg, kind, bonus)` stages a positive additive Looting level for a registered logical killer. It applies to the native victim loot roll and equipment drop chance in death contexts, not to other enchantments or ordinary loot rolls. SDK: `require_killer_looting_bonus`, `killer_looting_bonus`.

## Direct mob health (`moddedmc:mob_health` v1)

The standalone table starts with its byte size and exposes
`set_health(EntityRef, f32) -> bool`. It accepts finite positive health up to
the maximum of a living registered mod mob. The operation updates tracked
health directly and skips attack or healing events. Use
`mobs::require_health()` at startup and `MobHealth::set` in a callback.

The appended `moddedmc:mob_health` v1 field `set_attribute_base(entity, attribute, value)`
updates a vanilla base attribute on a registered mod mob. Require it with
`MobHealth::require_attributes()` before using it.

The appended field `set_death_animation_ticks(entity, ticks: u8) -> bool`
sets the removal delay for a dying registered mob. The default is 20 ticks;
zero and living entities are rejected. Check `MobHealth::require_death_animation()`
before using it.

## Named attributes (`moddedmc:attribute_modifiers` v1)

The table begins with its byte size. `set(entity, attribute, id, amount, operation, permanent)`
sets or replaces a named modifier on an existing native living-entity attribute, including
players. Operations are 0 (add value), 1 (add multiplied base), 2 (add multiplied total).
The base and other modifiers are preserved. Use a unique namespaced id, such as
`alexsmobs:roadrunner_speed`, and a finite amount. Permanent modifiers are serialized
by the native entity; transient modifiers are not. Repeating the same call does not resend
attributes. `remove(entity, attribute, id)` is idempotent. Invalid ids, unknown attributes,
and nonliving entities return false. Both calls update native client attributes on a change.
Require this table using `mobs::require_attribute_modifiers()` during startup.

## Mob lifecycle (`moddedmc:mob_lifecycle` v1)

This independent size-prefixed table is available through
`mobs::require_lifecycle()`. Existing mob tables and layouts are unchanged.

The optional carrier bit `NON_CONTROLLING_MOB_RIDERS` (128) keeps a real
mob passenger from controlling the registered mount. Seats, mounting and
player steering rules are unchanged. Older hosts reject registration with
this bit.
`configure(reg, kind, suppress, tick, travel)` attaches optional synchronous
callbacks to a mob type staged in the same registration. Each type may be
configured once; unsupported suppression bits or unstaged types are rejected.
The SDK uses one tick and one travel handler per library; handlers may dispatch
using `Mobs::kind`. Require the content and entities interfaces during startup
to receive typed world and entity handles in callbacks.

- `tick(world, mob)` runs once after the native mob tick for each living,
  nonremoved managed mob. Registration applies again on chunk load.
- `travel(world, mob, input)` runs immediately before effective-AI movement
  (excluding client-controlled riders). Returning a finite replacement vector
  selects standard native travel with that input, including collision, gravity
  and friction. Returning no replacement preserves the carrier's travel.
  This also permits zero input while an animal is stationary, without freezing
  its physics. Entities with arbitrary callbacks use conservative tick reach.
  Mobs without either callback bypass its dispatch via the corresponding
  native per-entity flag; they do not look up the registered kind on each tick.
  A mod can keep a countdown in its mob state and publish a visual pose through
  `mob_presentation` without reserving MOVE/LOOK goal controls.
- `carrier_behavior::EGG_LAYING`, `FLUTTER` and `CURL` independently disable
  native egg laying, wing flutter/slow falling and armadillo shell rolling,
  respectively. They do not suppress the carrier's other goals or lifecycle.
- `age(entity)` returns native signed age ticks for ageable mobs.
  `name(entity)` returns plain text with a custom name taking priority.
  The appended `no_ai(entity)` reads the native mob flag without serializing
  NBT; returns no value for non-mobs or older host table prefixes. The appended `monster_class(entity)` returns the native carrier Monster classification; logical mods can distinguish their own species independently.
  The appended `monster_category(entity)` is available through
  `mobs::require_monster_category()`. It tests the carrier's spawn category and
  accepts dead entities. It includes kinds such as ghasts and slimes that do not
  inherit the native Monster class.
  `attribute_base(entity, attribute)` reads the unmodified base value of a
  recognized attribute on a living entity, without serializing its NBT.

The appended table is available through `mobs::require_behavior()`.
`configure_move_control(reg, kind, callback)` calls the mod after navigation
and before ordinary steering. The callback receives the selected native
waypoint and speed, or no waypoint when navigation did not supply one.
Returning true skips the stock move controller for this tick. Travel,
collision, and the look and jump controllers still run. The host holds no
navigation or movement-controller lock across the callback. Mobs with this
callback use conservative tick reach.
`set_experience_reward(reg, kind, reward)` sets the species' exact experience
drop amount, including zero. `carrier_behavior::SLIME` disables native slime
touch attacks, squish ticks, splitting, and size-based changes on NBT load.
It is supported for the slime carrier with the appended table. Its flag is
32; the previously allocated bat roosting flag remains 16.
Managed goals can use `goal_control::REDUCED_TICK` for the native
non-urgent goal cadence.

`mobs::require_policies()` requires two more registration fields.
`set_daylight_burning(reg, kind, enabled)` at byte 128 explicitly selects or
suppresses the native sunlight ignition check for a logical species. Normal
fire and lava handling is unchanged. Without a policy, the carrier's native
daylight behavior applies. The policy is restored when a saved mob loads.
`set_base_experience_reward(reg, kind, reward)` at byte 136 replaces the base
reward and retains the native 1?3 XP bonus for each eligible equipped slot when
the base is positive. Guaranteed drops are excluded. Both XP setters share the
same registration slot, so using both for one kind returns a duplicate error.
The extended v1 table is 144 bytes on 64-bit hosts.

The lifecycle environment extension provides three per-kind policies. The Rust SDK exposes
fluid push and fire immunity through `mobs::require_environment()`. The ABI slot `add_standing_fluid(reg,
kind, fluid)` at byte 144 lets a logical species stand on the source surface of
a fluid family, vanilla or native, as `Mob.canStandOnFluid` and
`LiquidBlock.STABLE_SHAPE` do for striders: the mob collides with the upper
half of a source block that has no matching fluid above it, and travels on land
rules while standing in that fluid. Flowing blocks and submersion are
unchanged. Call it once per fluid family. `set_pushed_by_fluids(reg, kind,
pushed)` at byte 152 sets `Entity.isPushedByFluid`; with `false`, currents no
longer move the mob, while fluid contact, swimming and drowning still apply.
`set_fire_immune(reg, kind)` at byte 160 adds ignition, fire and lava immunity.
A carrier type that is already immune stays immune. All three policies apply
again when a saved mob loads. The environment prefix is 168 bytes.

The optional `MobLifecycleV1Push` extension appends `exclude_push_pair(reg, first, second)`
at byte 168 (176 bytes total on 64-bit hosts). Call
`mobs::require_push()?.exclude_pair(reg, first, second)` after staging both mob kinds.
The host excludes each kind from the other's living push and cramming checks,
including after a reload. Repeating the same kind excludes pushes between its
members. Unknown or unstaged kinds fail registration, as does a duplicate pair
in either order. Other neighbors, attack knockback and collision with blocks
keep their usual behavior. Older hosts fail the extension size check.

The optional `MobLifecycleV1WitchCarrier` extension appends
`suppress_witch_self_drink(reg, kind)` at byte 176 (184 bytes on 64-bit
hosts). Use `mobs::require_witch_carrier()?.suppress_self_drink(reg, kind)`
only after staging your logical kind with the Witch carrier. This leaves
the Witch rendering and other native behaviors intact, but prevents the
carrier's own potion-drinking tick from taking over the authored hand.
It applies again on load. Native Witches and other logical kinds keep their
existing behavior. Older hosts fail the extension size check.

Callbacks and returned data use borrowed handles for the current call only.

## Mob presentation (`moddedmc:mob_presentation` v1)

The standalone size-prefixed table begins with
`set(world, entity, pose, variant) -> bool`. The Rust SDK exposes it through
`mobs::require_presentation()`. Publish only transient visual state from the
mod's authoritative simulation; private saved mob bytes are never sent. Pose
and variant are case-sensitive ASCII names up to 64 bytes, restricted to
letters, numbers, underscore, hyphen and dot. Empty names mean default.
Unknown registered mobs, mismatched world/entity identity and invalid names
are rejected. Repeating the same pair preserves its animation age; changing
either starts a new presentation. The state is sent to current and newly
tracking clients and is removed from the host when the entity unloads.
Mods republish from their simulation after reload. The operation does not
change movement, collision, damage, persistence or native carrier metadata.

The appended operation at byte 16, `set_parts(world, entity, parts, count)`,
replaces the complete transient sample (up to 64 unique nonempty part names,
each using the same name grammar). Every `MobPartTransform` supplies a
translation in model pixels, rotation in radians, scale multipliers and
visibility. Translation and rotation are finite within ±4096; scale is finite
within 0–16. The two UV scale components also accept finite values from 0
to 16, defaulting to one in the SDK. An empty slice clears the sample. Rejected input changes nothing.
Part samples do not restart the named pose or affect physics. Current samples
are replayed to late trackers and republished by the mod after reload. On
64-bit targets the part-sample prefix is 24 bytes; `set` keeps its original
16-byte prefix. Use `mobs::require_presentation()?.require_parts()?` before
calling the SDK's `set_parts` with borrowed `MobPart` values.

The appended operation at byte 24, `set_scatter(world, entity, sample)`,
replaces one compact repeated-root-part sample; null clears it. The borrowed
`MobPartScatter` names a template part, gives an inclusive one-based u32
instance range (`first`, `last`), previous last index, u32 seed and tick
clock, merge progress (0–1), spread and bob amplitude (0–16), a row-major
3×3 basis and origin (finite within ±256), and scale multipliers (0–16).
The model definition supplies wave frequencies, phase and a bounded draw
budget. A sample has constant wire size regardless of the declared count;
it never changes the authoritative gameplay count. Rejection leaves the
previous state intact. The 32-byte table preserves both older prefixes.
Use `mobs::require_presentation()?.require_scatter()?` and the SDK's
borrowed `MobScatter` value; `None` clears it.

## Save-global data (`moddedmc:saved_data` v1)

This table exposes a save-global NBT snapshot to drop-in mods without tying data to a
loaded chunk, block entity or process-local world pointer. It is available by exact
`HostApi::get_interface("moddedmc:saved_data", 1)`; the table begins with its byte `size`
and contains:

- `register_key(Reg, Str name, *mut u64 out) -> i32`: stage a mod-local name (1–128
  lowercase ASCII bytes: `a-z0-9_.-/`, no empty, `.` or `..` path segments). A successful
  registration returns a nonzero process-local handle; the handle is activated only when
  the entire mod registration succeeds. Duplicate names within a registration fail.
- `read(WorldRef, u64 handle, Sink) -> bool`: return the complete value under sink key 0,
  or false if it has never been written or the handle/world is invalid. An empty stored
  payload is distinct from a missing key.
- `write(WorldRef, u64 handle, Str bytes) -> bool`: atomically replace the in-memory value;
  return false for invalid input or a payload larger than `MAX_SAVED_DATA_BYTES` (8 MiB).
  No borrowed pointer is retained. Data is scoped by the mod id associated with its
  registration handle; another mod cannot accidentally register the same persistent key.
- Appended optional `commit(WorldRef, u64 handle, Str bytes) -> bool`:
  synchronously replace the value and persist the complete save-global snapshot using
  the same atomic file replacement as inventory transactions. A failed commit leaves
  the previous in-memory value intact. SDK `SavedData::commit` returns `None` on
  hosts with only the original table, and `Some(false)` on failure. This is a
  durable claim for effects that must not be replayed (e.g. corpse item spills);
  it does not atomically commit chunk entities or player inventories. A crash after
  the claim but before those effects are persisted can lose them.

The payload is opaque bytes. Mods can use named-root binary NBT, JSON or their own stable
encoding. The host stores owner-qualified keys in a save-global snapshot at
`<save>/moddedmc/saved_data.nbt`, separate from per-dimension world data. It loads once per save and flushes dirty data on world save and shutdown via an atomic temporary file rename. Corrupt or unreadable files fail closed without silent replacement. A crash before world save can lose recent writes; `write` does not flush immediately. Each save is bounded to 64 MiB and 4096 keys and shared by all its dimensions. The host never loads chunks; `WorldRef` is borrowed for the current callback only.

| Interface | Operation | Contract |
| --- | --- | --- |
| moddedmc:saved_data v1 extension | compare_transfer(world, source_key, source_before, source_after, destination_key, destination_before, destination_after) | Appended after commit (byte 40 on 64-bit). Both distinct registered records must already be durably present and match their exact preimages. The host journals both replacements in a single durable decision; false means no decision committed. The caller owns item accounting in opaque bytes and must not separately write either replacement. Use SavedData::compare_transfer; older hosts return None. Legacy write and commit remain single-record operations. |


Mods require this interface in `Mod::start`, reserve their handles in `Mod::register`,
and read from the first appropriate world callback after worlds load (e.g. the registered
Create content-tick callback). Do not read a world in `Mod::start`; do not persist
handles across restarts. Use SDK `saved_data::{require, SavedData, Key}`. A server lacking
the named table fails the mod's `start` requirement without changing ABI major 1.

## Checked saved data (`moddedmc:checked_saved_data` v1)

Call `saved_data::require_checked()` when a saved record can change
outside the mod's own lock, for example when the host collects an
inventory on death. Keep the bytes returned by `SavedData::read` and use
them as `ArchiveEdit::expected`. Absence and an empty value are distinct.
The host compares the entire image while holding the save lock.

`CheckedSavedData::write` replaces the in-memory record on a match and
uses the normal save lifecycle. `Change::commit_checked` makes the same
comparison as part of the menu checkpoint, including the owner check and
player inventory update. A mismatch leaves both the record and the trial
click uncommitted. Read fresh state before retrying. A mod must also check
the open menu's `before_slots()` against its backing inventory.

The optional 32-byte table appends `flush_funded(world, key, expected)` at byte 24.
It syncs a nonempty present preimage only if the registered record still matches
and no other checkpoint owns it. It never takes a replacement or pays anything.
Both the comparison and the save use the normal flush fence. A later ground-drop
transaction must still compare its own preimage. Older hosts refuse this operation.

## Player damage (`moddedmc:player_damage` v1)

Require `player_damage::require()` during mod start. The independent 64-bit
table is 24 bytes: size at byte 0, `on_pre_damage` at byte 8, and
`last_damage_type` at byte 16. A mod may register one global synchronous
callback with a borrowed world, player and exact incoming damage registry key
(including datapack types). Returning true rejects the hit before health,
armor wear and hurt cooldown change; dispatch stops at the first veto.
The callback is independent of equipped items and applies to unarmored players.
`last_damage_type` copies the player's previous damage registry key through
the supplied sink, returning false if absent or expired (40 ticks).
During a pre-damage callback this is still the previous hit, not the incoming
key; a veto does not replace it.

## Living knockback (`moddedmc:living_knockback` v1)

Require `living_knockback::require()` in `Mod::start`. The independent 64-bit
table is 16 bytes, with `size` at byte 0 and `on_strength` at byte 8. Register
one synchronous, read-only strength policy per mod during `Mod::register`.
Each callback borrows the world, living victim and optional native credited
attacker (kill credit at the time of the hit), plus the original and current
knockback strengths as `f64`. It returns the adjusted strength, or the current
strength to leave it unchanged. Policies compose in registration order;
non-finite results and SDK callback panics leave the current strength unchanged.
Handles are valid only for the call. The native calculation applies ordinary
knockback resistance, direction, velocity and player synchronization after the
policy. Raw entity pushes, explosions and mob-specific overrides that bypass
the ordinary living knockback calculation are unaffected.

## Managed recipe book (`moddedmc:managed_recipe_book` v1)

Require `managed_recipe_book::require()` during startup. The 16-byte table
contains `size` and `attach` (byte 8). Attach to the exact currently open
managed menu kind and inventory key after a successful open. The borrowed
layout names one to nine distinct writable input slots, a separate result
display slot and an optional serving-container slot. No existing menu or ABI
table changes. Wide, infinite or control slots cannot be recipe inputs.

The catalog callback is read-only and receives the original opening context.
Emit one UTF-8 JSON array (sink key zero); each object contains `id`, `group`
(optional string), `category`, `shaped` (optional boolean), `always` (optional
boolean), `ingredients` (ordered arrays of canonical item IDs), `result` (saved
ItemStack NBT byte array), and `container` (optional saved ItemStack NBT byte
array). The host resolves alternatives and rejects malformed catalogs. Unless
`always` is explicitly set, a recipe appears only after a completed advancement
awards its ID. Reload invalidates cached catalog generations. The negotiated
client receives display stacks and per-menu identities; selection is validated
against the active view, token, sequence, generation and recipe visibility.
Placement uses the managed menu's existing durable transaction, preserves
components and non-input slots, and rejects insufficient inventory space
without changing any stacks. A rejected placement may be rendered as a ghost.

## Player death drops (`moddedmc:player_death` v1)

`on_drops(reg, callback)` stages one callback per mod. Call it through
`player_death::require()` in `Mod::start` and
`PlayerDeaths::on_drops` in `Mod::register`. The callback borrows the player,
world, UUID, death position and a batch of saved ItemStack NBT. Slots
0–8 are the hotbar, 9–35 are storage, 36 is feet, 37 is legs, 38 is chest,
39 is head and 40 is the offhand. Use the world to query the death dimension.

The host invokes the callback with inventory locks released, before
removing the pending inventory stacks. Empty batches, retained inventories and
items destroyed by Curse of Vanishing do not enter the callback. Call
`Death::claim(key, record)` to save a record of the entire batch under
one of the mod's saved-data keys. The host persists the exact player preimage,
then commits the archive replacement and player debit in the same durable
transfer journal. The claim settles the player file before retiring the
live inventory. A rejected claim leaves the batch available. The first
successful claim suppresses world drops and
stops dispatch, even if the callback fails after it committed. If no mod
claims the batch, the engine drops each stack normally. Callbacks for
different players can overlap.

The claim covers one live death event. Startup recovery completes a durable
claim interrupted after the journal write, before players join. An unavailable
player checkpoint, stale batch or unchanged archive record rejects the claim;
the normal drop path remains available. No interface layout changes are needed.

`tests/scenarios/abi-player-death.txt` exercises accepted and declined
claims, a failed write, keepInventory and saved data after a restart.

`player_death::require_context()` requires the appended
`PlayerDeathV1Context::on_drops_with_context` at byte 16 (24-byte table).
It lends the original context followed by the immediate causing player's
UUID, if any, and fatal damage registry key. It observes eligible empty
batches too; `Death::claim` rejects an empty batch. Legacy callbacks remain
nonempty-only. Both callback kinds share registration order and the first
committed claim stops dispatch. The extended callback is not a general death
notification: canceled deaths, spectators and keepInventory remain excluded,
and an earlier claimant's batch is not delivered to later observers.

`tests/scenarios/abi-player-death-context.txt` checks exact fatal attribution,
empty-batch observation and the legacy claim ordering.

## Death inventories (`moddedmc:death_inventories` v1)

Use `player_death::require_inventories()` to register either a provider
with `provide::<I>(registry, key)` or a recipient with `on_drops`. These
share the one death registration per mod with the earlier death hooks.
Retained inventories still use the separate observer below.

Before offering a batch to recipients, the host lends each provider the
player UUID and its own saved-data archive. `DeathInventory::plan` must
leave live state untouched. Return a changed archive and the nonempty
saved ItemStack NBT images removed from it. The host skips planning when
there are no combined recipients. It accepts up to 256 additional stacks
per death, with 8 MiB each for all stack bytes and all provider archive
images (before and after together). The transfer journal's total size
and participant limits also apply.

Combined recipients see the ordinary death context followed by additional
drops. Use `Drop::is_additional()` to identify their batch-local ordinals
starting at 41. A death with only additional drops can be claimed. Earlier
interfaces see only native slots. One successful `Death::claim` journals
the recipient archive, player debit and every included provider edit
together. A stale preimage rejects the transfer. Each provider outside a
committed claim gets one `unclaimed` call to perform normal drop handling,
including when a legacy recipient claimed the player's native slots.

## Player death with retained inventory (`moddedmc:player_death_with_kept_inventory` v1)

Use `player_death::require_kept_inventory()` and
`PlayerDeathsWithKeptInventory::observe` to stage one observer per mod.
The host calls each observer after an accepted, non-spectator death with
`minecraft:keep_inventory` enabled, while the inventory is still available.
The callback borrows the player, world, player UUID, death position,
immediate causing player UUID when present, and fatal damage registry key.
It supplies no drop batch or claim operation. The drop interface still
excludes these deaths. Callbacks for different players can overlap.

`tests/scenarios/abi-player-death-context.txt` exercises the observer's fatal
attribution and verifies that the retained inventory remains with the player.

## Actor projectile contacts (`moddedmc:actor_projectile_contact` v1)

Use `projectile_world::require_actor_contact` for mod-controlled native
projectile actors. Report a loaded block contact with its exact world
point, optional same-world owner and arrow classification. The host
runs the block's native projectile behavior and emits the land event.
Report an entity contact with the borrowed shooter, target, hit point,
damage and piercing flag. The host dispatches native damage attribution,
arrow fire and embedded arrows on eligible targets. Its result distinguishes
accepted damage, a rejected hit that should bounce, and a rejection that
leaves the arrow in flight. The loaded-cell sweep reports the first native
collider or the first unknown cell, treating positions outside build
height as air. Mods retain missile motion and pierce limits.

## `moddedmc:world_explosion` v1

`effects::require_world_explosion()` exposes `explode_keep(world, position, power)`.
The center must be finite and in a loaded, buildable cell. Power must be finite
and in the interval (0, 64]. The explosion uses native entity damage, knockback,
sound and particles with no source entity, block destruction or ignition. A
true result means the call reached the native explosion handler, which can
still be canceled through the normal engine event.

The cumulative V3 field `exact_cell_without_loot` runs an individual native
block explosion callback after replacing the expected loaded cell. Engines
still apply cell and mod protections. The supplied finite center and power are
callback context only: the call does not trace rays, apply an area entity hit,
spawn generic block loot, or start fires. The block's own callback can have
effects, such as priming a TNT entity. Size-check with `require_exact_cell`
before requiring this operation at mod initialization.

## Durable MOB explosion queue

`Effects::require_queued_mob_explosion` requires the appended
`EffectsV1::queue_mob_explosion` operation. Supply a stable, nonzero job
UUID, a loaded center, a power above 64 through 1453, the fire flag and the
optional causing entity UUID (all zero bytes means absent). The server
acknowledges the request after writing it to the dimension's blast queue.
The first accepted request owns its UUID. Retrying that UUID acknowledges the
original request, including after restart.

Clean shutdown checkpoints the ray, entity, terrain or fire cursor after
saving the level. An abrupt exit replays from the last written checkpoint,
including any world effects applied since then. The queue keeps loaded-world
semantics and resumes recovered jobs when the center chunk is loaded. The
damage event resolves the saved causing UUID when that entity is live.

## Actor hopper automation (`moddedmc:actor_hopper` v1 and v2)

After registering a persistent actor kind, use
`containers::require_actor_hopper` and `ActorHopper::register` to offer
opaque actor inventories to native block hoppers. The callback receives
the hopper position and direction when no native or custom block
container supplies that transfer. Return `None` for actors without an
inventory and `Some(false)` for a live inventory that cannot move an item.

`ActorHopper::transfer` compares the exact actor payload and applies one
native slot delta alongside an opaque saved archive replacement in the
transfer journal. Push compares the entire native source stack and
removes one item. Pull accepts one exact item and a native destination
slot. The actor must still be alive and overlap the hopper's search cell.
The borrowed transfer token belongs to the current callback and can
settle only one move. Use `Managed::mutate` to publish changed slots to
open views under their shared guard after the transfer succeeds.

Version 2 adds dropper pushes and enabled hopper minecart pulls. Register
with `containers::require_actor_hopper_automation`. Use the event token to
read the native slot count, get the offered source stack or check whether an
exact one-item stack fits a destination slot. A dropper exposes only the slot
selected by the redstone pulse, and an inventory that rejects the item keeps
it in the dropper. The hopper minecart uses the journaled root entity record.
Block hoppers retain their native cooldown and the same transfer behavior.

## Native Campfire cooking input (`moddedmc:campfire_inputs` v1)

Use `containers::require_campfire_inputs()` for deposit-only machinery. `matches` recognizes
the native normal and Soul Campfire states. `accepts` is a read-only quote for one exact
native stack against the currently loaded block and active cooking recipe; it never
claims a slot or starts a timer.

`insert` settles the first available native slot, its real recipe duration, and the
caller's exact owned paying content cell together. A changed state, full or incompatible
Campfire, or stale paying cell refuses without spending the stack. This exposes no
generic native Campfire inventory write or extraction.

## Native Jukebox record exchange (`moddedmc:jukebox_records` v1)

`containers::require_jukebox()` reads the exact native record, or checks whether
the empty native slot accepts one exact playable item. Neither read changes
playback. `compare` inserts or takes a record with one changed content-entity
participant owned by the current module's serial tick. Supply the loaded
Jukebox state and exact before/after record bytes; one side must be empty.
An occupied, stale, replaced or otherwise unavailable cell refuses without a
debit. Both physical sides are saved together, then the native record event
and redstone state are published. The API does not create a free record,
force-load a Jukebox, or overwrite its occupied slot.

## Linked overflow debit (`moddedmc:linked_overflow_debit` v1)

A registered owner may add `ContainerItemPlansV3` capacity beside its pure
snapshot view. It receives one exact component-bearing unit, not a live
inventory. Unknown and rejected item policies are not proof of fullness.

After the caller rules out the other eligible destinations, an actual owned
serial route may condition one exact physical native slot debit on a full
registered provider in another loaded dimension of the same save.
`containers::require_linked_overflow_debit` rechecks both exact route contacts
and read-only cell snapshots and recomputes fullness before the native debit.
The far provider and its inventory are not edited by this action.

## Pure container item plans (`moddedmc:container_item_plans` v1)

The `insert` and `extract` callbacks propose a replacement cell image without mutating the live container. Settle the proposed image and any carrier custody through the separate durable compare operation, using the exact cell incarnation and archive preimages. Require the interface with `containers::require_item_plans()`.

The optional v2 snapshot suffix also serves opted-in providers in a different **loaded dimension of the current save**. Register the existing pure Insert/Extract plans first, then an owner-registered sparse sided view. The host borrows only the exact cell state, incarnation, and NBT from the live provider and supplies no world handle to the pure view. Each quote rechecks the unmodified preimage. Legacy provider callbacks still require their original serial world tick; do not use the suffix for a provider that needs live recipes, a compound inventory, or an independently saved archive. Settlement still belongs to the existing coupled compare that pays the player or linked device.

## Linked item transfers (`moddedmc:linked_item_transfer` v1)

Use `containers::require_linked_item_transfer()?.compare` to move one exact
stack between **different loaded dimensions of one save**. Both worlds must
belong to the same live server. Borrow the other dimension through
`loaded_worlds`. For a local move use the existing container, mixed transfer
or multi-entity interfaces.

Each end is either a native slot or one registered content block entity.
Pass exactly one non-null descriptor per end. Native slots use the loaded
state, face, logical slot and complete saved stack (empty bytes for an empty
destination). The host applies the same sided and ticking-inventory checks
as mixed item transfer v3. The source and destination share one nonempty
moved stack, including its count and components. For each opaque content
entity, supply the exact state, incarnation and saved NBT plus a replacement
that accounts for that debit or credit. The host checks the images and
the caller owns the contents of its custom format.

The host pins both worlds and commits all changes in one journal decision.
False leaves both ends unchanged. Re-read the inventories and retry on a
later tick if a world is busy. Never issue a separate refund.

## Linked item actions (`moddedmc:linked_item_actions` v1)

Call `containers::require_linked_item_actions()` to join a `LinkedItemEnd`
to a player action. The endpoint has the same exact preimage and sided
slot semantics as linked item transfers. Both worlds must be live on the
same server and save.

- `place` debits exactly one item from another dimension and places its block
  in the player's current world. Pass the full one-item stack, destination,
  expected air or liquid state and selected replacement state. The host
  checks the item, reach, permissions, world border and placement before
  committing both changes. Use the existing local operations for same-world
  placement.
- `collect` accepts only the ground entity and world currently lent to the
  mod's `on_pickup` callback. Supply the complete ground stack, positive
  accepted count and a destination in this or another dimension. A content
  destination must belong to the callback's mod. Its replacement must
  account for the accepted count. Refresh the entity image after a partial
  credit. A false result leaves the ground stack and destination unchanged.

## Linked inventory transfers (`moddedmc:linked_inventory_transfer` v1)

Use `containers::require_linked_inventory_transfer()` to operate on a loaded
inventory in another dimension of the same save. Pass the storage world's
borrowed handle, even when the player has a menu open in a different world.
The player and storage must belong to the same running server and save root.
Both dimensions' lifecycle guards must be available. The host checks the
open menu, cursor, exact slot images and any block incarnation before a
journal decision. Inventory overflow appears in the player's dimension.

The size word is followed by four embedded tables with their own size words.
`deposit` and `withdraw` use the native v1 slot layouts. `content` uses the
content inventory v1 layout. Only the catalogue methods gain remote access.
`place` still requires the player's world. `archive` uses the archive slot
v2 layout with v3 ticking inventory support. It permits exact withdrawal into
the shared archive during a serial content tick in the same save. The foreign
slot still requires its own checkpoint. No lookup loads or generates a chunk.

## Content inventory transfers (`moddedmc:content_inventory_transfer` v1, v2)

Use `containers::require_content_inventory_transfer()` from a deferred catalogue
action for a loaded content block entity in the player's dimension. Supply the
open menu kind and inventory, exact cursor and a `ContentEntityEdit` with the
state, incarnation and complete old and new NBT. The caller must account for
all items in the opaque replacement. The host rejects stale or unchanged cells.

`deposit` debits a positive count from the cursor (slot -1, empty slot bytes)
or an exact physical main inventory slot 0 through 35. `withdraw` credits one
legal stack to the matching cursor or inventory, journaling overflow drops.
The host validates the same open view and player image as native container
transfers and settles both owners in one recovery decision.

For a remote without a menu, `to_inventory` delivers a stack to a player in
a loaded dimension of the same save. `place` requires a matching single item
and a destination in the player's world. It uses the native transfer's reach,
protection, block item and default entity checks. Both calls require a changed
source cell and reject stale preimages. The table has a size word followed by
`deposit`, `withdraw`, `to_inventory` and `place`.

Version 2 appends `withdraw_result`. Use `containers::require_menu_result_transfer()`
for a managed view with `ResultActions` enabled. The host checks the open
view, exact cursor and changed content cell in the player`s dimension.
Pass one legal result stack, its inventory or cursor destination and up to
nine additional stacks left over after updating the source. Extra stacks
enter inventory in order before an inventory result. Each insertion sees
the previous insertion, including the selected slot and offhand. Inventory
overflow becomes journaled player drops. A cursor result must fit completely.
The whole payout and cell replacement commit together or leave both intact.
The caller owns the recipe, permissions and accounting of the opaque cell.

## Native container deposit (`moddedmc:native_container_deposit` v1)

Use `containers::require_native_container_deposit()` from a deferred menu
action. Pass the exact menu kind and inventory, cursor image, destination
block state, logical slot, face, count and complete destination stack. Empty
bytes mean an empty slot. The player source is either the cursor (`None`,
wire slot -1 with empty slot bytes) or a physical main inventory slot 0–35
and its exact stack. A main inventory debit preserves the cursor.

The host checks the open view, live and saved player images, loaded container,
face and insertion limits. It derives the transferred stack from the source
and journals both owners together. A rejected transfer moves nothing. For
multiple slots, update the source preimage after every successful deposit.
Only the same dimension and the native inventories supported by withdrawal
are eligible. The v1 table contains a size word and `deposit` at byte 8 on
64-bit hosts.

## Native inventory transfer (`moddedmc:native_inventory_transfer` v1, v2, v3)

Use `containers::require_native_inventory_transfer()` to move items between
a sided native slot and a player's inventory in the same loaded dimension.
`deposit` consumes the requested count from a main inventory slot (0–35).
`withdraw` inserts the exact extracted item and drops any overflow at the
player. Both check the supplied state, face, slot and full stack preimages.
The cursor stays unchanged. There is no menu requirement, so the caller must
verify any screen, device binding, range and access rules before the call.

Pass an optional `player_transactions::SlotEdit` to guard a device and
update its components, for example to pay an energy cost on a remote.
The extra slot must be in the main inventory or offhand and must contain
the same nonempty item and count after the edit. A stale image or overlap
with a transfer slot rejects the whole operation. Inventory, native storage,
device and any overflow share a single journal decision. A block-use
transaction also compares and updates the staged hand. Nested hand uses,
item-use transactions and unsaved players are rejected.

The v1 table is three machine words, with `size` at offset zero, `deposit`
at one word and `withdraw` at two. A null device pointer skips the edit.
All handles, descriptors and stack bytes are borrowed for the call.

Version 2 appends `transfer_menu`. Use `containers::require_catalogue_transfer()`
for a deferred click on a registered catalogue. Pass its exact `CatalogueView`,
one `LinkedItemEnd` in the same dimension (either a native sided slot or a
content cell), the full moved stack, a `CatalogueEnd` and an optional device
slot edit. The wire values are -3 for inventory credit, -2 for cursor credit,
-1 for cursor debit and 0–35 for a debit from that physical slot. Only a
physical debit supplies the extra source stack. Supply the complete cursor
in every case, including empty bytes for an empty cursor.

The host checks the live view and preimages and rejects overlapping devices,
changed component identities, invalid counts or insufficient capacity. This
operation never drops overflow. The mod accounts for items inside opaque
content cells. When one click spans several slots, supply the paid device
image as both expected and replacement after the first successful movement.

Version 3 appends `deposit_carried`. Require
`containers::require_carried_inventory_transfer()` for a direct placed
interaction without an open screen. It checks the full preimage of one physical
main inventory slot (0–35) or the offhand (40), one sided native slot or content
cell, and the exact moved count and components. The destination may be in an
already-loaded dimension in the same save. The cursor is unchanged; staged
block-use hands are updated and equipment slots are rejected. The caller owns
gameplay admission and opaque-cell accounting. Successful partial moves use
the actual residual stack as the next source preimage.

Version 4 adds `containers::require_catalogue_bucket()` for a managed result
click that spends one plain bucket from a sided native inventory and fluid
from owned storage cells. It also supports checking whether a loaded
native inventory can be inspected without unpacking deferred loot.

Version 5 adds `containers::require_player_bucket()` for a real non-menu
world interaction. Call it during the owning mod's serial tick and pass the
exact owned fluid cells. With `carried`, the first bucket of any component
variant in main inventory, then offhand, pays one. Otherwise a player
carrying any bucket is refused, and the mod pays with its storage cells or
selects an exact plain bucket in a native sided slot and includes an
unchanged owned bridge cell beside it. The host inserts the filled result
after payment or drops it once at the player when it does not fit.
The cursor stays unchanged. The native slot, fluid debits, and ground
publication use one existing player-transfer decision; no block state is
replaced.

Version 6 adds `containers::require_linked_carried_catalogue_bucket()` for
one real managed catalogue click by a Survival player. Supply an empty cursor
preimage, the actual normal or quick gesture, and exact changed fluid storage
cells owned by this menu's module in a different world of the same save.
The caller resolves and authorizes the live link and measures the fluid debit.
The host pays one plain bucket from main inventory before offhand, then returns
one water or lava bucket on the empty cursor, or to the first free main slot
after payment for quick move. If no space is available, nothing is moved.
The cell and player updates settle together; no ground drop, device payment,
or network-provided bucket is admitted through this version.

Version 7 adds `containers::require_linked_carried_catalogue_deposit()`.
The actual typed cursor pickup or exact Shift-clicked main slot must pay one
plain water or lava bucket. A real, already authorized insert gesture uses
the same cursor route. Preview, wheel, drag, arbitrary inventory slots and
non-plain liquids are refused. The owner supplies exact authorized loaded
cell participants in another world of the same save, accounting for one
whole measure. The host replaces the paid item with a plain empty bucket in
the same cursor or main slot with those cell changes, or makes no change.
Version 6 withdrawals and same-world routes are unchanged.

Version 8 adds `containers::require_linked_catalogue_fluid_container()`.
An authenticated typed catalogue can fill or drain a real singleton cursor
container, or drain the exact Shift-clicked main-inventory singleton. The
server repeats the registered item's immutable fluid plan for the exact
component-bearing measure, then compares and replaces just that container
with the exact loaded participants owned by the current menu in another
dimension of the same Survival save. The mod resolves and authorizes the
link and supplies the corresponding amount in its cell proposal. Preview,
other gestures, stacks, foreign cells, separate archives and output overflow
are not accepted. Versions 6 and 7 still service native plain buckets.

Version 9 adds `containers::require_linked_network_catalogue_bucket()`.
When no matching plain bucket exists in main inventory or offhand, a real
empty-cursor sample click can buy one filled water or lava bucket from
the linked network. The owning mod supplies its exact loaded remote
participants, including the actual plain item payment and whole fluid
debit. The host rechecks the payer order in the player's save image and
settles those images and the physical result in one existing decision.
Normal click delivers to the cursor; Shift requires a genuinely free
main slot. No displaced carried payment, overflow, or foreign provider
is admitted by this operation.

Version 10 adds `containers::require_linked_catalogue_fluid_provider()`.
It preserves the version 8 player/gesture rules while allowing one exact
sided provider and optional menu-owned digital cells to share a single
decision with the physical container. Providers explicitly publish the
`LinkedPlanTable` suffix on their owner-scoped `fluid_transfer_plan`
service. Capability discovery and quotes borrow loaded state only; they
grant no tick authority and do not use legacy mutating callbacks.

The consumer authorizes its same-save route and supplies its exact owned
route/stock images. The provider re-quotes the same fluid, component patch,
direction and amount, and stages exact owned group members and optionally
one existing canonical archive. The host compares both sets, including
unchanged physical alias witnesses, and the real menu payer before publishing.
Stale images, overlap, an incomplete group, an unpersisted archive or a
combined cell count above eight fail without moving either side.
An absent optional interface does not change versions 6-9.


Version 12 adds `containers::require_linked_catalogue_device()`. One authenticated
Survival pickup, cursor insert, real Shift result or exactly clicked Shift source
settles against one changed remote cell owned by the current catalogue, in the
same save. The owning mod resolves the live link and supplies exact cell and device
images. The host compares the real hotbar or offhand device, preserves its item and
count, and journals its charge with the exact moved stack and cell. Preview and
duplicate actions, overflows, foreign/native providers, no-device fallback and a
device slot overlapping the physical payer are refused.

Version 13 appends `containers::require_linked_catalogue_cohort()`. The same
one-shot Survival gesture and one physical device charge can settle an exact
admitted amount across a bounded group of the menu owner's digital cells in
the other loaded dimension. Unchanged local antenna/receiver and remote
controller/transmitter witnesses share the eight-cell budget and are fenced
through the single decision. The caller resolves its live route and plans
the exact paid stack in order; it may submit the actually admitted positive
partial amount, not replay the gesture or spend an uncharged fallback.
No native/foreign provider, unrelated slot, spill or archive is granted.
V12 retains its complete one-cell behavior.

Version 14 adds `containers::require_linked_registered_bucket()`. A real
empty-cursor Survival result gesture may fill one plain water or lava bucket
with no eligible main-inventory or offhand payer. The caller resolves the
released provider order. The host checks the exact exposed slot and repeats
the pure opted-in extraction on the registered owner's before-image; no
untrusted foreign replacement image or live handler is accepted. One exact
plain bucket, the owned opposite-world digital fluid debit, unchanged
Grid/Receiver and Controller/Transmitter/External witnesses, and the real
cursor result or exact free main slot share one decision. The foreign
sided provider must physically touch the unchanged owned connection.
All eight-cell bounds and same-save fences apply. V9 remains a separate
owned-network path, not a fallback after an admitted registered payer fails.

Version 15 appends `containers::require_player_bucket_provider()`. From the
owning world tick, a reachable same-world interaction can fill one real carried
bucket using a single opted-in physical reservoir and a positive owned fluid
remainder. The action re-plans that resource and reservoir face and fences the
unchanged interaction block, Controller and adjacent External along with both
debits. The original player bucket path decides live carried payment and native
ground overflow. There is no stored payer, archive plan, legacy provider
callback or managed-menu authority.

Version 16 appends `containers::require_linked_catalogue_bucket_device()`. One
real linked plain water/lava bucket gesture changes the actual opening device,
the exact opposite-world owned digital cells, and the real player image.
Take actions pay a carried plain bucket; return actions pay the captured
singleton cursor or physical Shift-clicked slot. Two unchanged antenna/Receiver
and two unchanged Controller/Transmitter snapshots fence the route. The same
one-use native frame must admit both the bucket mode and its charged gesture.
No storage-supplied bucket, foreign provider, uncharged fallback or spill is
admitted.

Version 17 appends `containers::require_linked_catalogue_bucket_cohort()`.
A real ordinary linked plain water/lava bucket action can settle from or into
owned digital cells of both loaded worlds in one player decision. Each world
must contribute at least one changed cell and two unchanged route witnesses
within the existing eight-cell budget. The genuine native bucket frame still
pays from actual carried stock or the exact filled cursor/main slot. Routing,
bank ordering and the full single-bucket amount are the owning mod's
responsibility. No device charge, stored payer, foreign provider, archive or
partial fallback is admitted.

Version 18 appends `containers::require_linked_catalogue_device_split()`.
One genuine charged item action can debit or credit an owned Receiver-side bank
and may also change owned Controller-side banks. Both worlds must be loaded in
the same save, with exactly two unchanged route witnesses each and at least
one changed local cell within the existing eight-cell budget. An entirely
local bank gesture still fences the other world's unchanged route. The same
one-use native catalogue frame and physical device-slot check authorize the
player result or input and the charge; the opening device cannot fund the item
gesture. Far-only actions keep their earlier route. No spill, foreign provider,
archive, or uncharged fallback is admitted.

Version 19 appends `containers::require_linked_catalogue_bucket_device_split()`.
The actual typed plain-bucket gesture settles a complete measure against
owned digital cells in both loaded worlds, plus the real opening-device
charge. Each world must contribute at least one changed cell and two
unchanged route witnesses. The host requires the same genuine one-use bucket
and charged frames, exact carried payer/cursor or physical Shift slot, and
device slot preimage. The operation cannot pay from the device slot, spill,
borrow a registered provider, or fall back to an uncharged gesture.

### Ordinary relayed catalogue payments (`moddedmc:native_inventory_transfer` v20)

`containers::require_relayed_catalogue()` pays one genuine uncharged catalogue
gesture with the player and one changed owned item bank in the same world.
The mod resolves the two installed cards and powered root; the host pins one
direct adjacent terminal Grid/Receiver pair, one root Transmitter/Controller
pair with an adjacent bank, and the two unchanged adjacent relay entities in
the other loaded world of the same save. The active owner and gesture are
revalidated before settlement. The relay receives no edits, and no archive,
device charge, foreign provider or third world is admitted.

### Monitor bucket with a registered network payer

`containers::require_player_registered_bucket_provider()` re-plans one plain
bucket from an opted-in item face and one positive measured share from a
distinct unarchived fluid face. The remaining measure comes from exact owned
cells; the four unchanged route images pin the actual front interaction and
both direct provider contacts. The existing player journal rejects the network
payer if any carried empty bucket still qualifies and publishes one filled
bucket in the player's inventory or as its normal overflow drop. A short,
stale, overlapping or unsupported provider supplies nothing. No cross-world
route, archive, marked stored bucket or alternate provider is inferred.

### Monitor bucket with a native or owned network payer

`containers::require_player_network_bucket_provider()` settles a single
ordinary front interaction when the selected plain bucket comes from an exact
owned post-image or a directly sided native slot. The mod chooses the released
payer order. An unchanged Monitor, Controller and fluid-side External pin the
route; the native option adds the exact item-side External and a noncompound
native slot. One privately re-planned unarchived fluid cell and the owned
remainder pay a full source bucket. The existing journal rejects an eligible
carried bucket, incomplete or changed inputs and overlapping participants,
and pays the real inventory or overflow drop once. Marked stored buckets,
archives, foreign item faces and cross-world routes do not enter this suffix.
Version 21 continues to cover the separate opted-in registered item face.

## Native container withdrawal (`moddedmc:native_container_withdraw` v1)

Require `containers::require_native_container_withdraw()` and call `withdraw` from a deferred menu action after screen locks have been released. The source must be loaded, match the supplied state and complete saved stack, and allow extraction from the given face. The host resolves double chests in native slot order.

The host delivers the debit with its original components to the exact open registered stock menu cursor or to the player's inventory with durable overflow. It rejects unsupported inventories, stale menus or cursor preimages, credits beyond the cursor stack limit, and players with saving disabled. The source, player and any overflow share one journal decision. A false return means the debit was rejected before commitment.

Version 2 preserves the v1 prefix and appends `withdraw_to_inventory`. It
journals the same exact sided native slot debit with player inventory delivery
and overflow in the same loaded dimension, preserving the cursor. Invoke it
outside a staged hand transaction.

Version 3 appends `withdraw_to_cell`. It debits one exact native slot in the
same journal decision that places a matching block state in a reachable,
loaded air or liquid cell. Both states must be free of block entities. The
host checks the player's build permission, reach, spawn protection and world
border before preparing the transaction.

Version 4 appends `withdraw_to_remote_inventory` and
`place_from_container` through `containers::require_native_container_deliveries()`.
`to_inventory` accepts a loaded source dimension in the same save as the
player. It journals the exact sided debit with inventory credit and publishes
any overflow in the player's dimension. `place` uses the version 3 placement
checks and can initialize a default native block entity in the same decision
as the debit. This path supports the engine's replayable barrel and shulker
box records. The caller chooses the final state and handles placement effects
such as sound.

## Inventory menus (`moddedmc:inventory_menu` v1)

Use `inventory_menu::require()` at startup and `Menus::register` to register
one change callback. `Menus::open` opens a stock chest screen with one to six
rows. Each slot has independent take and insert permissions and carries saved
ItemStack NBT. Views with the same world, menu kind and inventory ID share one
slot array while any view is open. The host calls the initializer on the first
open to read the latest saved slots. Slot permissions apply to each view.

The host stages vanilla clicks against the displayed slots, player inventory
and cursor. If a click changes mod-owned slots, the callback receives the
complete proposed slot array and the acting player's UUID. Call
`Change::commit(key, record)` with the mod's replacement saved-data value.
Only a successful write applies the click. A declined or failed write
preserves the menu, player inventory, cursor and pending drops. Keep the
callback focused on validation and persistence, as the host holds the
inventory locks until it returns.

If multiple inventories share one saved-data record, the mod must serialize
read-modify-write operations on that record, including writes from other hook
types. Acquire the mod's record lock inside the change callback and initializer.
Release it before calling any operation that opens or mutates a menu.

`Menus::restore_matching` works on the active view. Pass unique source slots
and unique destination slots in the order to restore. Player slots use the
same indices as the death-drop interface. Once all matching stacks are in
place, the host tries to pack displaced stacks and stacks marked
`ANY_PLAYER_SLOT` into free inventory space. The callback receives any
remainder in `Change::overflow()`. Include those stacks in the replacement
record to keep them available to the player.

Mods with clickable controls require `inventory_menu::require_actions()` at startup.
Use `Actions::menus()` to register the inventory kind, then `Actions::on_action`
to register the control callback. `Actions::open` takes the world that supplied
the items, unique control slots, and their mod-chosen tags. Each control slot
must forbid taking and inserting.
The initializer supplies an ordinary item stack as the control's display.
All live views of one inventory must declare the same control slot positions.

A left click with an empty cursor calls the action handler with the player, world,
inventory ID, and tag after releasing the screen lock. The handler can restore
matching slots or open another view. Other click modes leave the control item
in place. Existing mods can continue using the original v1 table prefix.

For a position- or identity-bound inventory, use
`inventory_menu::require_validity()`. Register a change callback and a
read-only validity callback with `Validated::register`. Open with
`ValiditySlots { world, access, context }`; the host copies at most 4096
bytes of immutable per-view context and checks that the player remains in
the opening world. The callback receives the live player, world, inventory
ID and copied context before opening, during screen ticks and before
clicks or matching-slot restoration. Returning false rejects interaction
and closes the invalid screen through the existing player tick path.
Keep the check inexpensive: validate the backing block/entity identity
and reach directly, without loading chunks, reading whole archives, opening
menus, mutating inventory or acquiring locks held by menu callbacks.
Change callbacks must still validate backing state at commit time.

For externally mutable inventories, require the appended v1 managed extension
with `inventory_menu::require_managed()`. On 64-bit hosts the table extends
the 56-byte validity prefix with `register_managed` (56),
`open_managed` (64), and `mutate` (72), for a total of 80 bytes.
Older hosts return interface unavailable.

The managed table appends `open_limited` at offset 80 (88 bytes total).
`Managed::require_limits` checks this extension. `open_limited` takes the
same request as `open_managed` plus one borrowed byte per container slot:
zero keeps the native stack limit, otherwise the smaller of the native
limit and the supplied maximum applies to all native slot operations.

The result-action suffix adds `allow_result_actions(player, kind, inventory, slots)`
at offset 224 and `action_quick_move(action)` at offset 232. A managed view opts
individual controls into left-click and shift-click, including when the cursor
has a stack. The action ABI prefix is unchanged. The SDK reads the click kind
only during the host callback. Commit ingredients and the delivered result
through the inventory journal.

The route filter suffix appends `restrict_routes(player, kind, inventory, filter)`
at offset 240 on 64-bit hosts (248 bytes total). Call
`inventory_menu::require_route_filters()` before world load, register one
pure filter per mod, and enable it after each applicable managed open.
The host invokes the filter once per player-to-menu shift-click, after checking
the live view and before trying any insertions. It borrows the original menu
context, source stack and one saved stack per slot, including empty slots and
exact wide counts. The returned mask intersects the ordinary route for every
insertion in that click. It cannot enable a destination the route excluded
or change the player-inventory fallback policy. A zero mask disables all
menu destinations for this gesture. The filter runs under the view lock.
Keep it read-only and recheck all limits at commit, including for drag,
number-key swap and regular click paths. Earlier hosts refuse the extension.

The table then appends `accept_cursor` (88), `cursor` (96) and
`replace_cursor` (104), for 112 bytes. `inventory_menu::require_cursor()`
checks them. They act on the player's open view of a registered kind and
inventory, and fail without one or from inside a change callback.
`Cursor::accept` takes a bit mask of registered control slots that also fire on
a left click while the cursor holds a stack. It supports legacy and managed
views. Call it after each open because a new view starts with none. In the action handler, `Cursor::get` returns the held
stack as saved bytes (empty for an empty cursor). The legacy `Cursor::replace`
entry retains its ABI offset but rejects actual stack changes because it has
no durable source or destination participant. An unchanged matching preimage
may succeed. Use `ArchiveTransfers::compare` with a cursor edit and the backing
archive preimage/replacement to journal both owners together. Reopening a view
from a native menu keeps the held stack on the new view instead of
returning it to the inventory, since mods refresh a view by reopening it.

The opener extension appends `open_tracked` and `opener_count` at bytes 184 and
192 (200 bytes total). Open a validated stock inventory against a loaded
custom block entity and its process-local incarnation. The existing validity
callback still governs access. Each player contributes at most one viewer
per incarnation, regardless of private inventory ID or overlapping reopens.
Replacing the entity starts at zero. The host queues neighbor updates for the
anchor and the block beneath when the viewer count changes. The SDK exposes
`inventory_menu::require_openers`, `Openers::open` and `Openers::count`.

The catalogue extension appends `open_catalogue` at byte 200 (208 bytes total).
Require `inventory_menu::require_catalogue()` to open a private read-only sample
view without binding to the held item. Its deferred callbacks have the same
saved stack and cursor snapshots as ghost clicks. Mark actionable container
slots with the sample mask. Left and right pickup and shift quick-move carry
their original click kind and button. The ordinary drop key over a sample
delivers the single-item pickup button `CATALOGUE_SINGLE`. Player inventory
clicks retain normal behavior. The view itself owns no sample items.

The component title extension appends `open_component_title` at byte 216
(224 bytes total). Use `inventory_menu::require_component_titles()` to open
a validated stock menu with an optional 4096-byte named-root NBT compound
containing a `title` text component. Empty or undecodable NBT uses the
plain request title. A nonzero anchor incarnation enables opener tracking
through the same entity fence as `open_tracked`.

The display-name suffix adds `open_named_actions` and `open_named_managed`
after the route filter. For ordinary action and managed menus, pass a fallback
label and an optional component to `open_with_display_name`. The component has
the same 4096-byte NBT envelope. It affects display only: saved insertion, hover
and click events are ignored, and a saved name cannot select a companion
layout. The menu keeps the registered handlers, validity, access mask, controls
and cursor behavior of the corresponding ordinary open. Older hosts still open
that menu with the fallback label; a refused supported open is not retried.

The ghost editor extension appends `open_ghost` at byte 176 (184 bytes total).
Call `inventory_menu::require_ghost()` during startup and bind a validity and
click callback with `Ghost::bind`. Open using a registered legacy menu kind,
one to six rows, a bit mask of sample slots and immutable context (at most
4096 bytes). Every container slot is read-only and each open loads a private,
fresh projection of the samples and controls. The host captures the selected
hotbar slot and its exact stack (including count and components); it rejects
clicks and invalidates the view when either changes. The owner slot cannot
participate in native inventory clicks, swaps or pick-all.

The deferred `GhostClick` handler runs outside screen and inventory locks,
after rechecking validity. `Pickup` reports left/right clicks on container
slots, `QuickMove` reports shift-clicks on samples or unlocked player slots,
and `Drag` reports all visited sample slots in one mask at drag completion.
The event carries the clicked screen slot, native player slot when applicable,
button, saved clicked stack and cursor (empty descriptors for empty stacks).
For drag, both slot indices are absent, the stack is empty and the button is
the drag mode (0 left, 1 right, 2 creative middle). Copy or clear samples in
the owner using its exact preimage, then reopen with the updated context and
projection; the host preserves the cursor on reopen. Ghost actions never
debit player items or the cursor. Throw and swap on sample slots are rejected;
clone uses the normal creative-only native cursor rules. Mixed drags visiting
samples copy to those samples without distributing real items into player
slots. `Cursor::get` works on the matching valid ghost view.

The v1 table appends `before_slots` at offset 112 (120 bytes total).
Call `inventory_menu::require_before_slots()` during startup if the mod
requires exact preimages. `Change::before_slots()` returns the complete
native pre-click slot array from the same locked trial as `Change::slots()`,
including empty entries, for both legacy and managed callbacks and matching-slot
restoration. Compare these saved stacks with the current backing record before
committing; stale views must not overwrite current claims. Older hosts return
interface unavailable, and the original callback structs are unchanged. This
extension by itself does not establish that the host supports crash-atomic
player persistence: hosts containing only the preimage implementation can
still expose this prefix. The checkpoint table appends the pointer-sized
`checkpoint_version` at offset 120 (128 bytes total on 64-bit hosts).
Call `inventory_menu::require_durable_checkpoint()` during startup when
joint saved-data/player recovery is mandatory; it requires both the appended
field and checkpoint version 1 or later.

The wide-storage extension appends `open_wide` at byte 128 and
`mutate_wide` at byte 136 (144 bytes total). Call
`Managed::require_wide()`. These operations take one u32 logical capacity
per container slot; zero uses the candidate item's native maximum. Control
slots must have zero capacity overrides. The initializer and change callbacks
use exact saved stack identity/components and a positive NBT int `count`
(long if greater than i32::MAX); an empty descriptor means zero items.
Only wide storage accepts these oversized counts, never player slots,
cursor stacks, item entities or the vanilla wire codec. Compare the exact
preimage and commit the complete backing record with `Change::commit`;
the saved-data journal checks the full logical count, including nested
bundle contents. The ordinary menu interfaces remain unchanged.

Wide views share logical contents and limits; a guarded `mutate_wide` can
replace them only if all proposed counts fit. Opening with different limits
or mixing wide and native views of the same inventory fails. The server
projects at most one native-sized stack to vanilla clients. Pickup, drag,
shift, hotbar swaps, double-click collection and drops operate on the logical
contents; withdrawals into native destinations are capped at the item
maximum. A whole-stack swap that cannot fit the native destination is
refused; a throw-all click drops at most one native stack. Custom bundle
component interactions within wide slots are not yet implemented.

The candidate capacity extension appends `open_capacity` (offset 152,
160-byte table). It opens an exclusive wide view with a pure synchronous
callback receiving immutable view context, slot index, one-item saved NBT,
and effective native maximum. Return the exact logical capacity, or zero
for the native maximum. The callback applies to initialization, pickup,
swap, quick move and drag. Control slots always keep native limits.
Dynamic-capacity views are exclusive. External wide mutations retain the
current callback and validate replacement stacks against it before persisting.
Reopen with new context after capacity policy changes.

The conversion extension appends `open_conversion` (offset 160, table
size 168). A pure mod callback may return one replacement native stack
for an installed single item and a cursor token on right click. Slot
access and candidate capacity are enforced; survival consumes exactly
one cursor token, creative retains it. The durable journal records the
converted slot and verifies unchanged player inventory, every other
logical slot, cursor debit and absence of overflow/drops. Rejected
persistence rolls back the complete click. No conversion is allowed
without a durable player checkpoint.

The journal replacement extension appends `replace_journaled` (offset 168,
176-byte table). Require it with `Managed::require_journal_replacement()`.
`Managed::replace_journaled` accepts regular saved stacks or wide logical
stacks (with one capacity per slot), plus an exact owned archive edit and/or
a loaded cell edit. The host validates the proposed view, fences and flushes
the cell preimage, journals the complete backing preimages and replacements,
and settles the decision before publishing the new view. Recovery reapplies
only missing after-images before any player is admitted. The mod is
responsible for item accounting and for deriving the projection from its
backing records. At least one durable participant must change. The existing
`mutate`, `mutate_infinite` and `mutate_wide` callback operations retain
their semantics; an arbitrary callback does not declare its persistent
participants, so use the new entry for cross-owner crash atomicity.

Negotiated companions receive a read-only play payload on
`moddedmc:player_actions`: version 1, opcode 32, one unsigned screen id,
one unsigned slot count (9 through 54, multiple of nine), then that many
big-endian u32 quantities. It follows the vanilla slot projection; the
companion binds it to the current chest menu and renders exact counts
without creating oversized client-side item stacks.

The infinity extension appends `gamemaster` at offset 144 (152 bytes total).
`Managed::require_infinity()` gates `open_infinite` and `mutate_infinite`.
Infinite managed slots expose a native-sized extraction stack but preserve
their exact saved seed across successful clicks. Occupied slots reject
insertion. Survival slots permit anyone to seed empty slots; admin slots
require the player's live gamemaster permission to seed them. Both allow
extraction by ordinary players. Mods must separately enforce upgrade removal
and backing inventory access. Only native-sized managed menus accept infinity flags.

The entities table appends `with_entity_uuid` at offset 488. Require
`EntitiesExtension::GlobalLookup` to visit a loaded entity by UUID in any
dimension, with its actual world. The mob storage table appends `transfer`:
prepare and spawn a registered mob from its NBT in a loaded, collision-free
destination, then discard the source; a rejected destination leaves the source
intact. `ItemStacksV1Damage` appends native durability wear, which returns
an updated saved stack or an empty result when it breaks.
`ItemStacksV1Pickup` (after ItemStacksV1Portable) appends dropped-item thrower UUID lookup and an atomic
one-item removal conditioned on the exact observed saved stack.
Require `ItemStacks::require_pickup` before using either operation.

`moddedmc:ground_entities` v1 is a separate, size-checked table. Require it
with `stacks::require_ground_entities()`. Query a loaded-world AABB for item
entities (`orbs=false`) or experience orbs (`orbs=true`); the host returns
entity IDs, which must be resolved anew with `Entities::with_entity`.
Read positions, exact stack bytes and thrower UUIDs through the existing
entity and stack interfaces. `pickup_delay` returns the full signed tick
count, including the never-pickup sentinel 32767. `take_items` compares
the full canonical stack image and removes the requested positive count
under the stack lock; stale, excessive, removed and never-pickup sources
are rejected. Positive finite delays require explicit opt-in. This operation
is live-only; persistent destinations should use journaled transfers.
For XP, use the existing `Effects::experience_orb_snapshot` and
`Effects::debit_experience_orb` guarded value/count operations. Mods remain
responsible for their own remote-movement policies.
Register `GroundEntities::on_void` to receive a borrowed live item at the
native void-removal threshold, before the stack-only loss veto. Returning
true skips removal for that tick. No engine hook is installed without a
successful registration; the callback may inspect the item or move it.

`ItemStacksV1Portable` appends `portable_block_entity`. Require it at startup
with `ItemStacks::require_portable_block_entity`. It attaches full saved
custom block entity NBT to a matching single block item, preserves other
custom data, removes the old coordinates and makes the result nonstackable.
Normal placement validates the entity type and publishes the destination block
and relocated entity together before placement callbacks. Invalid data, an
unloaded destination, or a changed destination state rejects placement.
The operation returns no stack if it exceeds the 160 KiB saved-stack limit.
It does not remove the source block or provide cross-file crash durability;
the caller must coordinate pickup and item delivery.

The entities table appends `set_incoming_damage` at offset 496. Require
`EntitiesExtension::IncomingDamage` for raw damage changes within a synchronous
mob hurt callback. Negative and non-finite amounts or calls outside that
callback are rejected. Nested damage callbacks have independent scopes.

`collision_box_clear` follows at offset 504. Require
`EntitiesExtension::CollisionBox` for a native collision and border check on
an absolute bounding box, rejecting unloaded anchor chunks.

`set_pitch`, `air_supply`, `set_air_supply` and `navigation_state` follow at
offsets 512, 520, 528 and 536. Require `EntitiesExtension::NativeMotion`.
Pitch is finite degrees (mob only), clamped to [-90, 90]. Air is a living
entity's signed supply (players use their native 0–300 breath counter).
Navigation returns a `NavigationState` with the native done, path_found,
can_reach, stuck and idle booleans; an asynchronous request may be non-idle
before a path exists. Invalid handles or unsupported entity types return false.

`is_projectile` at offset 544 identifies a native projectile independently
of its owner. Require `EntitiesExtension::ProjectileIdentity`.

`on_damage_accepted` at offset 552 registers a non-vetoing per-mob
observer after an accepted native living hit, including absorbed hits, with
the pre-mitigation amount, health loss, absorbed amount and scoped damage
source. Pass `minecraft:player` to observe the same accepted damage event on
players. Each mod can register one player observer. Require `EntitiesExtension::DamageAccepted`.

`drop_damage_loot` at offset 560 rolls a native entity loot table using the
current scoped damage source, victim, position, damage type and attacker luck.
Returns true only if a nonempty stack was dropped. Require
`EntitiesExtension::DamageLoot`.

`previous_position` at offset 568 reads the native last movement-tick
position. Require `EntitiesExtension::PreviousPosition`.

The optional `Entity::previous_yaw` slot at byte 952 returns the native yaw in
degrees sampled alongside `previous_position` during the last movement tick.

The optional `Entity::projectile_owner_uuid` slot at byte 960 returns the
stored native owner UUID even if its entity is unloaded or in another world.
It does not resolve or load an entity. Callers needing a live owner can resolve
the UUID in their current world; ownerless projectiles and old hosts return None.

`MobAi::walk_target_value` at byte 312 queries a loaded position through the
carrier's native walk-target scoring. `MobAi::move_control_target` at byte 320
sets the carrier's wanted position and speed without replacing its path.

`MobLifecycle::configure` accepts `carrier_behavior::HOPPING` to use ordinary
ground movement and jumping on a hopping carrier. For `Effects::mob_sounds`,
`abi::BLOCK_STEP_SOUND` selects the supporting block's native step sound.

`on_damage_observed` at offset 576 registers a read-only attempted-hit
observer before the native invulnerability and hurt-cooldown checks, with
the original source scope. Require `EntitiesExtension::DamageObserved`.

`on_damage_rejected` at offset 584 registers a non-vetoing per-mob observer
when native living damage returns false, including immunity, cancellation and
hit cooldown. The callback receives the original amount and scoped source;
it runs before the damage call returns. Require `EntitiesExtension::DamageRejected`.
`EntitiesV1::perception_state` (offset 592) reports the native invisibility flag,
projectile classification (including projectiles without a resolved owner),
entity age in ticks and previous position. Require
`EntitiesExtension::PerceptionState` before using it.

`EntitiesV1::player_activity` (offset 616) reads a player's native burning,
sprinting and active block destruction flags in one `PlayerActivity` snapshot.
Mining uses the server's active mining flag, not a swing animation or a completed
break event. The query returns false for non-players or null handles/outputs.
Require `EntitiesExtension::PlayerActivity`; `Entity::player_activity()` returns
`None` if the query is unavailable or the entity is not a player.

`EntitiesV1::teleport_with_passengers` (offset 648) moves a vehicle in its
current world and corrects each passenger to its existing seat. Require
`EntitiesExtension::MountedTeleport` and check destination clearance before
calling. The host sends a native absolute position to trackers and an immediate
companion snap, with an optional client-side portal trail. The synchronous
callback runs after those packets and before passenger corrections and receives
the vehicle's silent flag for audio. Invalid or unmounted vehicles return false.

| Interface extension | Operation | Contract |
| --- | --- | --- |
| `moddedmc:entities` v1 (offset 656) | `discard_journaled(world, entity, key, expected_present, expected, ctx, plan)` | During the serial world tick, transfer ownership of a saved root entity to a registered saved-data inventory and discard the entity without drops. The pure synchronous planner receives the complete canonical saved entity NBT and emits exactly one replacement archive value at sink key zero; it owns item accounting and must not write world or inventory state. The expected archive value must match the durable preimage (absence is distinct from empty bytes). Players, mounted entities and roots with passengers are rejected. False means no decision committed; failure after the decision requires restart recovery. On success the archive already holds the replacement: do not credit it again. Require `EntitiesExtension::JournaledDiscard` and use `Entity::discard_journaled`. Legacy `discard` remains live-only. |

A mod may register one legacy menu kind and one managed menu kind together.
Their callbacks are independent. The v1 action registration attaches to the
most recently registered kind; register each action immediately after its kind.

`Managed::register` registers the change, deferred action, validity,
insertion predicate and quick-move routing callbacks. `Managed::open`
combines controls and validity; it copies the immutable context. Unlike
legacy views, all managed viewers share the same access permissions.
The initializer reads the backing record only when creating the first view.
Return false if the access permissions supplied at open no longer match
that record. Control positions must be identical in all live views.

The insertion predicate receives context, slot index and candidate stack NBT.
The routing callback receives context and stack NBT and returns a bit mask
of eligible destination menu slots (bits 0–53), with bit 63 allowing
fallback to the other player inventory section. Taking, insertion and
quick moves still obey shared permissions. These callbacks are read-only.

`ManagedChange::commit_external` invokes a synchronous backing-record
write under the inventory transaction lock. Return true only if the write
committed, and false only if the backing record remains unchanged.
Use an identity-bound compare-and-write for block entities. The saved-data
commit remains available through `ManagedChange::change`.
`ManagedChange::commit_block_entity` combines the external menu transaction
with the loaded block entity's state/incarnation/NBT CAS. Bind the view to the
original block entity incarnation and any resident generation; on each click,
compare the current record's decoded slots with `Change::before_slots`, then
encode the proposed complete record and pass the current snapshot to this helper.
Unloaded, replaced or concurrently modified block entities reject the transaction.
On hosts with managed block checkpoint support, a native menu player checkpoint
and the complete loaded backing cell are committed in the same durable transfer
journal through this helper (also through a single `world.compare_entity` call
inside `commit_external`). The cell and player preimages must be checkpointable
and share a save root. A rejected decision leaves both inventories unchanged;
an interrupted committed decision is recovered before admission. Do not write
the backing record separately or perform another backing CAS in the same callback.
Outside a native menu checkpoint, the existing live compare behavior is retained.
For multi-cell backing storage, call `MultiEntityCas::compare` or
`MultiEntityArchiveCas::compare_archive` once inside
`ManagedChange::commit_external`. On hosts with managed multi-cell checkpoint
support, the same decision includes the proposed player inventory and cursor
image, all changed cells and, when supplied, the changed archive. Unchanged
cells guard the decision. The player and cells must share a save root;
repeated or stale commits are rejected. Older hosts reject this nested call.
The caller accounts for resources across every backing record.
`Managed::mutate` accepts a world, kind, inventory ID, complete replacement
slot NBT and access arrays, and a synchronous persistence closure. It
serializes with clicks and updates shared state only after successful
persistence, including when there are no viewers. Controls must remain
nontransferable. Viewers receive the replacement in their normal screen
updates; a click against stale projected slots/access is rejected and
resynchronized. Call mutate from deferred actions or world hooks, never
from a change, predicate, initializer, or validity callback. Release mod
record locks before calling menu operations; acquire them inside the
persistence closure. Managed views do not support legacy restore_matching.

On hosts with the durable native menu checkpoint implementation (#407),
`Change::commit` jointly journals the exact native inventory trial, player
inventory (including equipment), held cursor, and archive overflow before
publishing the click. The archive key is host-owned and fenced against
ordinary writes while a committed checkpoint awaits player recovery.
Recovery verifies the player-file lineage and exact preimage or after-image,
then retires the checkpoint; repeating recovery cannot transfer the stack
again. Player-only edits in these menus use the same checkpoint machinery.
The mod must still check the exact native preimage against its current record,
hold its backing-record lock across validation and commit, and include all
overflow in its proposed archive value.

Native-menu slot throws and outside-window cursor throws use the same saved-data
checkpoint. The host decides one entity UUID, exact native stack, dimension and
position before committing the source. After the player file acknowledges that
decision, retirement atomically transfers ownership to a pending publication.
The entity record is fenced from activation, pickup and merging until its region
write is durably acknowledged and the pending publication is retired. Recovery
reuses the same UUID and record rather than generating another entity. Once
published, the item follows ordinary world-entity persistence rules.
Full-inventory closes still retain the cursor rather than spilling an unjournaled
entity. `ManagedChange::commit_external` retains its live compare-and-write
semantics and cannot commit world drops. On a persistent player in the shared
save root, a successful callback that has not already acknowledged a combined
durable transfer journals the exact player inventory and cursor before the
host publishes the click. Recovery settles that player image exactly once,
without calling the mod again. The boolean callback does not identify a
durable backing participant: a crash during the callback or before the
player decision is recorded, or a separately lost backing record, can still
split item ownership. Full cross-owner durability requires an acknowledged
combined transaction. Independent save roots and nonpersistent players
retain the legacy behavior.

The host's internal transfer journal extends the same save-global archive with
checksummed, bounded exact before/after images of persistent player UUIDs,
entity UUIDs, dimension/block positions, and archive keys. Archive edits and
the commit decision share one atomic replacement. External storage adapters
must hold mutation fences, durably establish preimages before commit, and
acknowledge exact after-images before retirement. Recovery rejects conflicting
images and skips already applied edits. Adapter callbacks must not reenter
saved-data operations while the archive lock is held. This is a journal
foundation, not an advertised crash-durable cross-file ABI: live player,
block, and entity persistence adapters and startup replay are still required.

`moddedmc:block_output` v1 (SDK `block_output::require`) journals one
complete loaded custom-cell state/NBT transition, an optional registered
archive exact preimage/replacement, and one saved native item stack.
The cell and archive are debited before the preselected entity record can
enter the durable publication queue; restarting replays the same identity.
The call rejects stale cells, unloaded participants, invalid stacks and
cancellable external spawn handlers. Successful calls may publish the item
on a later tick. The mod owns accounting inside its opaque archive.

The append-only `protect` callback in the same table reserves the registering
mod's custom block states for journal-only transitions. Ordinary native cell
writes and piston movement are refused; break and explosion paths delegate
to the owning mod before ordinary drops. The callback returns true only
after the exact cell transition is durably committed; false retains the cell.
The SDK requires the appended field with `require_protection`.

| Appended field | Contract |
| --- | --- |
| `break_drops(world, cell, stacks, count)` | Atomically removes an exact loaded custom block entity and queues up to 64 saved native item stacks at the block position, each with its own durable UUID. The destination state must differ and have no block entity. The mod owns accounting for the contents and any block item; do not spawn or debit them separately. A zero-length list removes the cell without drops. Stale, invalid, unavailable or contended inputs reject before commit; committed pending decisions require restart recovery. Use `BlockOutputs::require_break_drops` and `break_drops` in an opted-in protected break callback. Ordinary breaks and the single-item output API retain their existing behavior. |
| `on_player_break(reg, callback)` | Byte 40 on 64-bit. For the registered owner's custom blocks, run after the native mining decision and outside the mutation gate. A global or event veto never grants authority. The callback can handle the owner-denied attempt, pass through an allowed attempt, refuse it, or report exact journaled removal. |
| `break_drops_archive(world, cell, stacks, count, archive)` | Byte 48, size 56. The exact loaded custom source, physical drops and registered archive preimage settle through one durable decision. |

`tests/scenarios/abi-inventory-menu.txt` exercises taking and quick moves,
two viewers, rejected changes, and equipment restoration with overflow.
`tests/scenarios/abi-inventory-actions.txt` exercises matching-slot restoration
and opening another view from controls using vanilla menu packets.

## Native minecart variants (`moddedmc:native_minecarts` v1)

Register a namespaced variant with a vanilla display block through
`native_minecarts::require()` and `Minecarts::register`. Place it on a loaded rail
with `Minecarts::place`, passing the saved item stack whose ID matches the variant.
The native cart handles rail motion, displays the registered block and saves both
the display and logical variant across restarts. Debit a placing item after the
host returns success.

`Minecarts::enable_block_use` opts a staged cart into its displayed crafting
table or jukebox interaction. The crafting grid uses the native screen and
recipe manager. Jukebox variants retain the disc stack in the vehicle's saved
data and play entity-bound record audio. Require the appended field with
`Minecarts::require_block_use` before registration.

### Native straight rail passage

An owned, already-staged content block with a block entity can opt in through
`Minecarts::register_straight_rail` after requiring `Minecarts::require_straight_rails`.
Declare each state as `shape=north_south` or `shape=east_west`. It joins the native
cart's normal flat movement and placement, with no additional boost or activation.
The observer sees an actual native cart and loaded rail even for stationary
occupancy, at most once per cart and rail cell per tick. It receives a world
identity, cell, runtime state, block entity incarnation, cart UUID, axis and
signed motion. It should only queue a receipt, not mutate the world. On an
ordinary later tick, re-resolve the live UUID in that world and revalidate the
exact cell and incarnation before performing gameplay.

### Marked cart cargo and damage removal

Require `Minecarts::require_pre_destroy` before enabling mounted cargo. Register
an owned save archive and a namespaced marker with `register_pre_destroy`.
The marker compound contains the exact canonical UUID in `Cart` and the native
dimension identifier in `Dimension`. Atomically bind it with a reservation using
`Entity::compare_data_archive`; the reservation does not own the source cells.

`settle_mounted_cells` accepts up to 2,048 distinct, loaded structure cells
in the marked cart's world and the registering module's one existing archive.
A cell is at most 16 blocks away on each axis and strictly above the rail.
Use the owner's ordinary serial world tick to capture the actual cells or
install cargo in clear cells. During an admitted native cart pre-destroy
callback only placement for that exact cart is available. A native block
entity uses exact NBT and zero incarnation. Larger structures share chunk
writes under the same existing settlement; unrelated cell transactions keep
their own lower limits. Older hosts refuse more than eight cells. This call
does not pick a shape, replace an obstruction or invent cargo.

The optional callback is only for marked native cart cargo receiving an
already-admitted damage removal, with unmarked/other carts untouched.
It does not handle administrative discard or transfer the cart itself. If the
cargo can no longer be verified or no safe loaded exit fits, keep this owned
cart. A stale marker is not cargo; after successful release it is safe to drop
the ordinary cart according to the engine's usual rules.

The optional Furnace suffix also admits ordinary chest and furnace carriers.
`Minecarts::supports_furnace_cargo` tests for the complete suffix without
changing older hosts. On the registering owner's ordinary world tick,
`furnace_state` reads a marked, live native Furnace Minecart's actual reservoir
and the loaded rail at or beneath it. If it has fewer than five fuel ticks,
`refill_furnace` applies the exact owner's before/after archive debit and adds
3,600 fuel ticks to the matching native cart with its push direction retained.
The owner chooses the eligible stack and computes its exact NBT remainder.
If the fuel or archive preimage doesn't match, neither is replaced.

`Minecarts::on_cart_click` optionally routes an actual native cart click made
with either of the owning module's staged tools. The callback borrows the
player, cart and current world, plus the real hand slot. A handled gesture
ends before the normal ride or container interaction. Archive-backed
payments should compare the player's exact inventory stack rather than
depending on the tool key alone.

On that archive owner's ordinary world tick, `coupled_cart` reads the
physical rail tangent, speed budget and current native furnace propulsion.
`move_coupled_cart` applies a finite small correction through the native
cart move and collision path. It does not teleport, load chunks, or publish
an entity. The owner computes its linked-cart constraint and persists the
relationship separately from transient motion.

`settle_mounted_pair` is a separate size-checked suffix for a single
mounted structure attached to two native carts. Both exact live cart handles
must carry this archive owner's markers. Host checks the peer's loaded cell,
locks both native mutation checkpoints, and commits the same one archive and
bounded cargo cells as the single-cart path. Ordinary capture and landing
require both owned rails. Explicit unhook can place back onto loaded, vacant
cells next to the actual cart without an assembler; an obstructed settlement
makes no writes. The mount owner must not persist a second copy of the body.

The optional portable suffix binds an owner's Wrench and carried-item planner to
its existing cargo archive. The Host checks the actual wielded tool, selected
hand, ordinary riderless marked rideable cart and cargo preimage. A committed
pickup publishes one physical item, to inventory or overflow, and retires the
original carrier. Placement must originate from that item's actual use on a
loaded native rail. A different, fresh rideable UUID is published; caller
bytes cannot set its entity tag, motion or passengers. The planner gets both
the stored load and the actual player's cardinal facing. Ordinary Survival
placement spends one and Creative placement retains the stack. A valid
already-occupied rail is not by itself a refusal. This is not an arbitrary
entity transport or a Java contraption-NBT import format.

`register_portable_family` extends the same planner to distinct rideable, chest,
and furnace items. On an older Host the SDK returns `Ok(false)` so a module may
fall back to its rideable registration. The carrier type comes from the actual
native cart at pickup and the registered item ID at placement, not from the
module's portable bytes. A plain Chest Minecart's own contents are emitted at
its old position in the same transfer; it places an empty new native chest.
A Furnace Minecart places a fresh unlit chassis. Mounted storage inside the
planner's body remains separate from those native chassis states.

`enable_portable_dispenser` optionally binds that owner to registered items in
an ordinary native Dispenser. It spends the actual selected slot only after
guarding the loaded outlet and publishing both the matching native cart and
its one cargo archive. The supplied callback refreshes the output projection
only after a committed cart publication. A known off-rail outlet ejects the
same item normally; an unavailable cell or changed preimage makes no writes.
A Dropper remains ordinary item ejection and never enters the cart planner.

`configure_portable_survival` optionally applies the mounted cart family's
startup policy to native nested item inventories (Bundle and Shulker Box).
It does not block the item from ordinary Chest or Barrel slots, affect
unregistered item IDs, or remove previously saved contents. Its callback
borrows the real player and the exact body bytes only after a successful
portable pickup has committed. A refused Wrench gesture or restoration
does not call it. The callback is suited to earned progression and
feedback, not to funding or replacing the cart again.

## Native actor identity (`moddedmc:native_actor_identity` v1)

`native_entity::require_identity()` gives mods access to `ActorIdentity::bind`.
Bind a native actor to a named entity ID registered by the same mod.
The host rejects mismatched owners and attempts to replace a different name.
The name and collision mode persist across saves. Bind on the actor's Loaded
event to restore an identity for actors created before the mod registered it.

### Held-item visibility for static blocks

An `.mmc` can declare `assets/<namespace>/moddedmc/held_item_visibility.json`.
Map block paths in that namespace to arrays of item IDs. The host renders those
states with static displays. The companion submits their geometry while the
viewer holds a listed item in either hand.

`assets/<namespace>/moddedmc/held_item_visibility_tags.json` can instead map
block paths to arrays of fully qualified item tag IDs. The host projects the
effective, flattened item tags on client join and when datapacks change; the
companion shows the display only if either hand matches a member of any tag.
Missing or empty effective tags hide the display. A literal rule for the same
block remains the compatibility fallback for older companions; on companions
that negotiate tag visibility, the tag rule supersedes that literal rule.

Both catalogs also accept `moddedmc/parts/<name>` keys for an explicit
generated display part in that namespace. The host emits the selector only
for a declared part with a generated item definition; these rules do not
change any block carrier. This supports viewer-local geometry spawned by mods.

## Native mob lifecycle (`moddedmc:native_mob_lifecycle` v1)

`on_tick` subscribes one vanilla species per module. It observes completed
native ticks, including isolated native ticks, without scanning a world or
calling during a chunk load. Only a still-live native entity in the same
world is delivered, on the serial tick with that module's usual tick scope.
Enabled modules can store their own timer in the native entity's ordinary
saved data. An unloaded entity does not advance this observer.

`hatch` accepts a loaded destination, an exact finite position and yaw,
optional initial juvenile age, and an admitted native string variant
component. It applies the variant and age before the native entity is
published and refuses an unrecognized or ineffective variant. Adult-only
carriers can preserve and advance an explicit juvenile age without changing
their native adult geometry or emitting the normal baby bit. `variant`
reads the live variant from the same native component. Bind the SDK with
`native_mobs::require()`.

A synchronous living-use callback can read its opposite physical hand with
`opposite_hand`. `consume_opposite_hand` compares the real clicked hand and
the complete opposite-hand snapshot under the inventory fence, then consumes
one validated unit. Creative validates the same snapshot without payment.
A successful Survival payment consumes the current callback, so the copied
hand cannot overwrite it. Nested, stale or unrelated callbacks cannot use
this operation; ordinary player snapshot and edit capabilities are unchanged.

## Persistent nonliving actors (`moddedmc:native_entities` v1)

Require the interface in `Mod::start` and use `Actors::register` to register
one actor kind per native mod. `Actors::spawn` creates a stock
`minecraft:interaction` carrier in a loaded chunk with the given width,
height, position, UUID and opaque state. Use a stable nonzero UUID to identify
an actor across saves. Spawn rejects an already loaded UUID.

| Extension | Operation | Contract |
| --- | --- | --- |
| Journaled spawn (appended at byte 128, after `set_data_journaled`) | `spawn_journaled(settings, player, slots, count, archive, block)` | Require `Actors::require_journaled_spawn()`. Select exactly one source via `SpawnSource`: player main/offhand slot debits, a registered persisted archive preimage and replacement, or a mod block entity preimage and replacement. The actor UUID must be new and its nonempty opaque payload must account for the removed inventory. The host journals the exact source and full actor record, retires the debit before publishing the actor, and recovers the same UUID after a restart. False means no decision was committed; after a committed decision an incomplete apply requires recovery. A true result may precede the actor's Loaded event. Never repeat the spawn or separately debit the source. Legacy spawn remains live-only. |
| Exact player spawn (appended after native damage regions) | `spawn_player_journaled(settings, player, slots, count)` | Require `Actors::require_player_journaled_spawn()`. Compare 1 to 41 distinct physical slots, including armor, against their complete saved stack images. Journal their replacements together with one persistent native actor. This permits component and durability changes alongside an inventory debit. Call outside borrowed hand use with an exact loaded player and a new actor UUID. A true result can precede publication. Recovery publishes the same actor once after the durable decision. The caller owns the resource accounting in the payload and slot replacements. |
| Item spawn conversion (appended at byte 136) | `on_item_spawn(reg, width, height, physics, plan)` | Require `Actors::require_item_spawn()`; register after the actor kind. The pure planner receives the complete canonical saved stack of a newly spawned item in the mod's namespace. Return false to retain the item, or true and emit one nonempty actor payload at sink key zero accounting for the entire stack. The replacement preserves UUID, entity ID, position and velocity; the original is published if actor preparation or spawn fails. Empty, aged and infinite-pickup-delay items are excluded, as are silent publications and chunk restores. The planner must not mutate world state or debit the drop. This is live spawn replacement, not an independent crash-atomic transaction. |
| Seat policies (appended at byte 144) | `seat_policies(actor, entries, count)` | Require `Actors::require_seat_policies()`. Stable seat admission, yaw and floor-search policies. |
| Struck region (appended at byte 152) | `on_damage_region(reg, callback)` | Require `Actors::require_damage_region()` before registering damage. The event extends source-aware damage with the exact zero-based region selected by the engine, or -1 when no multipart region was selected (SDK `None`). Older callback prefixes and registration functions are unchanged. |
| Terrain ownership (after passenger fall policy) | `capture_terrain(source, settings, cells, count, require_mob_griefing)`, `settle_terrain_loot(world, actor, uuid, expected_payload, cells, count)` | Require `Actors::require_terrain_capture()` and call from a serial world tick. Capture compares up to 300 distinct loaded plain cells in reach of a live mod-owned source, respects native block-protection policy, retires the exact cells before publishing one same-owner actor and stores its nonempty opaque payload. Block entities cannot become cargo. The mod defines which plain block states are eligible. Use the normal mob-grief policy unless the released paid action expressly bypasses that gamerule. Settlement retires the matching captured actor once and pays ordinary native block loot at the supplied loaded landing cells; pass the source states accounted for by the saved payload, not replacements read from the destination. The mod owns geometry and animation. False means no decision committed; do not debit terrain, spawn a second actor, or release additional loot after success. |

Actor events borrow the world and actor. The host delivers `Loaded` when a
carrier joins the world, `Tick` after the world's parallel entity workers
have joined, and
`Used` with the acting player on a right click. Return true from `Used` to
consume the use. `Unloaded` follows a chunk unload and leaves the saved actor
available. `Removed` follows permanent removal. The state is still readable
in both callbacks. The other phases ignore the callback's return value.

For held-item interactions, register `Interaction::on_use_actor` after
`Actors::register` and require the `ActorUse` extension at startup. The
borrowed target is the actor and the held stack is the actual clicked hand,
including offhand, empty stacks and creative state. Non-pass results prevent
the legacy `Used` event; existing mods without this hook are unchanged.
`Actors::data(entity)` and `Actors::set_data(entity, bytes)` expose the same
saved actor payload to this callback without needing a lifecycle event.

The combat extension appends `on_damage` at byte 104. `Actors::require_combat` lets a mod register
`Actors::on_damage` after registering its actor kind. Only opted-in actors are
eligible for projectile collision; ordinary interaction entities remain
unchanged. The callback receives the borrowed actor, world, direct source,
causing entity, optional impact position, positive damage amount and native
damage death-message id. Return true only for accepted damage. The mod owns
health, immunity, persistence and destruction (discarding an actor delivers
the existing permanent-removal event). Avoid recursively damaging the same
actor from its own callbacks.

The source-aware extension appends `on_damage_details` after the original
combat prefix. `Actors::require_damage_details` selects this callback during
`Actors::on_damage` registration. Its event retains the original prefix and
adds the namespaced damage registry key and the native actor tick counter
(signed 32-bit). Existing callbacks still receive the original event unchanged.
The new SDK fields are absent on legacy callbacks; callers requiring registry
identity must require the extension rather than infer it from a message ID.

The region-aware extension additionally retains the region index selected by
native melee, damaging projectile or multipart explosion collision. It is
an index in the actor's published multipart region order, not an index inferred
from the damage source position. Ordinary damage without a region remains
unclassified. Existing registrations still receive their original event type.

Opted-in actors may use `Mobs::set_multipart_regions` to publish origin-relative
hitboxes. `Mobs::step_controlled_projectile_contact` selects the first
intersected region before blocking terrain and returns the actor ID, region
index and multiplier; callers must explicitly accept actors in their filter.
The region index lets a mod distinguish damage destinations even when their
multipliers are identical. Prior controlled sweeps remain living-only.

Use `Actor::data` and `Actor::set_data` to read and replace up to 64 KiB of
opaque bytes. The carrier saves this data with the entity. It stays nonliving
and the host applies no gravity. Set `Spawn::physics` to enable collision for
movement that the mod applies through `actor.entity`.
Physical native actors whose kind registers a damage callback participate in
native explosion exposure, damage and knockback. Vanilla interaction entities
and actors spawned with `physics: false` remain explosion immune.

`moddedmc:item_transfer_hooks` v1 (SDK `player_transactions::require_transfer_hooks`)

registers synchronous pickup and block-pick handlers. Pickup is offered before
native inventory insertion, including when the inventory is full, after the
pickup delay and plugin cancellation checks. Returning true suppresses native
insertion for that contact, including a partial transfer. A false result must
leave the source unchanged. Survival block pick is offered only if vanilla
cannot find the requested stack in the inventory. Handles and complete stack
NBT are borrowed for the call. Registration is staged with the owning mod;
the legacy hooks do not themselves transfer or persist any items.

| Interface | Appended function | Contract |
| --- | --- | --- |
| `moddedmc:item_transfer_hooks` v1 extension | `on_journaled_pickup(reg, callback)` | Opt-in read-only proposal returning a registered saved-data stack key or zero to decline. The host compares the exact offered stack and destination preimage, debits the entire ground entity and credits the destination in one durable journal decision. Initialize and durably save the key first (empty bytes for an empty slot). Nonmatching components, insufficient capacity, stale images and unavailable checkpoints reject without a debit. A committed but incomplete apply requires restart recovery. Read the destination after success; never increment it or mutate the source separately. Require `player_transactions::require_journaled_pickup_hooks()`. Legacy arbitrary pickup callbacks and direct player-slot insertion are not covered by this extension. |
| `moddedmc:item_transfer_hooks` v1 extension | `on_block_pick_journaled(reg, callback)` | One exact archive debit and player inventory edit through the host's durable transfer journal. Register via `TransferHooks::on_block_pick_journaled` and submit the plan through `BlockPickTransaction::compare` without independent writes. |

The appended `on_block_pick_journaled` registration accepts a planner callback
with a host-owned `BlockPickTransaction`. The planner may read its archive and
player snapshot, then submit one `ArchiveEdit` through `BlockPickTransaction::compare`.
The edit must guard the current selected hotbar slot, place the exact picked
stack in its destination hotbar slot and include the archive's exact present
preimage and replacement. The host rejects cursor and dropped-item participants,
armor/offhand edits, stale selections, malformed stacks and repeated commits.
It writes the durable archive/player decision before publishing the new player
image. A pending committed decision is completed by restart recovery. The
planner must not mutate the archive, player or any other owner independently;
callbacks that do so should continue using the legacy live-only registration.

`moddedmc:archive_item_transfer` v1 (SDK `player_transactions::require_archive_transfers`)
provides an exact archive read, a coherent player snapshot (41 physical slots,
cursor and selected hotbar slot), and a journaled compare-and-replace. Compare
accepts a registered saved-data key, exact old and new archive bytes, optional
slot/cursor/selection edits and an optional live dropped-item UUID and exact
stack debit. Empty stack bytes mean absence; archive absence is separately
represented. Unchanged slots may guard carrier identity. The host persists the
decision before applying the live changes, rejects contention and stale
preimages, and fails closed if a committed decision requires recovery.
The mod remains responsible for accounting within its opaque archive.
For plain player-slot transfers, `Transactions::compare_archive` offers the
same durable protocol with the original main/offhand slot limits. Supply the
actual registered archive key and complete pre/post images; do not separately
write that archive. The host cannot journal arbitrary caller-owned memory or
files from the legacy slot-only compare signature. Such mods must move their
durable inventory into registered saved data (or use the actor transfer
interface for native actors) and submit both owners in one call.
Version 2 (`player_transactions::require_archive_cell_transfers`) adds
a complete loaded block cell transition alongside the archive and player.
Compare the existing state, incarnation and full custom entity NBT (or
zero incarnation and absent NBT for an entity-free cell), and supply
the destination state and optional complete custom entity NBT. This
version rejects a simultaneous dropped-item debit, vanilla block entities,
unloaded cells and external plugin block data. State and entity images
are persisted together, using stable state names and properties for
startup recovery. The host emits block-change notifications after releasing
the player and block fences; the caller owns item accounting and placement
permissions.

### `moddedmc:private_containers`

Version 1 registers one synchronous native chest-cart/item-frame provider per
mod. Proposals are read-only and run before entity publication; an accepting
provider reserves the native source and its persistent owner namespace without
changing the entity type or UUID. The source is canonical named-root NBT:
`LootTable` and `LootTableSeed` for carts, or `Item` for frames.
`inspect(entity, owner, sink)` copies the immutable source only for a matching
owner, with the family as sink key. Use the existing entity UUID and runtime ID
to distinguish a persistent identity from a particular loaded incarnation.

The use, damage and viewer callbacks are dispatched to the reserved owner.
Returning true from use handles interaction; returning true from damage allows
native destruction without releasing the reserved reference loot. A frame
viewer callback controls whether that viewer sees the reference item, not
whether a claim exists. Callbacks must not independently publish private loot
and mutate its archive; use the existing durable archive transaction authority.
Without a provider, reserved loot fails closed rather than falling back to a
vanilla shared inventory.

The appended `claim_drops` at byte 24 (32-byte v1 table) accepts a live
reserved frame, its owner namespace, exact canonical source NBT, saved stack
outputs, and a registered archive compare-and-replace from that namespace.
It requires a unique loaded entity UUID, fences the entity and world,
checkpoints the unchanged reserved source, and commits the archive and output
UUIDs through the durable drop journal. It never consumes the reference item;
other viewers retain their own claim. An invalid or stale source fails without
publishing outputs. Do not publish the same drops separately.

`spawn_cart(world, pos, yaw, owner, table, seed)` is the appended byte 32
operation (40-byte table on 64-bit hosts). It accepts a registered private
container provider and an active loot table, reserves the table before the
chest cart is published, and fails if the spawn position is unloaded or
native spawn admission rejects it.

`settle_cart` starts at byte 40. Tick callbacks are phased across loaded
carts and run after the native tick mutation fence has been released. A break
callback runs after native admission and before destruction. It can veto
normal removal and settle the private archive and native cart with one
journal decision. Settlement can leave the private cart intact, retire it
without a vehicle drop, return it to an empty vanilla cart, or retire it with
the ordinary vehicle item when entity drops are enabled.

`end_ship_elytra` starts at byte 48. Register a deferred chest loot table
for the generated End-ship marker, or pass an empty table to distinguish its
frame proposal from ordinary structure frames. The self-support callback
lets an owned frame remain without its backing block.

### Private item frames (`moddedmc:private_item_frames` v1)

`private_container::require_item_frames()` exposes `spawn` at byte 8 of the
16-byte v1 table. Supply a live world, loaded cell, outward face (0 down,
1 up, 2 north, 3 south, 4 west, 5 east), registered private container owner
and the named-root NBT of one nonempty item. The host reserves the reference
before publishing the native frame. The provider handles visibility, support
and claims through `moddedmc:private_containers`. This operation creates a new
reference without consuming an inventory slot. Only call it for an authorized
creation action. Invalid inputs and failed reservations return false.

### `moddedmc:archive_drops`

SDK `block_output::require_archive_drops()` exposes `spawn` at byte 8 in
the 16-byte v1 table. Compare the complete registered archive preimage
with a changed replacement and queue up to 64 exact saved item stacks at
an explicit loaded world position. An absent archive preimage can start
a claim. A claim with zero outputs is valid. An optional source guard
requires a loaded custom block entity with the same runtime state,
incarnation, and complete saved NBT. The host holds its fences through
the archive decision. The source cell stays unchanged.

The archive and all output UUIDs share one durable decision. The journal
owns the output records until retirement and the durable publisher owns
them until each entity record is acknowledged. A failed admission leaves
the archive and all outputs uncommitted. A committed pending decision
requires startup recovery. Callers account for the exact item IDs,
components and counts in the opaque claim and must not independently
write the replacement or spawn any of the outputs.

Version 2 preserves the v1 prefix and adds `discard` at byte 16 (24-byte
table; SDK `block_output::require_archive_discard()`). Its synchronous
planner receives the exact saved root entity NBT and returns a replacement
archive plus up to 64 exact stacks, emitted at sink keys 0 and 1..N.
The serial world tick must own a live, uniquely indexed root without
passengers. The host journals the archive change, root removal and deferred
drop records together; outputs cannot publish before source retirement.
The planner must be pure, and the caller must account for every output.

Version 3 uses the original version 2 prefix and adds `spawn_with_held` at byte 24
(32-byte table; SDK `block_output::require_held_archive_drops()`).
`OutputHeldEdit` identifies the live borrowed block-use hand, the player
and exact saved before and after stacks. An empty replacement represents
a consumed or broken stack. The required source cell is compared and
flushed without changing it. The host journals the player inventory,
archive and one or more deferred item outputs together. The host also
updates the borrowed stack after the durable decision so that the outer
callback cannot overwrite the committed inventory.

Native deferred container conversion on the engine revision supporting
single-slot sources additionally admits unopened decorated pots and untouched
suspicious sand/gravel with a nonempty loot table, empty item slot and no
prior brush progress. The existing proposal callback and source/seed CAS
are unchanged. A mod must register its own destination and interaction
handler; an unsupported destination remains vanilla.

### `moddedmc:staged_actor_spawn`

`moddedmc:staged_actor_spawn` v1 (SDK `native_entity::require_staged_actor_spawn`)
provides `compare_spawn(settings, player, stack, expected, replacement)` at
byte 8 in a 16-byte table. It identifies the active main or offhand slot
from the borrowed item-use stack handle. The complete expected stack must
match both the staged copy and the live inventory. The nonempty replacement
preserves the item ID and count and may be identical in creative mode.
Nested, already committed, stale and unavailable callbacks are rejected.
The player checkpoint and actor publication share one durable decision.
The host mirrors the committed stack into the callback and queues the
actor for publication after retirement. Use a fresh actor UUID per action
and perform any associated effects only after success. False leaves the
stack and actor uncommitted. A committed pending decision requires startup
recovery. This interface leaves reload and item-use control to the caller.

Version 2 (SDK `native_entity::require_staged_actor_pair`) provides
`compare_spawn_pair` at byte 8 in a 16-byte table. It applies the same staged
preimage checks and commits two distinct native actor UUIDs in the same
decision as the stack. Both target chunks must be loaded in the same server
save, and the first actor must be in the player's current world. An unchanged
replacement is allowed for a durability attempt that caused no wear. For a
non-creative player, an empty replacement is allowed when the expected stack
contains one item at its last point of durability. Each actor is published
from the journal after retirement, including after recovery.

### `moddedmc:managed_mob_transactions`

Require `inventory_menu::require_managed_mob_transactions()`. Version 1
has a 16-byte table with `commit` at byte 8. Within a managed menu callback,
commit the opaque registered mob state and the host's proposed player
inventory and cursor checkpoint as one durable decision. The 72-byte
`ManagedMobStateEdit` carries the mob UUID, exact position, expected state
and replacement state at offsets 0, 16, 40 and 56 respectively.
The mob must be alive, registered to the menu's namespace, present in the
same world and uniquely indexed as a root entity. Its state and position
must still match. Unavailable checkpoints, stale state, unchanged state,
world drops and repeated commits are rejected. The mod validates menu
ownership, the backing slot mapping and opaque state accounting; the
host validates the proposed menu transfer and journals the exact player
and entity images before publishing either. False means no decision was
committed; incomplete committed decisions require startup recovery.

Version 2 preserves that original prefix and adds `pick_up_one` and
`settle_cell` at bytes 16 and 24. Require
`inventory_menu::require_managed_mob_delivery()` for a registered mob's own
world tick. Pickup uses the native item event and moves exactly one matching
loose item into its otherwise empty off hand; a stale item, occupied hand or
cancelled event leaves both untouched. Settlement compares the actual hand and
one nearby same-namespace custom cell, then publishes the physical offhand
remainder and complete saved block entity together. The port owns its tag,
capacity and recipe decisions. The existing actor/block checkpoint covers
settlement; pickup uses ordinary native live pickup semantics.

`moddedmc:actor_transaction` v1 is a separate named interface; require it
with `native_entity::require_transactions()`. It compares the actor's full
UUID (a borrowed 16-byte array in the C ABI), optional opaque payload, up to 32 distinct namespaced saved compounds
(the same keys used by `Entity::data`) and optionally up to 37 exact physical
player slots in one live operation. Absent compounds are represented by empty
bytes; a payload can itself be empty. Compounds are compared as complete NBT,
including item components, and each is limited to 64 KiB. The reserved
`moddedmc` namespace is not writable through this operation.

Pass no player and no slots for an actor-only commit, including inside a
managed-menu commit callback. Player slot edits use the same exact-stack
validation and client synchronization as `player_item_transaction`; calls
from a staged held-stack interaction must defer to a context where the
player inventory is not borrowed. Invalid or stale inputs, actor removal
observed before commit, or lock contention return false without applying
the edits. The mod owns accounting inside its opaque compounds.
Version 2 (`native_entity::require_block_transactions()` and
`Transactions::compare_with_block`) additionally coordinates one loaded custom
block entity, using the same position, state, incarnation and complete saved
NBT guards as `player_item_transaction`. A stale block, actor or player
preimage rejects the entire transaction. The v1 signature remains available.
Actor, player and optional custom block participants flush exact preimages
and journal the decision before publishing changes, including the
player/cursor image of a managed-menu actor commit. An actor that is itself
a passenger is rejected. A checkpoint of a root actor carries its serialized
passenger tree through live apply and replay without changing the tree.
The block journal identifies a cell by dimension and coordinates, and stores the stable block
name/properties and complete entity NBT. Unavailable saves, ambiguous
identities, unloaded block entities, external plugin block data and
contended checkpoints reject the operation. A committed incomplete
decision stops the host for startup recovery. Spawn-once and unloaded-actor
ownership are not provided by this interface.

Version 3 appends `compare_publish` to the v2 table (offset 16, size 24 on
64-bit hosts). Require it with `native_entity::require_actor_publication()`.
Compare a native interaction actor's exact UUID and opaque payload and one
registered archive preimage, then replace both and queue 1–64 native actor
outputs in the same durable journal decision. All outputs have fresh distinct
UUIDs, nonempty payloads, registered kinds and loaded positions in the same
world. Source admission requires a root entity and rejects serialized
passengers for this publication operation. This covers custom projectile actors and
their machine index, not arbitrary vanilla projectile types. Output records
are deferred until retirement and published exactly once by UUID; callers
must not separately spawn outputs or write either source.

`Actors::require_visual` checks the visual extension. `Actor::show_sleeping`
attaches a stock mannequin or skeleton to an actor.
The model follows the actor with the supplied offset, and Java right-clicks on
the model are routed to the actor after the normal reach checks. The model
disappears with the actor and is recreated by the mod on `Loaded`.
`Actors::player_profile` captures the player's profile for the mannequin,
including available signed skin properties, visible skin layers, and the
main arm. The visual also accepts
saved item stacks for both hands and the four armor slots.

`Actors::require_horizontal_visual` checks the appended
`Actor::show_horizontal` operation. Use it for an unsaved mannequin or
skeleton that lies face up or face down. The companion applies the rotation
to the tracked visual model, including equipment. The owning actor retains
the original physics and interaction behavior.

`Actors::require_seats` checks the appended native actor seating extension.
`Actor::configure_seats` takes 1–512 yaw-relative seat offsets and up to 512
ordered dismount candidates, all finite and within 64 blocks per axis.
The seat count is a hard passenger limit, including forced mounts. Dismount
candidates are checked against the world by Pumpkin before use. Reapply the
configuration in `Loaded`; it is not part of the saved opaque actor payload.
Riders keep their indices when other passengers mount or dismount.
Saved non-player passengers also retain their indices when loaded; a removed
seat in a new layout is reassigned to the first free index. Player sessions
and the layout itself are managed separately from nested passenger NBT.
`Actor::mount_seat` selects an explicit vacant index (occupied and out-of-range
indices are rejected), while ordinary mounting uses the first vacant index.
`Actor::passenger_seat` returns the assigned index for a direct passenger.
`Actor::switch_seat` moves a mounted rider to a vacant seat without reordering
passengers. `Actor::set_seat_dismounts` accepts one exact yaw-relative point per
seat (or an empty slice to clear it); the host uses it if the standing rider's
bounding box is collision-free and inside the world border, otherwise it uses
the ordinary safe dismount candidates and vanilla fallback.
`Actor::clicked_hit` (also `Actors::clicked_hit(entity)` in held-item
callbacks) returns the finite client hit coordinates relative to the actor's
origin in world axes, before yaw rotation. It returns none outside the
positioned interaction, including interactions without a hit vector.

`tests/scenarios/abi-native-entity.txt` covers use, chunk unload and load,
clean restart, the two stock models, and permanent removal.

## Player actions (`moddedmc:player_actions` v1)

The optional Fabric companion advertises semantic key actions. Require this named
table in `Mod::start` to stage actions before worlds load. Its original C prefix is two
pointer-sized fields: `size: usize` (offset 0) and
`add(Reg, Str id, Str translation, Str default_key, u8 phases, PlayerActionCallback) -> i32`
(offset 8, prefix size 16 on 64-bit). The appended
`subscribe(Reg, Str id, u8 phases, PlayerActionCallback) -> i32` is at offset 16
(prefix size 24 on 64-bit). The appended
`add_target(Reg, Str id, Str translation, Str default_key, u8 phases, TargetActionCallback) -> i32`
is at offset 24 (table size 32 on 64-bit). Registration copies the strings; duplicate custom ids are
rejected and definitions become visible only after successful mod registration.
The callback is `unsafe extern "C" fn(WorldRef, EntityRef, Str id, u8 phase)`.
All handles and the id are borrowed for the call. The phase mask selects
pressed (1), held (2), and released (4); the callback receives one phase at a time.
The Rust SDK exposes `player_actions::require` and `PlayerActions::add`.
Use a single Rust callback per mod and dispatch by action id.

`PlayerActions::require_target` checks the appended field; `add_target` registers
a rebindable action that requires an entity under the client crosshair.
Its callback is `unsafe extern "C" fn(WorldRef, EntityRef player, EntityRef target, Str id, u8 phase)`.
Both entity handles are borrowed. The server resolves the id and UUID in the
player's world and checks alive status, authoritative entity interaction range
and unobstructed line of sight before invoking the registering mod. The mod
still checks gameplay-specific authorization.

`PlayerActions::require_mounted` checks the appended field. Subscribe with
`PlayerActions::subscribe` and the SDK constants for `moddedmc:mounted_attack`,
`moddedmc:mounted_use` (pressed, held, released), and
`moddedmc:double_tap/forward`, `moddedmc:double_tap/back`,
`moddedmc:double_tap/left`, `moddedmc:double_tap/right` (pressed only).
Each registered mod may subscribe once to each built-in; callbacks are dispatched
to every subscriber of the requested phase. Direction is encoded in the id to
preserve the existing callback signature. Mounted inputs use the player's
current vanilla key mappings and do not create additional controls. Attack and
use are intercepted while the host confirms that the player rides a mod mob;
movement keys still steer normally. Double taps require two rising edges on
the same key less than 300 ms apart. Input state resets when the mount changes.

Use namespaced action ids, translation keys and Minecraft key names such as
`key.keyboard.r`, `key.keyboard.unknown` (unbound), `ctrl+key.keyboard.4`, or `alt+key.keyboard.z`. The modifier is required in addition to the rebindable base key.
The companion creates rebindable controls grouped by action namespace and stores
the chosen keys locally. Stock clients do not receive or send action packets.
An untargeted pressed-only action can use `moddedmc:item_attack/<item_model>/<passenger_type>`.
The companion routes the normal attack input when the local player's selected
stack uses that model and the player carries a passenger with that native
carrier type. The server callback checks the live selected item, passenger and
ownership before changing anything.

An untargeted pressed-only action can use `moddedmc:shift_scroll/<item_model>/<+|->`.
The companion sends the matching action and consumes vertical scroll when the
player holds the item model in the main hand and sneaks outside a screen.
The server callback must verify the held item's identity and the player's sneak state.

For an untargeted pressed-only action, `moddedmc:ctrl_use/<item_model>`
replaces the ordinary main-hand use gesture while the equipped model matches
and Control is down, outside a screen. A sneaking use still follows the
ordinary path. `moddedmc:ctrl_scroll/<item_model>/<+|-|~>` handles Control-wheel
instead: `+` and `-` are signed steps; `~` signals a positive fractional
step to a tool that distinguishes it from a whole step. The companion sends at
most 16 step actions for one wheel event. Without a matching binding these
gestures remain ordinary input. Existing Shift-wheel bindings are unaffected.
The callback must recheck the real held item and permissions and derive targets
from live server state; an action contains no client-selected coordinates.

An action namespace can ship `assets/<namespace>/lang/en_us.json` with its
translation keys and category label `key.category.moddedmc.actions.<namespace>`.
A pressed-only, untargeted action can use
`moddedmc:inventory_button/<x>/<y>/<creative-x>/<creative-y>` as its default key.
The offsets are relative to the survival or creative inventory and each is in
the range -1024 through 1024. The catalog uses the same input packet as a key.
Ship both sprites at
`assets/<namespace>/textures/gui/sprites/inventory_button/<action>.png` and
`assets/<namespace>/textures/gui/sprites/inventory_button/<action>_highlighted.png`.
Mods must still validate gameplay conditions such as ownership, cooldown and riding.

Configuration capability bit 2 on `moddedmc:negotiate` enables the play channel
`moddedmc:player_actions`. Its protocol is version 1: client requests the
catalog with bytes [1,0] on join; server replies [1,1], a big-endian u16 count,
then each entry's id, translation and key as u8 byte lengths followed by UTF-8,
then its u8 phase mask. Client input is [1,2,phase,id-byte-length,id bytes].
Subscribed built-ins appear once in the catalog with key `moddedmc:mounted`,
translation equal to their id and the union of subscribed phases. A companion
queries a newly observed vehicle with [1,3,vehicle-id:i32 BE]. The host replies
[1,4,vehicle-id:i32 BE,confirmed:u8] (1 only if that vehicle is the player's
current registered mod mob). The companion requires a matching local vehicle
and confirmation before intercepting inputs; the host independently checks
current mounted status on every built-in action. The query shares the input
rate limit. The host can also send [1,5,duration:u32 BE] to request a bounded
fall-flying boost (0 cancels). The companion applies it only during eligible
flight; this packet is server-to-client only. Original v1 action packets and
catalog layout are unchanged.
After the original catalog request, a capable companion sends [1,9] to
negotiate target actions. The host replies with the same catalog including
targeted entries marked by phase bit 128; legacy catalogs omit these entries.
Target input is [1,10,phase,id-byte-length,id bytes,entity-id:i32 BE,UUID:16 bytes].
The host accepts it only after negotiation and applies the existing action rate
limits. Untargeted input cannot invoke a targeted callback.
The host caps the catalog at 128 actions, ids and translations at 128 bytes,
keys at 64 bytes, checks the action and phase, rejects dead players and
rate-limits input to 128 packets per second and repeats of the same phase
of an action to 40 ms (held: 150 ms). Held input is sent every four client ticks.

## Inter-mod services (`moddedmc:services` v1)

Mods can publish immutable, process-lifetime `#[repr(C)]` function tables to other native
`.mmc` mods. The service registry is a host interface discovered from `Mod::start` with
`moddedmc_api::services::require_host()`. Its C table begins with `size: usize` followed by
`publish(Reg, Str name, u32 version, *const c_void table) -> i32`. The service name uses
`<provider_mod_id>:<path>`; only a mod can register a service under its own namespace.
Versions are independent for each service. Duplicate (name, version) or invalid pointers
and names are rejected. No Rust-owned objects, string allocations or vtables cross the ABI.

The publisher uses `unsafe { services.publish(registry, "create:kinetics", 1, TABLE_PTR)? }`
from its `Mod::register`. The pointer must identify an immutable static table beginning
with its byte `size` and stay valid until the server exits. The host stages service
publication along with other mod definitions and makes it visible only after successful
registration. The SDK consumer uses `unsafe { moddedmc_api::services::require::<T>("create:kinetics", 1)? }`
inside `Mod::start`. `T` must match the provider's exact published C layout. The SDK
checks the table's byte size and fails initialization if it is unavailable; mods must
check the published table's `size` before reading any appended extension.

For a consumer to require a service during startup, its `.mmc` `mod.json` must declare
a `dependencies` array of provider mod IDs, e.g.

```json
{"id":"my_addon","version":"1.0.0","abi":1,"dependencies":["create"]}
```

The loader processes dependencies deterministically, registering providers before running
their consumers' `Mod::start`. Missing or failed providers and cycles skip the affected
mods with an explicit log message. A missing service version also fails `Mod::start`
without starting the consumer. Mods without dependencies retain existing startup order
and first-tick registration timing unless they request a pre-world content interface.

### Lootr team resolvers v1

Native add-ons with a `lootr` dependency may register a team ownership
callback using `moddedmc_api::services::lootr_team::register(id, priority, resolve)`
during their registration. The typed helper supports one callback per native
library. The callback reads the borrowed player and returns an optional UUID.
Callbacks must remain callable for the lifetime of the server, must be
thread-safe, and must not mutate the world or invoke Lootr recursively.
A declined resolution denies access instead of selecting a different inventory.
The service is `lootr:team_resolvers` v1. Its registration table contains
the size and a function accepting a borrowed resource ID, signed priority
and a process-lifetime C callback.

With `team_loot=true`, an explicitly pinned registered resolver wins;
otherwise the greatest priority wins (native scoreboard resolver: -1000;
equal priority external IDs are ordered lexicographically, with the native
resolver winning its own ties). Missing pins log a warning and fall back
to priority selection. The registry freezes on first resolution, so a
late registration cannot move claims between owners during play.

### Create fan processing v1

Create publishes `create:fan_processing` version 1. An add-on declares a
namespaced processing ID, priority, optional timer flags, and two process-lifetime
callbacks during startup. Declarations are frozen before the first fan query.
Create's native priorities are 100 (blasting), 200 (smoking), 300 (haunting),
and 400 (splashing); native types win equal priorities.

The validity callback receives the catalyst block ID and the still-fluid ID
only for actual liquid blocks. The recipe callback additionally receives the
saved input stack and returns a JSON array of plain Create processing results
(`id`, optional `count` and `chance`) in sink key zero. Both callbacks are
synchronous read-only queries; Create owns stack mutations, result rolls,
airflow and persistent timers. `DOUBLE_TICK` models add-ons that run a Java
mixin alongside Create's own processing pass; `RETRY_TRANSPORT` permits
another match after a transported item's timer reaches -1.

### Item energy v1

Optional item energy providers publish `<mod_id>:item_energy` version 1.
Consumers can use `services::item_energy::for_item(canonical_item_id)` after
registration to resolve the item's namespace without a mandatory package
dependency or a hardcoded provider list. Missing providers return `None`.
Inspection and transfer are synchronous pure proposals over a saved item stack;
simulation returns the accepted FE without a replacement. A positive real
proposal returns the full replacement stack. The SDK checks energy conservation
and capacity, and the consumer must check the replacement's item identity and
count and compare the original preimage before committing and debiting its source.

### Curios accessories v1

The Curios port publishes `curios:accessories` version 1. Player slot types come
from datapack `data/<ns>/curios/slots/` and `entities/` files, as in Curios, so
an add-on ships the release jar's `curios/entities` file and `curios:<slot>` item
tag and its items can be worn. Consumers call `services::curios::lookup()` at use
time (no package dependency) and `Table::equipped(world, player_uuid, slot)` for
the occupied slots of one slot type, keyed by index, as saved stack NBT. The read
is a snapshot. `Table::replace` (appended in v1; check `size`) writes one worn
stack only if it still equals the bytes the consumer read, and an empty
replacement empties the slot. It returns false on a stale read or an older provider. `Table::slots` (also appended) lists the player's slot types in screen order, and
`Table::find_first(world, player, matches)` returns the first worn stack, with its slot
type and index, that the predicate accepts, like `CuriosApi.findFirstCurio`.

### Curios storage v1

`curios:storage` is a separate optional service for accessories that reference
another mod's inventory. Its `repr(C)` table contains a byte size, then
`foreign_clear` and `exchange`. Existing `curios:accessories` consumers are unchanged.

- `foreign_clear` checks the saved worn stacks of all players, including offline
  players. A nullable UUID excludes one owner whose local inventory the caller
  checks separately. The synchronous predicate only inspects borrowed stack
  bytes. A match, an unavailable archive or a callback failure rejects the check.
- `exchange` borrows a `RawExchange` with a player UUID, slot name, index,
  exact before and after stack bytes, the caller's saved key and both images of
  its archive. The provider rechecks the slot and commits both registered
  archives with `SavedData::compare_transfer`. Both records must already be
  durable. An empty expected stack means the index must be vacant. Only a
  valid, nonempty stack within its native count limit can be inserted. Older
  providers reject this operation. Plain accessory replacement still requires
  an occupied slot. A stale image changes neither record. The caller must never write
  its replacement separately or retry with a weaker operation.

The SDK helper `equip_first` visits the provider's slot types in order and
tries the first vacant index of each. Every attempt uses the same caller
archive preimage. Only one can consume it. A failed attempt leaves the
source owned by the caller, subject to the same preimage check.

All fields and callbacks are borrowed until return. Use
`services::curios::storage::lookup()` after startup. If an older Curios provider
offers only accessory reads, do not initialize storage through a separate
stack write.

### Create stationary energy v1 routing suffix

The `create:stationary_energy` v1 table retains its original `Table` prefix.
The additive `RoutingTable` suffix permits `declare_composite` when the
advertised table size covers the extension. Ordinary `declare` providers
retain the nonrecursive leaf contract. A composite transfer can call other
endpoints synchronously in the same world, but not revisit a block position
already on the active route (including through a different face), or exceed
32 active endpoints. Access callbacks must remain leaf queries. A simulated
transfer cannot initiate a committing nested transfer. The dispatcher does
not hold the endpoint registry lock across provider callbacks. The composite
provider is responsible for releasing its owner locks before invoking another
endpoint. The additive `IdentifiedTable` suffix provides `declare_identified`,
`reserve_simulated`, and `refund_simulated`. Composite consumers require this
suffix with `require_accounting`. A leaf quote supplies the canonical physical
store position and slot and its total available FE in the requested direction;
the normal transfer callback still enforces the per-call limit. Aliased faces
and multiblock members must quote the same identity. The dispatcher scopes a
shared capacity ledger to the outermost simulated route, keyed by provider,
physical identity and direction. Nested calls to unidentified legacy leaves
fail closed; direct leaf dispatch remains compatible. Composite callbacks may
reserve a nonempty path of distinct, provider-local edge IDs and available FE
in the simulation overlay, then refund only the unaccepted part. Real routes
must reserve and settle their own live edge budgets. Quotes and simulation
must not modify any live state. This does not provide cross-owner crash atomicity.

The additive `ExtractionTable` suffix enables `declare_extractor` for an
identified leaf and `move_to` for a synchronous source-to-receiver route.
The dispatcher checks the source capability and identity, quotes extraction,
excludes every alias of the source physical store, and simulates receiver
admission. The source callback reserves its own FE before invoking the
single-use `Sink`; it must hold no owner lock across the sink invocation and
refund any rejection directly to the original store. Extraction-only owners
must not rely on their public receive capability for refunds. Legacy sources
without an extractor fail closed; direct transfers remain unchanged. The
sink may not be retained or called asynchronously. `move_to` returns only
the accepted FE, not the reserved amount. This is synchronous conservation,
not a cross-owner durable transaction.

The mounted energy v1 service also offers an additive identified suffix:
`quote` identifies the unique live external-bearing body, aggregating all
its validated accumulator groups rather than identifying the dock block.
All docks of the same body quote the bearing position and reserved slot
`u32::MAX`. `extract_to` forwards the same single-use sink to Create, which
owns the mounted NBT, releases its bearing mutex before delivery and restores
the unaccepted extraction to the original group distribution. Ambiguous or
pending-save bodies reject read-only quotes. The original mounted-energy
table prefix remains unchanged.

#### Durable energy proposals

The optional `SettlementTable` suffixes on `create:stationary_energy` and
`create:mounted_energy` preserve both v1 prefixes. A stationary provider
registers its identified leaves with `stationary_energy::settlement::declare`.
The dispatcher supplies a face, exposed port, quoted physical store, direction
and exact positive quantity for each side. The two amounts must match and the
physical stores must differ. Composite routing still owns edge reservations.

The provider rechecks the port, physical identity, limits and current capacity.
It lends complete block-entity preimages and proposed replacements through
`Decision::commit`. A single-cell store can use `Decision::commit_port`.
The physical store must change. A multiblock member or dock can be an unchanged guard.
An archive-backed owner lends the port and one exact archive edit. A portable
interface can forward the decision to the mounted owner with `MountedEnergy::settle`.
Only the first submission counts, including a refusal. A callback cannot
report success on behalf of the journal.

The source proposal stays borrowed during the receiver callback. Use only
nonblocking owner locks and do not reenter energy routing. Publish mirrored
state only when the decision succeeds. The host compares up to eight distinct
cells and at most one archive under `moddedmc:multi_entity_cas` v1. A refusal
leaves the energy at the source. Never follow a failed decision with a
separate debit or credit. Existing one-sided transfers and legacy extraction
callbacks do not provide this guarantee.

Two distinct stores can share a cache lock or the same saved-data key. The
optional `stationary_energy::settlement::group::Table` suffix registers a
group of identified leaves after their individual planners. A route within
the same registered group calls its joint provider once. The same direction,
quantity and store checks apply. Both changed store cells must be present,
or both port guards and one combined archive edit. The provider can publish
both cached values after a successful decision. Refusal ends this offer.
The optional mounted `GroupTable` forwards the joint request to the owner of
two different moving bodies. A route between groups uses the individual planners.

An optional `GuardedArchivePairTable` suffix advertises that the loaded Create
dispatcher supports two independent archived leaves. Registering the stricter
Battery planner requires both this marker and Host multi-entity CAS v10 via
`stationary_energy::settlement::guarded_archive_pair_available()`. Existing
zero/one-archive routes and joint same-owner group proposals retain their
original path and decision semantics; older loaded Create packages use the
existing leaf quotes/extractor, never a new unsupported two-owner offer.

### Create heat v1

The typed `moddedmc_api::services::create_heat` table is provided by Create.
Require it with a `create` package dependency during `Mod::start`. During
registration, call `HeatSources::declare_state` for each exact heater state,
including cold states. The add-on owns heat transitions. Create resolves the
selectors to runtime state IDs once after registration and uses them for
basin and boiler heat queries. `HeatSources::heat_for_state` also reads native
Create burners; an unrecognized state returns `None`, distinct from a recognized
cold heater (`Some(Heat::None)`). The C wire values are 0–4 for none, smouldering,
fading, kindled and seething; 255 means unrecognized. The service does not grant
native blaze-burner item interactions or arm fueling to other blocks.

The append-only boiler extension is available through `require_boiler_heat()`.
Older providers remain usable through the original `require()` prefix. Register
an exact state with `BoilerHeatSources::declare_state` when its numeric boiler
heat differs from its basin heat: -1 is cold, 0 is passive and 1–18 are active
heat units. `BoilerHeatSources::heat_for_state` returns `None` for an unknown
heater. Without an override, the native burner mapping remains -1, 0, 1, 1, 2.
The numeric declaration does not change the basin heat classification.

### Create mounted energy v1

`moddedmc_api::services::create_mounted_energy` declares an upright,
square energy multiblock with a per-block capacity and bounded width/height.
The exact registered states have `bottom` and `top` boolean properties.
Controllers own `Size`, `Height`, `EnergyCapacity` and
`EnergyContent.energy`; member `Controller` coordinates use int[3].
Create captures the complete validated group, translates member pointers
when joining contraptions, and restores one controller on upright rotation.
A sideways placement splits into capacity-bounded single stores, preserving
total FE. The add-on owns stationary topology and must ignore moved removal
notifications. The v1 table appends `declare_interface` and `transfer` for
six-facing portable energy interfaces. Opposed matching interfaces dock to a
live mounted body; redstone at the stationary end prevents transfer. Transfer
is capped at 5,000 FE per call, supports simulation without mutation, and
changes the captured controller NBT rather than creating a second store.

### Create contraption hooks v1

`moddedmc_api::services::create_contraption` exposes
`create:contraption_hooks`. Require it during start and declare exact native
block-entity IDs during registration, with one transform/settlement dispatcher
pair per add-on. Registration opts the block into movement and captured NBT;
Create retains ownership of the captured state and compound. Existing special
mounted energy, tank and vault storage contracts retain precedence.

The pure transform gets the original runtime state, coordinate-free native NBT,
destination and rotation (X/Y/Z = 0/1/2, right-handed quarter turns 0–3).
Return the same block's valid runtime state and a complete replacement compound
(at most 64 KiB, including the NBT root),
or reject the placement. No world mutation, Create reentry or retained borrows.
The provider copies and validates the output before placing anything, then
places with UPDATE_MOVED and restores native NBT under the usual rollback path.
No new runtime states are allocated for transient rotation.

After the entire body's placement and NBT restoration succeed, each registered
block receives one synchronous settlement notification, with its destination
and the complete destination position list (excluding the controller).
Callbacks can rebuild their own graph from the restored world and distinguish
internal from external links; they must not reenter Create. There is no
notification on rejected proposals or rolled-back placement. This is an
in-process placement contract, not a crash-atomic transaction. Add-ons must
ignore moved-removal destruction callbacks and rebuild caches from authoritative
NBT on load.

The appended movement callback reports the current cell center, local up vector
and displacement since the previous tick. It receives the captured state and
coordinate-free NBT. Use it for effects while the block is on a contraption and
keep Create state untouched during the callback.

### Create mounted fluid actors v1

`moddedmc_api::services::create_mounted_fluid_actors` lets an add-on opt a block
ID into Create's carried-body tick. The callback receives the world, carried
state, cell center, and temporary access to the same tanks as a standard
Portable Fluid Interface. Insertion accepts a component-free fluid and returns
the exact amount accepted in mB. Simulate first if an external source needs to
debit only the accepted amount. Committed changes are saved with the body.
The callback must return synchronously and avoid reentering Create.

### Create transported processing v1

`moddedmc_api::services::create_transport` registers exact processor states
above a Create belt or depot (two blocks above the transport). Require the
service during start, then declare each state during registration using one
dispatcher per add-on. The callback receives the processor's exact saved NBT,
transported stack NBT, state, incarnation, position, world identity, signed
RPM after overload handling, and whether the stack is already held.

On arrival return Pass or Hold; on subsequent held ticks return Pass, Hold,
Replace (same item and count, complete replacement stack and processor NBT)
or Convert (count consumed, complete outputs and processor NBT). Remaining
items stay held; outputs leave the belt processor. Create validates outputs
and checks the machine's exact snapshot before changing the in-memory
transport; failed comparisons retain the input. Both modified participants
are marked for saving, but this is not a crash-atomic transaction across
block entities. Do not reenter Create or mutate the world during a proposal.
Output count and bytes are bounded, and output stacks are split at their
effective stack limit. No custom recipe or sequenced-assembly registry is
provided by this interface.

### Create fluid tanks v1

The typed `moddedmc_api::services::create_fluid_tanks` service integrates an
add-on's single-fluid block entity tank with Create's pipe network. Require it
during startup; during registration declare each exact state, capacity in mB,
face mask (bits down, up, north, south, west, east), and the root NBT tank field.
The field holds `{Fluid:{id,amount,components?}}`; absent or empty means an empty
tank. Declared faces allow insertion and extraction. Create guards writes against
the entity state, incarnation and saved preimage and preserves other owner fields.
This is a single-tank storage contract, not a general item-fluid capability or
multi-tank callback interface.

The appended declare_multiblock registers a separate vertical tank family
with the standard bottom/shape/top state schema and controller NBT. The
add-on registers every state and uses the block ID for its entity type.
Create calls the process-lifetime fluid filter before incoming transfers.
Families form and split independently, with the existing pipe and mounted
tank storage. Changing the filter preserves fluid already stored.

The owning add-on forwards block-use and pre-removal events through
use_multiblock, replaced_multiblock, and multiblock_events. The portable declaration connects a
matching pair of add-on interfaces to one declared mounted tank family.
A port's connected state uses facing plus connected=true. Unconnected
states have just facing. Export middle, middle_powered, and top as display
parts under the port's block path.

For a horizontal fluid hatch, call `require_hatch_callbacks` at startup.
The optional `use_hatch` and `replaced_hatch` fields follow `multiblock_events`.
The owner registers the hatch, forwards block use with the staged hand, and
forwards removal while the old filter is readable. Skip unloads and changes
between states of the same hatch. Create checks the attached face and commits
the tank controller and the player inventory or overflow in one transaction.


### Create kinetics v1

The SDK table `moddedmc_api::services::create_kinetics` is provided by Create.
Declare the `create` package dependency and call `create_kinetics::require()` in
`Mod::start`. An add-on registers its own loaded custom block entity with
`Kinetics::register(world, pos, Drive, restore)`; a generator supplies signed
world-axis RPM and capacity per absolute RPM, and a consumer supplies stress
impact per absolute theoretical RPM. Axes are X=0, Y=1, Z=2 and shaft face bits
are down/up/north/south/west/east. A motor with a single east shaft uses bit 5;
a through-X shaft uses bits 4 and 5. Only faces along the declared axis are valid.
The provider uses Create's ordinary rotation propagation, gearing and stress
network, so effective RPM becomes zero during overstress while theoretical RPM
remains available in `Reading`. `shaft_faces` supplies the connection mask for
placement logic, even when a native Create block is stopped.

Call `register` on placement (`restore=false`) or load (`restore=true`), `update`
when speed, capacity or impact changes, `remove` when a block is physically
removed and `unload` for chunk unload. Call remove then register for shaft geometry
changes. These calls are synchronous world-tick operations, not reentrant
callbacks from a Create-triggered world mutation. Initial attachment happens
on Create's next tick. The provider persists its own `CreateKinetics` compound
using the entity identity and guarded NBT update; consumers must preserve that
compound when saving their own fields. No host ABI table changes are needed.
Providers needed by an addon register eagerly before worlds load.

### Mounted pointer input

A player action may use the companion aliases `moddedmc:mounted_use`
or `moddedmc:mounted_jump` to observe the player's current vanilla binding
while mounted. These aliases do not register duplicate key mappings. The
Use alias yields while either hand holds an animated usable item. An
appended effects callback offers Use capture before the first press. The
companion matches it to the vehicle's entity ID and UUID and expires it
after six client ticks. An active pointer lease also suppresses vanilla
use. The callback still validates the player's mount and role.

`PlayerActionsV1::add_mounted_pointer` appends at offset 32 (40-byte table on
64-bit hosts). It registers an ordinary rebindable action plus a synchronous
mouse and wheel callback. The server only dispatches pointer frames for a
negotiated client that is still riding the exact UUID and entity ID of a
recent `Effects::mounted_view` lease for the action. The mod must still
enforce seat authority. Older hosts and companion builds retain ordinary
action and camera events. SDK `PlayerActions::add_mounted_pointer`.
See the [companion wire format](COMPANION.md#held-mounted-view-version-1).

`PlayerActionsV2::add_hover` registers an ordinary key action plus a
screen-slot callback. Negotiated companions send the current screen sync ID
and hovered protocol slot. The host resolves it to a player inventory slot
(kind and inventory zero), or a registered managed menu's kind, inventory
and slot, supplying the current saved stack bytes. A missing hover in a
managed view uses `u32::MAX`. Stale screen IDs, foreign container slots,
unregistered actions and unnegotiated packets are rejected. Mods must still
authorize the selected item and recheck custody before opening or moving it.
Older companions receive the ordinary key action without the hover flag.

### Small Ships dockyard factories

A Small Ships add-on with ID `example:longship` can publish
`example:smallships_factory/longship` v1 during registration with
`services::small_ships_factory::publish`. The static, size-prefixed table
has one callback. It receives the selected bare wood ID and emits one JSON
object at sink key zero. The callback is synchronous and side-effect-free.
Returning false or supplying a missing, repeated or oversized result
rejects the preview or build before any material is charged.

Set `"factory": true` in the add-on's
`data/example/smallships_hulls/longship.json` to use this service.
Alternatively put the same object in the definition's `geometry` field.
The object contains `carrier_width` and two arrays, `hull_parts` and
`mast_parts`. Each part is `[fore, vertical, lateral, width, height]` in
blocks. Its bottom is at the vertical offset and its square footprint is
centered at the fore and lateral offsets. One or more hull parts and up to
32 combined parts are allowed. The carrier width must be between 0.25 and
4 blocks. The yard validates dimensions and keeps its existing base-hull
fallback for definitions without a geometry or factory. Paid jobs and
finished hulls save the geometry, so completing or reloading an admitted
job does not depend on calling the factory again.

Only explicit dependencies on native `.mmc`/other discovered mod IDs are supported;
this is not a Java classloader, Java `ServiceLoader` or a binary interface for Rust
trait objects. The table is synchronous and its callbacks must not unwind across C.
Tests: `tests/fixtures/abi-services` packs two independent native DLLs;
`tests/scenarios/abi-services.txt` verifies startup ordering and round trips, and
`tests/scenarios/abi-services-missing.txt` verifies a missing provider is skipped.

`moddedmc:content` v1 appends `on_random_tick(reg, block, callback)`.
Bind one callback per block already staged by the calling mod. The SDK uses
one Rust callback for the list of block IDs passed to `Content::on_random_tick`.
Pumpkin selects positions from ticking chunk sections using the world's random
tick speed. It dispatches custom samples in dimension order on the server
tick thread after the parallel world workers have joined. It skips samples
whose state has changed or whose chunk is no longer loaded.
Require the field with `Content::require_random_tick()` in `Mod::start`.

`moddedmc:entities` v1 appends combat and projectile operations after `age`.
All SDK calls check their individual field offsets and return `None` if an
older host lacks the field.
Require `EntitiesExtension::CombatEffects`, `Freezing` or `Projectiles`
at startup when the corresponding group is mandatory.

- `Entity::hurt_by(attacker, damage_type, amount)` uses the registered damage
  type with the loaded attacker as both direct and causing entity. Damage
  still passes through the engine's usual damage hooks and mitigation.
- `Entity::remove_effect(id)` removes an active vanilla status effect and
  reports whether it was present. Players use the player-specific removal path.
- `EntitiesExtension::EntityEvents` requires three appended fields:
  `broadcast_event(EntityRef, u8) -> bool` (byte 416) broadcasts the Java
  entity event to tracking players and the entity itself;
  `remove_all_effects(EntityRef) -> bool` (424) removes all active effects
  using native removal semantics, returning false if none were removed;
  `set_custom_name(EntityRef, Str) -> bool` (432) accepts a UTF-8 JSON text
  component (up to 64 KiB) and updates entity name metadata. Saved item stacks
  also preserve styled `minecraft:custom_name` components as vanilla NBT.
  Each SDK method returns `None` when the field is absent.
- `EntitiesExtension::Senses` requires `player_fall_state(EntityRef, *mut PlayerFallState) -> bool`
  (byte 440), copying native fall distance (f32), last reported movement
  ([f64; 3]) and whether a player is currently
  falling normally (bool), excluding grounded, mounted, water, gliding, creative,
  spectator, flying and slow-falling players; and
  `game_events(WorldRef, EntityRef, f64, u64, *mut c_void, GameEventVisit) -> u64`
  (byte 448). The latter polls a registered mod mob's recent native dispatched
  game events, within its radius and the event's vanilla notified sections.
  The returned cursor is supplied on the next poll (initially zero). Callback
  arguments are borrowed for the synchronous call: context, event name, Vec3,
  source entity ID (-1 absent), source UUID pointer (null absent), source flags
  (1 sneaking, 2 silent, 4 spectator), and world tick (i64). The SDK copies them.
  Observations are transient, retained for two ticks and capped at 4096 per world.
- `EntitiesExtension::MobGeometry` requires
  `mob_geometry(Reg, Str, f32, f32, f32, bool, Str) -> i32` (byte 464),
  which registers a staged mob's unscaled width, height, eye height, push/knockback
  immunity and optional pass-through block ID (empty means none). The native
  dimensions follow the entity scale and are restored on load.
  `mob_spawn_clear(WorldRef, Str, Vec3) -> bool` (byte 472) checks the adult
  native box at a candidate feet position against loaded terrain, collidable
  entities and the world border.
  `eye_height(EntityRef) -> f64` (byte 480) reads the native pose/scale-dependent
  eye height for any entity (NaN for an invalid reference).
  Both SDK methods return `None` on an older host.
- `entity_vertical_collision(EntityRef) -> i32` (appended at byte 760) reads the
  native vertical movement collision flag (1 true, 0 false, -1 invalid entity).
  SDK `Entity::vertical_collision()` returns None on older hosts.
- `trace_motion(EntityRef, context, ProjectileFilter, *mut Pos, *mut u8, *mut i32) -> i32`
  (appended at byte 768) queries the entity's current motion against collider shapes
  and filtered entities, without moving it or invoking impacts. Returns 0 for a
  miss, 1 with block position and face (down, up, north, south, west, east), 2
  with entity ID, or -1 for invalid input. SDK `Entity::trace_motion` returns
  `Option<MotionHit>`; require `EntitiesExtension::MotionTrace` for this feature.
- `launch_from_vehicle(rider, vehicle, position, velocity, spin_ticks)` is appended
  at byte 888. It requires the exact live vehicle, a loaded launch cell within
  eight blocks, and a finite velocity up to sixteen blocks per tick. Native
  dismount cancellation is respected. On success the rider starts at the supplied
  position with synchronized motion; no ordinary landing offset is applied.
  Nonzero spin ticks request the native player riptide pose with zero base damage.
  Require `EntitiesExtension::VehicleLaunch` and call `Entity::launch_from_vehicle`.
- `EntitiesExtension::OnGroundSpawnPosition` requires
  `on_ground_spawn_position(WorldRef, Str, Pos) -> bool` (appended at byte 688).
  SDK `Entities::on_ground_spawn_position(world, kind, pos)` evaluates vanilla
  ON_GROUND placement for a vanilla entity registry ID, independently of the
  type's default spawn location. It checks the entity-specific floor, feet and
  head states (including fluids, signal sources, dangerous blocks and the
  prevent-mob-spawning-inside tag) and the world border. No entity is created,
  no chunks are loaded or generated, and missing positions or unknown IDs
  return false. It does not check light, difficulty, entity AABB clearance or
  the entity's natural-spawn rules. Older hosts return false; require the
  extension at startup when this behavior is necessary.
- `EntitiesExtension::GroundedArrowCleanup` requires
  `clean_grounded_arrows(WorldRef, u32) -> usize` (appended at byte 696).
  Discards loaded native arrows and tridents with disallowed pickup and ground
  time strictly greater than the supplied tick threshold. Returns the number
  removed; never loads chunks. The SDK returns None on older hosts.
- `EntitiesExtension::HurtCooldown` requires `on_hurt_cooldown(Reg, HurtCooldownFn) -> i32`
  (appended at byte 704). A mod may stage one global living-entity damage
  policy, including players. Its callback receives the world, target and
  native damage message ID (for example `inFire`), rather than the registry
  key. Returning true resets the hurt cooldown before the native cooldown
  check; it does not bypass invulnerability, shields or other damage rules.
- `EntitiesExtension::VillagerPoiRelease` requires `discard_villager(EntityRef, bool) -> bool` (byte 712). Discards a native villager and releases its home and meeting POIs, and its job site if requested. Failed removal leaves POIs untouched.
- `EntitiesExtension::BurningRaidBanner` requires `burning_raid_banner(EntityRef) -> bool` (byte 720), which checks a burning dropped item against the native raid captain banner including stack count and components. The entity flags also expose `ENTITY_AGGRESSIVE` (1024) for a mob with its native attacking flag set.
- `EntitiesExtension::Pickable` requires `is_pickable(EntityRef) -> bool`
  (appended at byte 728). SDK `Entity::is_pickable()` reports native hit
  selection eligibility (`can_hit`), including nonliving entities, and excludes
  spectators. It returns `None` on older hosts. It does not imply the entity
  is living, attackable, or physically collidable.
- `EntitiesExtension::WaterContact` requires `water_contact(EntityRef) -> i32`
  (byte 600). Bits 0, 1 and 2 report native body water contact, underwater
  including fluid-surface-aware eye immersion, and body lava contact respectively.
  Negative denotes an invalid reference; SDK returns an optional tuple.
- `EntitiesExtension::ItemDestroyed` requires `on_item_destroyed(Reg, ItemDestroyedFn) -> i32`
  (byte 456). Registers a synchronous observer of permanent dropped-stack loss, after
  the engine claims the stack. It receives the borrowed world, complete saved stack NBT
  including item identity and components, and the damage-type registry key or `despawn`.
  Pickup, merging, explicit discard and chunk unload do not invoke it.
- `EntitiesExtension::ItemLoss` requires `on_item_loss(Reg, ItemLossFn) -> i32`
  (byte 608). The read-only callback receives saved dropped-stack NBT and the damage
  registry key, `despawn` or `void`. Returning true vetoes the native damage or
  removal before it occurs. Pickup, merging, explicit discard and unloading are
  unaffected. This is not a replacement for durable ownership transactions.
- `EntitiesExtension::ItemExplosionImmunity` requires `on_item_explosion_immunity(Reg, ItemExplosionImmunityFn) -> i32`
  (byte 624). A read-only callback receives the borrowed world and complete saved
  dropped-stack NBT before an explosion affects that item entity. True skips both
  damage and knockback; false leaves normal explosion behavior. Any registered
  callback may veto, and a panic defaults to false. Mods can select individual
  stacks by their components; ordinary item damage and pickup are unaffected.
- `entity_horizontal_collision(EntityRef) -> i32` (byte 632) reads the native
  horizontal movement collision flag. `entity_in_wall(EntityRef) -> i32` (byte 640)
  reads the native suffocating wall overlap. Both return 1 for true, 0 for false,
  and -1 for unknown; the table size is 648 bytes. SDK `Entity::horizontal_collision()`
  and `Entity::in_wall()` return `None` on older hosts or unknown results.
- `Entity::attribute_value(id)` reads the computed living attribute, including
  modifiers. Invalid IDs and nonliving entities return `None`.
- `Entity::ticks_frozen()` and `Entity::set_ticks_frozen(ticks)` read and write
  the vanilla frozen counter, including values above the 140-tick full-freeze
  threshold, and update client metadata. Negative inputs are rejected.
- `Entities::spawn_projectile(world, kind, owner, target, position, velocity)`
  creates a supported vanilla projectile in a loaded chunk. A shulker bullet
  requires a loaded target; other projectile types ignore it. The return is
  the new entity ID. `Entity::projectile_owner()` returns the resolved owner
  ID or `None`.

- `Entity::can_freeze()` reads Pumpkin's existing vanilla freeze eligibility
  predicate, including entity type, mob overrides, spectator status and
  freeze-immune wearables. Require `EntitiesExtension::CanFreeze`; an older
  host returns `None`.
- `Entity::shulker_bullet_target()` returns the bullet's current loaded target
  ID, or `None` for other entities, missing targets or older hosts (ABI -1
  for absent targets). Require `EntitiesExtension::ShulkerBulletTarget`.

- `Entity::player_inventory_item(slot)` returns the namespaced ID of a
  nonempty stack; `Entity::player_inventory_stack(slot)` returns its Java
  named-root stack NBT. Slots 0–35 are the main inventory (0–8 hotbar),
  36–39 are armor (feet to head), and 40 is offhand. Both return None for
  empty or invalid slots, nonplayers and older hosts. Require
  `EntitiesExtension::PlayerInventory`. Each read is a snapshot of one slot.

- Require `EntitiesExtension::PlayerFlight` for fall-flying state and
  mod-controlled glide start/stop, a companion acceleration request (0 cancels,
  1–1200 ticks), and the server's selected hotbar slot (0–8), usable with the
  inventory ID and NBT queries above. A mod starting glide must renew it each
  tick and stop it when eligibility ends. This extension sets the
  `ENTITY_IN_WATER` and `ENTITY_ON_CLIMBABLE` flags from native movement contact.
  The companion applies the requested acceleration
  only while airborne and gliding. This extension also provides native
  translated-box collision testing, item cooldown readiness/start,
  held-item durability damage and attack-strength reset. Older hosts
  safely reject these calls.

`moddedmc:block_world` v1 appends `World::set_weather(mode, ticks)` and
`World::raycast(from, to, except)` after `can_see_sky`. Weather modes are
0 (clear), 1 (rain), and 2 (thunder), with positive durations in ticks.
Require `WorldExtension::WeatherControl` and `WorldExtension::Raycast`
respectively.
Raycast uses collider shapes without fluids and returns the first block
position and the nearest hittable entity before that block, excluding
the supplied optional entity ID. It rejects nonfinite/out-of-world endpoints
and rays longer than 256 blocks. A successful miss is `Some((None, None))`;
invalid input or a missing host field is `None`.
The engine treats unloaded blocks as air; the ray does not load chunks.

`moddedmc:block_world` v1 appends `weather_state(world, out)` and
`set_weather_state(world, state)` at byte offsets 304 and 312 on 64-bit hosts.
Both return bool. `WeatherState` is a 16-byte C struct: clear, rain and thunder
timers (i32 ticks), then raining, thundering and cycle-enabled flags (bool).
The setter changes the two timers independently, rejects negative durations,
and leaves the weather-cycle gamerule unchanged. Require
`WorldExtension::WeatherState` to use both fields; SDK calls are size-checked.

`moddedmc:block_world` v1 appends `raining_at(world, pos)` at byte offset 768
on 64-bit hosts. It returns 1 for native rain exposure, 0 for a dry cell and
-1 for unavailable terrain. The query uses the native sky, motion-blocking
heightmap and biome rain checks without loading a chunk. The SDK exposes it
as `World::raining_at` and `WorldExtension::RainExposure`.

`moddedmc:block_world` v1 appends `signal(world, position, direction) -> u8` and
`update_neighbors(world, position) -> bool` at byte offsets 320 and 328 on 64-bit hosts.
`signal` is vanilla `Level.getSignal`, with the direction in down, up, north, south, west, east
order; it gives 0 when unloaded. `update_neighbors` is vanilla
`Level.updateNeighborsAt(position, block)` with the block now at the position, for blocks whose
output changes without a state change; it returns false when unloaded. Require
`WorldExtension::Signal`.

Current Pumpkin does not expose damage-event causing/direct entities or
outgoing last-hurt history. These require engine changes before
they can be exposed accurately. `MobAi::last_hurt_by` remains available
and returns the victim's tick count at the last attributed hit.

`moddedmc:block_world` v1 appends `raw_brightness(world, pos, sky_darken)`.
It returns the greater of block light and sky light minus the supplied darkening,
or -1 outside loaded positions. This query never loads a chunk. Require
`WorldExtension::RawBrightness` and call `World::raw_brightness`.

The fixture in `tests/fixtures/abi-random-tick` and scenario
`tests/scenarios/abi-random-tick.txt` check disabled ticking, a callback that
replaces its sampled block, and raw light in both loaded and unloaded chunks.

Three appended `moddedmc:block_world` v1 operations support saved tools and block interactions.

- `can_transform_block(world, pos, face, stack)` probes the native transformer without mutating blocks; returns 1 for a match, 0 for no match, or -1 for unavailable/invalid input. `ready_for_shearing(entity)` reports the live mob's native shearability without shearing it.
- `apply_block_transformer(world, origin, direction, tool)` traces a one-block outline ray
  from the center of a loaded position, ignoring fluids. On a hit it applies the saved
  tool's block transformer, including its world effects. The caller owns the saved stack.
  Require `WorldExtension::BlockTransformer`.
- `redstone_conductor(world, pos)` queries the loaded state's redstone conduction.
  It returns 1 for a conductor, 0 otherwise, and -1 when unloaded.
  Require `WorldExtension::RedstoneConductor`.
- `block_drops_with_player_actor(world, pos, tool, out)` rolls block loot with the saved
  tool and an unspawned player-typed loot actor. It uses the same stack sink as
  `block_drops` and leaves the block and world unchanged.
  Require `WorldExtension::PlayerActorBlockDrops`.

The appended `InteractionExtension::HeldTracker` exposes the player's sneak
state through `UseItem::sneaking` and permits a borrowed held stack's mod data
and lodestone target to be updated together through `Stack::set_lodestone`.
A target of None clears the tracker. Immediate item-use writeback checks the
original inventory slot and stack before committing; this is not a rollback
mechanism for arbitrary callback side effects.

`WorldExtension::ChestObstruction` exposes `World::chest_blocked`, using the
host's vanilla chest obstruction logic, including sitting cats. Unloaded
positions return None.

`WorldExtension::ContentEntityTransaction` provides `World::entity_snapshot`
and `World::compare_entity` for loaded custom block entities. A snapshot
contains the exact block state, live incarnation and full saved NBT. A
compare-and-replace rejects mismatched state, incarnation or NBT, preserving
the entity type and position. A successful update changes the live fields and
pending chunk record together. Incarnations identify live objects only and
must never be persisted as durable container IDs. These operations neither
convert vanilla block entities nor provide cross-file crash atomicity.

The published block-world v1 prefix includes `write_with_neighbor_shapes`
at byte 216 on 64-bit targets. Chest obstruction, guarded entity operations
and game time follow it. Rebuild packages compiled with the alternate
workstream layout before using them on main. The two layouts report the same
table size.

The appended `World::set_door_open(pos, open)` operation runs the loaded
door's normal server behavior, including its other half, sound and game event.
Require `WorldExtension::DoorOpen` when the operation is needed.

 `EntitiesExtension::MobCollisionControl` adds `Entity::set_mob_collision_disabled`
at the end of entities v1 (offset 968 on this layout). It changes the native
movement collision flag for loaded vanilla and mod mobs. Players and other
entities are rejected; the caller owns resetting the flag after its mechanic.

### Create Display Link source providers

Create publishes the versioned `create:display_sources` service (v1) through
`moddedmc:services`. Add-ons register a source block ID, saved source ID, mode
integer, menu label, flags and a synchronous read callback during their own
registration callback. Multiple modes may share a source ID. The block and
source IDs must use the add-on's namespace.

The callback receives a borrowed world handle, source/display-link/target
positions, target width, available line count, target line, selected mode and
the source configuration as UTF-8 JSON. It emits zero-based UTF-8 text lines
through the sink. Create copies the lines before the callback returns and
clears unused rows for `MULTI_LINE` providers. `ALLOW_LABEL` enables the
Display Link's label editor. A single-line mode can request `NUMERIC_LAYOUT`
for numeric flaps or `PROGRESS_LAYOUT` for wide pixel flaps; without either
flag it uses the alphabet layout. These flags are mutually exclusive and
cannot be combined with `MULTI_LINE`. The context, world handle, source configuration
and sink are valid only during the callback; providers must never retain them.

### Create signal displays

`create:wireless_inputs` v1 exposes read-only moving-receiver observations.
Decode a complete `create:linked_controller` stack into an opaque, persistable
versioned binding blob, then query the six ordered forward, backward, left,
right, jump and sneak strengths at the actor's current block position. The
provider uses the same ordered item/dye keys, live transmitters, strict
256-block spherical range and active controller leases as its own network.
Each result is 0 through 15; missing providers or invalid input return failure.
The 24-byte C table is defined in `services::create_wireless_inputs`. The
wire format is version byte 1 followed by twelve records (little-endian u16
item ID length, little-endian i32 dye, UTF-8 item ID); zero length is empty.
The provider scans the network once per six-channel query and never calls the
consumer while holding its network locks.

`create:signal_displays` v1 registers an add-on's owned signal display block
and namespaced mode for Create train signals. The display link exposes normal
and distant target lines and calls the receiver with the borrowed world,
source/target positions, tick, aspect (the numeric `create_tracks::SignalAspect`),
direct-source flag, distant flag and override lifetime. Direct signals refresh
every 40 ticks with a 43-tick lifetime; relayed text uses the exact uppercase
signal state and a 103-tick lifetime. Unknown text is invalid. Receivers must
copy the observation synchronously and must not reenter Create during the
callback; they own expiry, fallback and rendering during their own tick.

### Create threshold observable providers

`create:threshold_observables` v1 exposes the released
`ThresholdSwitchObservable` scalar contract. Register one provider per owned
block ID with synchronous read and format callbacks. Each callback receives
the borrowed world, position, exact block state and live block entity
incarnation. The owner must validate that identity and may return false when
the target is unavailable. Read supplies signed integer minimum, current and
maximum values; the maximum must exceed the minimum. Create clamps the
current value to the range and samples observables before inventory or fluid
handlers, independent of the item filter. Fill Level normalizes the complete
range; the switch persists the released `CurrentMinAmount` NBT field.

Format receives a scalar value and emits plain UTF-8 text at sink key zero
(at most 128 bytes, no control characters). Create copies it synchronously
and uses it in the threshold interaction readout. Providers must not retain
the context, world, or sink, and must not unwind across the ABI.

### Blaze Burner hats

Create publishes `create:burner_hats` v1. A declaration pairs an add-on
block with the display models for active and smouldering burners. An optional
conductor tag allows the model to apply through one intervening block. The
stock keeper hat keeps priority beside a Stock Ticker. Create maintains the
display as burners, supported blocks and loaded chunks change.

An item display can restrict its visibility to a repeating interval by setting
`moddedmc:display_tick_window` in custom data to an NBT int array
`[period, start, end]`. The start is inclusive and the end exclusive. The clock
is shared by all displays in a client session and stops while paused. Invalid
intervals leave normal visibility unchanged.

Display-only add-ons can ship `assets/<namespace>/moddedmc/display_parts.json`
without registering a block or item in that namespace. Central Kitchen
references the chef hat models from the pinned 2.6.2b jar. Provide that jar
through `MODDEDMC_ASSET_JARS` or the local resource asset cache.

### Farmer's Delight heat providers

`farmersdelight:heat` v1 accepts a read-only state resolver during registration.
The resolver returns `-1` for an unrecognized state, `0` for a cold source, or
the positive number of cooking ticks applied per game tick. `1` is ordinary
heat. Farmer's Delight consults the resolver only for blocks
in its heat-source tag, either directly below cookware or below a conductor.
The registered callback is borrowed for the lifetime of the process.

### Farmer's Delight cutting board service

`farmersdelight:board` v1 accepts synchronous offers of complete saved item
stacks at a loaded cutting board. The provider checks active cutting recipes,
components and available capacity. Simulation returns the count that would
fit. Commit returns the count actually inserted after checking the current
block entity. The caller retains any remainder and owns the source inventory.
Declare a `farmersdelight` package dependency before requiring this service.

### Create mechanical arm deposit providers

`create:arm_deposit` v1 lets an add-on declare exact block states as
deposit-only Mechanical Arm interaction points. All declared states of one
block share its saved point identity. The synchronous handler receives a
borrowed world, target position, complete serialized input stack and simulation
flag. Simulation must be read-only. A successful commit returns the number of
items consumed and optionally a complete replacement stack for an emptied claw;
Create preserves the remaining input components when only part is consumed.
The handler owns the target-side transaction and must deliver any additional
container remainder itself. It must reject invalid state, stack or failed
commit and must not re-enter Create's locked world state. This v1 contract does
not promise crash-atomic transfer between the target and arm.

### Create mechanical arm bidirectional providers

`create:arm_deposit` v1 optionally appends `declare_transfer` at byte offset
16. It registers a block-state selector with the original deposit callback
and a take callback for cookware that synchronizes its own inventory. A take
with no expected stack simulates up to the requested count. A committed take
checks the expected item and components before changing the world, then
returns the exact taken stack through sink key zero. Existing deposit-only
and guarded `create:arm_io` providers continue to use their own callbacks.

`farmersdelight:cookware` v1 supplies synchronous offers to stoves, skillets
and the cooking pot container slot. Its take operation reads the pot serving
slot, simulates when the expected stack is empty and commits against the
current block entity otherwise. The upstream host owns access to the open
pot menu, so a committed offer or take updates its displayed inventory.

The appended `replace_portion` callback offers one whole pie or feast at a
matching block that has one portion left. On commit it restores the full
block and returns the old serving to the claw. The extraction callback can
take one serving from a pie or feast with more than one portion left.

`create:arm_io` v1 is a separate named service for exact state declarations
that support both insertion and extraction. Existing `create:arm_deposit`
declarations retain priority. Each add-on registers one pure callback pair;
Create lends the current state and complete saved entity NBT, plus the offered
stack for insertion. Insertion proposes a declared state of the same block and
complete replacement entity (sink key 0), optionally returning a single-item
container (key 1) only when the offer contains one item. A successful insertion
consumes exactly one item. Extraction returns the complete replacement entity
and the exact one-item output at the same sink keys. Neither callback may
mutate world or inventory during simulation or commit. Create validates the
proposal and entity identity, compares the expected extracted stack, and
commits against the captured entity snapshot before updating the arm. The
service does not guarantee crash atomicity between independently saved blocks.

### Create stationary direct output providers

`create:stationary_item_output` v1 accepts exact state selectors and pure
extraction callbacks with the same signature and sink keys as
`create:arm_io` extraction. No arm registration or kinetic RPM is required.
The owner calls the tracking function with the incarnation from its live
snapshot for output candidates, and removes candidates when no longer
eligible or unloaded. Create independently verifies the state and
incarnation before transferring.
Create validates the complete entity
replacement and one-item stack, simulates the route, reserves the source
snapshot and commits to the chosen destination. If the destination rejects
the transfer, Create attempts to restore the reserved snapshot. A pulling
belt funnel immediately above takes priority even when blocked; otherwise
the four horizontal direct-input neighbors are tried in north, east, south,
west order. No item is ejected into open air. Declared states support belt
funnels. Cross-block crash atomicity is not guaranteed.

### Create scroll value setting providers

`create:value_settings` v1 lets an owner register one scroll setting per block
ID, its released clipboard key (`Settings`, or `Speed` for signed RPM), a menu
label, and synchronous read/write callbacks. `Context` supplies the borrowed
world, position, exact state and live incarnation, hit face and coordinates,
and purpose (`EDIT` or `COPY`). `EDIT` is the provider's sided value-box hit
test; `COPY` reads the current setting for clipboard capture or paste without that hit
restriction. The reading contains the released row/value and integer range,
step and row count (one ordinary row or two signed motor rows).

Create opens a paginated value menu for wrench interactions accepted by the
provider and validates the player, reach, dimension, incarnation and original
reading again before dispatching a write. The owner must independently check
the supplied state/incarnation and expected reading and commit its own
released clamping, callbacks and state changes with the appropriate guarded
world operation. Callback pointers, contexts and output storage are borrowed
only for the synchronous call. Owners must not retain pointers or unwind.
Clipboard right-click capture writes the released `Row`/`Value` compound under
the registered key. Left-click paste uses the cancellable attack hook, reads
the target's live `COPY` preimage and dispatches the raw copied row/value to
the owning provider's write callback. Its `COPY` hit is the block center
(attack-start supplies a face only). The provider owns release clamping and
conversion; the editor's selection grid is not applied to copied values.
An attack on a registered setting with copied data is handled even if the key
is absent or the provider declines the write; unrelated or sneaking attacks
pass through. The clipboard stack is not consumed.

Version 2 of `create:value_settings` uses the same read/write callbacks and
publishes an independent table with a registration flags word and an
`open_empty` entry. `REQUIRE_WRENCH` (bit 0) restricts editor access to wrench
interactions; unknown flags are rejected. Version-1 external registrations
retain their wrench-only behavior. Owners that allow empty-hand editing
call the SDK's `open_empty` from their own block-use callback. It accepts
only non-sneaking main-hand empty-stack interactions, verifies the live
selected inventory slot, and uses the same sided provider read and guarded
editor session as wrench interaction. Clipboard operations do not depend
on the editor input policy.

moddedmc:archive_item_transfer v3 appends foreign_player_clear after the complete v2 prefix. The synchronous stack predicate returns true on conflict; false from the host means conflict or unavailable evidence. The scan covers live players in all dimensions and persisted offline player inventories and cursors, excluding the specified live entity ID (or -1 for none). Live images supersede disk snapshots. The predicate must not reenter the host. This is an admission check, not a global custody reservation or transaction fence.

### Sided fluid handlers (version 1)

`moddedmc:fluid_handlers` is a separate named C table with the usual size
header, followed by `query` and `transfer` (no existing ABI offsets change).
Require it with `services::fluid_handlers::require()`. The SDK exposes
`tanks(world, pos, face)`, `insert(world, pos, face, fluid, amount, simulate)`
and `extract` with the same arguments. The position is that of the endpoint,
and the face is its own face (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
Unloaded positions and invalid faces never load chunks or transfer fluid.

Query visits each accessible tank once with its fluid id, amount and capacity
in millibuckets. An empty id denotes an empty tank. False means no handler;
transfer returns the accepted amount, at most the requested amount, for the
specified fluid id. Simulation is read-only. No operation transfers between
two owners atomically; callers are responsible for their own source debit.

Vanilla water cauldrons use levels of 0, 333, 666 and 1000 mB; lava cauldrons
and water/lava source blocks transfer whole buckets. Flowing liquid blocks
accept a matching full bucket to form a source; they are not drainable.
An extracted source becomes air. Writes compare the loaded state before
changing it and notify neighbors. Air, powder snow and waterlogged blocks
are not fluid storage endpoints. Fluid components are outside this id-only
contract.

Mod providers publish a process-lifetime `services::fluid_handlers::Table`
via the existing `Services::publish` during registration under
`<package ID>:fluid_handlers` v1. The host uses the package that registered
the live target block. A provider must decline unsupported blocks and faces, respect simulation,
guard its storage writes and return only committed amounts. Callback arguments
and visitor contexts are borrowed synchronously; do not retain them, unwind,
or recursively call this service. Existing Create tank declarations describe
pipe-network storage only and are not automatically exposed through this
interface; a provider must publish the query/transfer callbacks.

The optional v1 ResourceTable appends query_resources after the ID-only Table prefix (offset 24, size 32 on 64-bit hosts). SDK FluidHandlers::resources returns exact accessible fluid IDs, component patches, amounts and capacities, using the item-fluid visitor encoding and validation. Vanilla sources report empty component patches; content providers opt in by publishing ResourceTable with the full size under their existing service name. A provider without the extension returns no exact resource query. The original query/transfer fields remain ID-only. Component-bearing changes require an exact saved-image provider plan and a journaled settlement, not the legacy live transfer callback.

`moddedmc:archive_item_transfer` v4 appends `compare_with_delay(world, player, edit, allow_finite_delay)` after the complete v3 prefix. Require it with `player_transactions::require_magnet_transfers()`. False preserves ordinary pickup-delay admission; true permits a finite positive delay for the dropped-item participant. The vanilla never-pickup sentinel (32767) is rejected in either case. The host checks the exact saved pickup delay under the entity checkpoint fence; UUID, stack preimage, conservation and journal semantics are unchanged. The caller decides when thrower-specific or mod-defined pickup restrictions prohibit collection.

`moddedmc:effects` v1 appends `absorb_experience_orb(orb, expected_value)` after `ignite_at`. Require it with `Effects::require_orb_absorption()`. The expected value must be positive and match `experience_orb_value` (including its spawn grace period). True means the native removal claim succeeded and the orb was discarded without awarding player XP; false means the value was not consumed. A stale, unloaded, already removed or competing pickup fails closed. Only credit the mod-side counter after a true result; this operation is not a crash-durable transaction with mod storage.

The appended orb snapshot and debit fields expose a guarded XP debit independent of player pickup grace. `experience_orb_snapshot` returns the live orb's value per unit, count and total remaining XP; `debit_experience_orb` compares the complete snapshot and consumes exactly the requested positive amount, up to that total. Full debit discards the entity; partial debit retains the exact remaining XP, including the value of untouched stacked units. If a partial stacked debit leaves both whole units and a fractional unit, the original orb retains the whole units and a second orb at the same position retains the fractional remainder. The older value/absorb pair continues to operate on the whole entity's total XP (returns zero when the total cannot fit in its u32 return type). A stale snapshot, invalid amount or removed entity returns false without consuming XP. Credit mod storage only after success; this is not a crash-durable transaction with mod storage.

`moddedmc:effects` v1 appends `custom_explosion_with_fire(source, position, power, destroy, fire, immune_states, immune_count, protected, protected_count)` at byte 328 (table size 336) on 64-bit hosts. It has the same resistance, source and damage exclusions as `custom_explosion`, and independently enables native explosion fire after block interaction. Require `Effects::require_custom_explosion_fire()`; the SDK returns None when the field is absent. The old operation retains its original fire-disabled behavior.

### Native loot result transforms

Each matching callback receives the canonical ID and complete stack list of the outer
named roll after nested tables, additive loot and normal stack splitting. Callbacks run
once per roll in committed registration order, with each callback seeing the result
accepted from the previous one. A pending vanilla chest stores only the final items when
unpacked, so reopening a saved, already unpacked chest does not roll or transform again.

The borrowed context exposes float and bounded integer draws from the same RNG used
for the roll. Draws advance the stream for following callbacks even if the callback
declines or its replacement is rejected. Borrowed context, stack bytes and sink are
synchronous and thread-local to the callback. The transform should use them to compute
a return value without reading or mutating the live container.

Return false (SDK `None`) to keep the current batch. Return true (SDK `Some`) to
replace it with complete saved stack NBT written to successive zero-based sink indices.
True with an empty list clears the batch. The host rejects the entire replacement if
an index, stack, component or count is invalid, or if the output exceeds 256 stacks,
`MAX_STACK_BYTES` per stack or 1 MiB of total NBT. Batches too large to pass into a
callback are left as rolled.

### Native block loot transforms

The appended `moddedmc:content` v1 field `on_native_block_loot` registers one
callback per mod during content registration. Require the field in
`Mod::start` using `Content::require_native_block_loot()`. The Rust SDK
passes a `NativeBlockDrop` with a borrowed world, position, exact original
state ID, optional full named-root block entity NBT (captured before
destruction), and the complete named-root rolled item stack NBT including
its item ID, count and persistent components.

The callback runs after the native loot table and its tool, enchantment,
explosion and other conditions, and after native block entity item
components have been collected, but before spawning or explosion-stack
merging or delivery by a wrench. It transforms rolled loot for vanilla blocks
and for modded blocks with block entities. Creative player breaks and empty
loot skip the callback.

Return `NativeBlockLootResult::Keep`, `Replace(bytes)` or `Discard`.
Raw C callbacks return 0 (keep), 1 (replace by sending one complete stack
through the sink with key 0), or 2 (discard). The host keeps the original
on invalid or missing replacement, including invalid count, excess stack
size or oversized NBT; input snapshots over the existing NBT limits bypass
the transform. Callbacks compose in mod registration order and subsequent
callbacks see the current replacement stack, with the original block
preimage unchanged. A discarded stack stops the chain.

All inputs are borrowed for the synchronous call. Do not reenter loot
generation, change the breaking block or retain borrowed handles. SDK
panics fall back to keeping the current stack.

## Block entity presentation (`moddedmc:block_entity_presentation` v1)

The standalone size-prefixed table exposes `publish(world, position,
max_distance, snapshot) -> bool` (offset 8, table size 16 on 64-bit hosts).
The mod supplies its viewing distance limit in blocks (1–128) and an UTF-8
JSON object of at most 4096 bytes containing only public visual fields. Empty
bytes clear the presentation. Unknown, unloaded or non-mod block entities and
invalid snapshots are rejected. The host copies the snapshot; no saved block
entity data is exposed automatically or modified.

The existing companion custom-payload transport sends version 1 JSON on
`moddedmc:block_entity_presentation`: `x`, `y`, `z`, `kind` (registered block
ID), and `snapshot` (object or null to clear). Only players holding the chunk
and within the supplied three-dimensional distance receive snapshot data.
Changes and newly eligible viewers receive the current snapshot; repeated
identical publishes do not resend it. A null snapshot clears presentation for
previous viewers still tracking the chunk when they leave range, the block
entity is removed or the mod clears it. Clients discard state on chunk or world
unload. Snapshots are transient; mods republish when their block entities load.
`require_variants()` requires the two appended calls. `publish_variants`
(offset 16) copies default and alternate JSON objects and a bounded audience
of up to 65,536 identity values. The synchronous, read-only resolver receives
a live tracking player and the mod's mode byte. The host sends one snapshot
per viewer, reselects after identity changes such as team membership, and
keeps the audience IDs on the server. `send_viewer` (offset 24, table size
32) sends transient JSON with the `transient` envelope flag to a single
same-world Java player within 16 blocks of the live block entity. Transient
packets have no replay or automatic clear. The persistent snapshot rules for
ordinary public callers are unchanged.

Client rendering is independent of this interface. The companion recognizes
the optional snapshot field `item_model`, a resource-pack item model ID
(for example `"example:station/tool"`). It displays that model centered
1.25 blocks above the block origin; omitting the field hides the item.

## Equipped block tooltips (`moddedmc:block_tooltips` v1)

The size-prefixed table exposes `register(reg, block, read) -> i32` and
`update(world, tick, head_item) -> bool` (offsets 8 and 16), and the appended
`update_worn(world, tick, head_item, wearers) -> bool` (offset 24, size 32 on
64-bit hosts). `wearers` holds concatenated 16-byte UUIDs of players wearing the
item outside the head slot, such as a Curios head slot; their frames carry
`"worn": true` so the companion skips its own head-slot check. The SDK falls
back to `update` on older hosts. Require it during mod startup with
`moddedmc_api::block_tooltips::require()`. Register each provider after
staging its block; an empty block ID registers the callback for all blocks
staged by that mod. Registrations are owner-scoped and committed only with
the mod's content. Duplicate or foreign registrations are rejected.

The callback receives a borrowed `Context` prefix (size 64 on 64-bit hosts):
world, block position, live state ID, block entity incarnation, viewer
sneaking state and canonical block entity NBT. Return false for no tooltip,
or emit one JSON object at sink key zero using `block_tooltips::emit`.
Do not mutate gameplay state, retain pointers or unwind across the callback.
Use `services::with_borrowed_world` for synchronous read-only queries;
copy data needed beyond the callback. The host rechecks the target's live
state and incarnation before sending.

Hosts supporting the hit extension append `abi::Vec3` at offset 64
(`HitContext`, size 88 on 64-bit hosts) and advertise the extended size.
`unsafe { block_tooltips::hit_location(context_ptr) }` reads the exact
world-space intersection of the already validated, loaded-only viewer ray,
or returns `None` on an original-size host. Pass the original raw callback
pointer; do not construct a pointer from a borrowed prefix or assume a
missing location is the block center. Existing callbacks and table offsets
are unchanged. The intersection is borrowed inspection data only; it does
not expose a player handle or grant permission to mutate the world.

The JSON schema is:

```json
{
  "icon": "example:inspection_item",
  "lines": [
    {"parts": [{"key": "example.tooltip.title", "fallback": "Machine", "color": 16777215}]},
    {"indent": 1, "parts": [{"number": 12.5, "color": 5636095}, {"text": " FE/t"}]}
  ]
}
```

The optional icon is an item model identifier (defaults to the equipped
item). Each of up to 32 rows has an optional indentation of 0–4 and up to
eight styled parts. A part selects exactly one of literal `text`,
translation `key` (optional `fallback` and up to eight string or numeric
`args`), or finite `number`. Optional RGB `color`, `bold`, and
`italic` apply to that part. Empty rows separate sections. The entire
provider JSON is limited to 8192 bytes. Client translations and number
formatting are applied at presentation time.

Create calls `update` once per world tick, outside machine locks, with
`create:goggles` as the required head item. Add-ons register their own
providers; they must not call the update themselves. Only the equipped,
live viewer receives the result for their actual loaded block outline
target, within interaction reach. The host samples every two ticks,
coalesces identical updates and refreshes the 16-tick client lease every
eight ticks. Invalid targets clear the previous frame. The client also
checks its local target, equipment, dimension and loaded chunk, and drops
leases on disconnect or expiry. This is ephemeral viewer-local
presentation, not a saved block entity or a broadcast.

## Text localization (`moddedmc:text_localization` v1)

The size-prefixed table exposes `resolve(component_json, sink) -> bool`
(offset 8, size 16 on 64-bit hosts). In Rust, require it during startup
with `text_localization::require()` and call `resolve(&str)` during
gameplay after mod resources have loaded. The return is owned UTF-8 plain
text; an empty valid component succeeds, while invalid input returns
`None`. The ABI emits exactly one value at sink key zero on success and
none on failure.

The resolver uses server English (`en_us`), including the vanilla language
table and shipped `assets/*/lang/en_us.json` from accepted native mods.
Mod keys take precedence over vanilla; among shipped files, the first
accepted asset root wins, with namespaces visited in sorted order.
Translations support sequential `%s`, one-based positional `%2$s`, repeated
arguments, `%%`, nested components, literal text and ordered `extra` children.
Missing keys use the explicit fallback or original key; malformed format
strings are displayed literally. Style and event metadata do not affect
the returned text and are never executed.

The input is limited to 16 KiB of JSON, 32 component levels, 1024 component
nodes, 64 KiB of UTF-8 output and 1 MiB of cumulative emitted text during
resolution. Oversized or malformed components and contextual content
(selectors, scores, NBT, keybinds and sprites) fail without partial output.
This interface performs no world reads, commands, network operations or
client-language negotiation. Consumer-specific display length constraints
remain with the mod.

## Train schedule conditions (`create:schedule_conditions` v1)

Add-ons depending on Create may require the size-prefixed service using
`services::create_schedule_conditions::require()` and register a unique
namespaced condition ID, display label, icon (vanilla item ID or custom item
model ID), default UTF-8 configuration, validator and evaluator during their
registration callback. The service rejects duplicate IDs and invalid defaults.
On 64-bit hosts the registration table is 16 bytes (callback at offset 8);
the borrowed evaluation context is 56 bytes (settings at 8, saved context at
24, energy pointer at 40, carriage count at 48).

Use `require_station()` for waits that depend on simulation at the docked
station. The 24-byte table advertises the context size at offset 16.
A 64-byte context appends station chunk activity at byte 56. Read it with
`station_ticking(context)`. A missing station, unavailable world or older
context returns `None`. Both active and inactive waits must keep waiting
in that case. The original energy callback can still read the 56-byte prefix.

The evaluator receives one stored-FE value per available carriage, sourced
from Create's authoritative captured storage controllers; member blocks,
interface aliases and render entities never contribute extra values. An
unavailable carriage is omitted. An invalid captured storage group fails
closed. Values are read synchronously from the current train, not an energy
transfer quote or an independent store. Callbacks must not mutate the train,
reenter Create, retain pointers or unwind across the C boundary.

Return `INVALID` (0), `WAITING` (1) or `READY` (2), optionally writing
replacement UTF-8 persistent context at sink key 0 and waiting status at
key 1. Strings are copied before the callback returns; duplicate/unknown
keys, invalid UTF-8 and oversized results reject the evaluation. Omitted
keys retain the previous values. Configuration and context are bounded to
1024 bytes each; status to 256 bytes. The stock companion schedule editor
supports a bounded text configuration (64 characters), or the registered
default when no text is supplied. The selected condition and configuration
survive reclaiming the schedule, and the running context/status and ready
latch survive restart. A completed condition is reset at the next scheduled
stop. A missing provider waits with an unavailable status.

The current station/mail schedule model supports one add-on wait condition
for its departures; the ordinary five-second delay remains unchanged when
no condition is configured. The add-on owns the comparison, units, status
format and any lazy evaluation semantics; Create owns the runner, UI and
carriage lifecycle.

## World points of interest (`moddedmc:world_points` v1)

`world_points::require()` provides two synchronous, read-only queries.
`points` accepts a vanilla POI identifier or `minecraft:beacon` and returns
matching positions in loaded terrain within a spherical radius up to 128 blocks.

For dynamic registered block states, the optional WORLD_POINTS extension exposes match_loaded_blocks. It reads only the current level's loaded section palettes, accepts exact logical state IDs, and returns actual (position, state) pairs inside the inclusive spherical radius. It does not create a POI, query unloaded storage, or acquire chunk tickets. Requests are bounded to radius 32, 64 input IDs and 4096 matches; exceeding a requested result cap refuses without returning a partial answer. Use require_loaded_block_matching to negotiate it; ordinary POIs and beacon beams remain available on older Hosts.
All occupancies are included. Beacon positions come from the loaded block entity
index because vanilla does not give beacons a POI type.

`beacon_beam` returns sections from bottom to top, each with a packed 24-bit RGB
color and height in blocks. An inactive or obstructed beacon returns an empty
list. An unavailable cell or a different block returns no result. Both queries
borrow the world and their result sinks only for the call.

## Private pack particles

The appended effects callback sends one pack-defined particle with a specified
velocity to a single player. The companion uses the same pack definitions as
broadcast particles. A flat particle profile may set `align_motion` to
orient its sprite's horizontal axis along the particle's motion.

## Loaded movement shapes

`moddedmc:loaded_volume` v3 keeps the v2 inspection prefix and appends
`block_collisions`. It returns absolute block shape boxes intersecting an
absolute bounding box, using the borrowed entity's native movement collision
context. Callers can exclude block registry keys, for example for a vehicle
that breaks through selected plants. Unavailable terrain, invalid bounds,
unknown exclusions or an entity in another world fail the whole query.
The query includes block shapes only. To resolve a multipart vehicle, reuse
the returned boxes across its parts and keep any vehicle-to-vehicle policy
in the caller.

## Movement and riding extensions

`require_journaled_follower_travel` adds exact live non-player root identities
to the player's guarded cross-dimension arrival. The host journals the player,
both copies of each moved tree and any supplied cost participants together.
A bounded list of up to `MAX_TRAVEL_FOLLOWERS` roots fits alongside one source
cell and two archives. The host rejects ridden roots, duplicate or changed
identities, and trees that include a player.

`MobsExtension::TravelRelationships` requires a complete read-only suffix for
the live leash holder, the tamable mob's ordered-to-sit flag and the native
controlling rider. In the SDK these are `Mobs::leash_holder`,
`Mobs::ordered_to_sit` and `Mobs::controlling_passenger`.

`MobAiExtension::NavigationQueries` appends `navigation_score` and
`navigation_reaches` to `moddedmc:mob_ai` v1. The score contains the native
mob's walk-target preference and the navigator's path malus for a loaded cell.
Use a reachability probe before committing a destination with `walk_to`.
The probe uses the same navigator and living body as `walk_to`, including
a controlled native mount. It leaves the current destination and path intact.
An unavailable mob or cell returns no result; a failed search returns false.
`Entity::navigation_state` reports the active navigator, including that mount.

`mobs::require_physics()` checks the appended `moddedmc:mob_lifecycle` v1
extension. A registered travel override receives native input at the ordinary
travel stage. Returning true completes that stage with mod-owned movement.
Native block contacts, pushing and subsequent lifecycle work still run.
Returning false allows the existing input substitution and carrier travel.
Passing `carrier_behavior::WATER_TRAVEL` (64) to `MobLifecycle::configure`
uses ordinary living water movement when that fallback reaches the water
step. This skips a fish or other carrier's specific water drag while keeping
gravity, collisions and the post-fluid hook. It leaves air, lava and complete
travel overrides alone. Older hosts reject the flag at registration.
Native pose, movement collision, yaw-relative acceleration and loaded block
slipperiness are available independently of the travel callback. The appended
`travel_state` query returns the native movement-control speed and jump flag
for registered mod mobs.

`Actors::require_seat_policies()` checks the appended
`moddedmc:native_entities` v1 extension. After configuring stable seats, pass
one `SeatPolicy` per seat or an empty slice to clear the rules. A policy can
limit rider classes even on forced mounts, rotate selected riders with the
vehicle, clamp their yaw, and search for a floor and a feasible rider pose at
the seat's horizontal position. If the floor search finds no position, the
host tries the configured exact seat dismount and then native dismount rules.
Policy is restored by the mod's load callback, alongside the seat geometry.

`moddedmc:native_entities` v1 appends `on_passenger_seats(reg, callback)`.
Register it after the actor kind. The host calls the read-only callback with
the borrowed world, actor and rider before a native mount or seat switch.
The callback returns a u64 mask of permitted stable seat indices. The host
also checks vacancy and the native seat class. Saved passenger restoration
uses the saved state.

`moddedmc:native_entities` v1 appends `enable_empty_hand_only(actor)`.
Require it with `Actors::require_empty_hand_prediction()` at startup and
call `Actor::enable_empty_hand_prediction()` for an opted-in actor on Loaded.
Only registered native interaction actors with a use callback qualify. The
companion predicts occupied-hand use as PASS for the exact tracked actor
identity, allowing ordinary input to try the other hand. Leases are scoped to
the current level and UUID and expire without refresh. Empty-hand prediction,
ordinary vanilla actors, and authoritative server transactions are unchanged.

`moddedmc:effects` v1 appends `teams_allow_collision(entity, target)`. It
uses the native scoreboard collision rules for the two borrowed entities.
The SDK returns `None` when the host lacks the appended field.

The appended block-world random extension (bytes 688 and 696) exposes
bounded Java-compatible integers and doubles in [0, 1) from a shared
world-seeded gameplay stream. Require WorldExtension::Random. Invalid bounds
or worlds return -1 for integers and NaN for doubles.

### Native biome selection and surface rules

`moddedmc:worldgen_biomes` v1 provides `register_selector`, `register_surface`
and `sample_climate`. Use `worldgen_biomes::require()` from `Mod::start` so
registrations are staged and frozen before world creation.

A selector applies to noise generators with a preset or explicit multi-noise
biome source. The registered list names possible results from the final biome
registry, including biome JSON in the mod's bundled datapack. Each callback
receives the world seed, dimension ID, quart position, six quantized climate
values, and the original biome. It returns a zero-based index into its declared
candidate list or `NO_BIOME_CANDIDATE`. Unknown candidates and out-of-range
indices fall through. Selectors run in ascending registration-ID order until
one returns a valid candidate. An empty dimension list matches all dimensions.
Candidate biomes also participate in structure eligibility and feature ordering.

The callback's borrowed sampler exposes up to eight additional climate samples
from the same router. Quart coordinates must be within ±7,500,000 horizontally
and ±512 vertically. The sampler is valid on that generation thread only for the
duration of the callback. Callbacks must be deterministic and may run concurrently.
The wrapped biome source is used for generated palettes, structure checks and
biome lookups.

Surface rules run during the normal noise surface pass on default terrain.
They receive the selected terrain biome, current position, original surface
result, dimension height and sea level, stone depths, fluid height and
preliminary surface. Bedrock chosen by the base rule is preserved. A callback
returns a resolved runtime state ID or `UNLOADED_STATE` for no override.
Invalid state IDs fall through. Empty dimension and biome filters match all.
The first valid rule in ascending registration-ID order wins. Surface rules
apply to fresh generation and use the engine's native block placement and
block-entity initialization.


### Spring filters (`moddedmc:worldgen_spring_filters` v1)

Call `worldgen_configured_features::require_spring_filters()` before worlds load.
During registration, `exclude` takes a namespaced fluid tag without a leading
`#` and the exact `requires_block_below` value. Any matching rule vetoes
generation of the spring before terrain reads, writes or fluid ticks. This
applies to named and inline features. Initial generation before server attachment
uses built-in fluid tags. Once attached, the host resolves merged tags and
refreshes the cache after datapack reloads.

### Native configured features (`moddedmc:worldgen_configured_features` v1)

| Interface | Operation | Contract |
| --- | --- | --- |
| `moddedmc:worldgen_configured_features` v1 | `register(reg, id, radius, tag, place)` | Startup-only registration of a configured feature type in the owning mod's namespace. Reference the registered ID in `data/<namespace>/worldgen/feature/*.json`. The vanilla placed-feature pipeline selects placement positions, applies biome and height filters, and supplies its random stream. The callback receives the origin, minimum Y, registration tag, and borrowed JSON configuration (up to 64 KiB). |
| `moddedmc:worldgen_configured_features` v1 appended | `register_placement_filter(reg, id, allowed)` | Register a fixed filter in the owning mod namespace before world load. Datapacks reference its ID as the placement modifier type. At its position in the modifier list, it either passes the position through or rejects it without reading randomness. The setting is applied at startup. |
| | `read`, `replace`, `replaceable`, `has_water`, `face_sturdy`, `ocean_floor_height` | Synchronous decoration-region queries. The registered horizontal radius (0–128 blocks) and the engine's available generation neighborhood bound all access. Writes compare the exact state, affect only chunks still being decorated, preserve vanilla block entities, and create default native block entities where needed. Ocean floor returns the exclusive generation heightmap entry. |
| | `fluid_at(region, pos, id, state)` | Return the exact namespaced fluid ID and its amount, source and falling flags for an available position within the placement radius. Waterlogged blocks retain their own block state under `read`. A dry block reports `minecraft:empty`, and unavailable positions return false. Require `ConfiguredFeatures::require_region_queries`. |
| | `block_solid(region, pos)` | Evaluate vanilla `BlockState.isSolid` at an available position. Returns 1 for solid, 0 for non-solid, and -1 for unavailable. Require `ConfiguredFeatures::require_region_queries`. |
| | `collision_full(region, pos)` | Read the native full collision cube flag, not legacy solidity or opacity. Returns 1 for a full cube, 0 for a smaller shape, and -1 outside the bounded available generation region. Require `ConfiguredFeatures::require_region_collision`. |
| | `next_int`, `next_float` | Consume the live placement random stream. Integer bounds must be positive and are exclusive. Floats are in [0, 1). Callbacks may run concurrently, so mod-side content state must be thread safe. SDK: `worldgen_configured_features::require()`. |

### Piece loot chests (`moddedmc:worldgen_piece_chests` v1)

At startup, `worldgen_piece_chests::require()?.register(reg, piece, local, loot_table)`
reserves one chest in a newly generated piece. The supported piece is
`minecraft:swamp_hut`. Use a namespaced loot table and a local `Pos` inside
the 7 x 7 x 9 footprint. Unsupported pieces, invalid coordinates and duplicate
positions fail registration. Choose a position that construction leaves clear.

The generator aligns the piece to the terrain, rotates the position with the
piece and places the chest before building the walls. Only the owning chunk
draws a loot seed. The normal chest code resolves the table on first access.
Existing chunks are unchanged.

### Structure terrain (`moddedmc:worldgen_structure_terrain` v1)

Call `Structures::require_terrain()` during startup. In a placement callback,
`sample` and `ocean_floor` read available generated terrain in the piece's
horizontal footprint, including neighboring columns. Missing terrain is
distinct from air. Height queries use `i32::MIN` when unavailable or unresolved.
An optional size-checked suffix (`Structures::require_terrain_solid()`) gives
`Piece::block_solid` the native material solidity check over the same footprint.
It returns `None` for unavailable terrain and is not a full-collision-cube or
placement-admission check. Existing structure mods keep their original prefix.

Before writing, use `floor` to reuse the resolved minimum Y, or `align_floor`
to set it once. The piece keeps its height and must fit the dimension. Subsequent
callbacks sharing the piece see the resolved bounds. The current callback's
copied context retains its original bounds. Writes remain chunk-local.

### Prepared structure floors (`moddedmc:worldgen_prepared_floors` v1)

Call `Structures::require_prepared_floors()` before registering an opt-in
structure. Its start may add a prepared piece with ordinary inclusive geometry,
a separate inclusive Y sampling band, a layout revision, and copied payload.
The band and piece must fit the dimension. A piece covers at most 512 X/Z
columns, at most three chunks per horizontal axis, and at most 131,072 block
samples per start. An over-budget or incomplete footprint is not filled with
air. Existing opt-outs continue to use their current placement path.

`FloorPlan` reads immutable post-Carvers states and pre-decoration ocean-floor
heights for its declared footprint. A piece may also require one named
chunk-local writer registered with `register_raw_terrain` in its own namespace.
The writer must be a RAW structure independent of other earlier decorations.
It runs on intersecting source chunks once with its normal structure seed;
its biome painting stays at the original RAW boundary. No writer is advanced
in chunks that no such reader needs. Its random stream
is seeded by the structure start and piece ordinal, not by target chunk order.
Return the chosen absolute floor Y or `None` to omit the whole piece. A resolved
piece reaches each placement callback already aligned, with the existing
chunk-local write clip. No extra Features stage or mutable radius is added.

A partial save retains the floor decision for its exact layout revision and
payload. If a required RAW writer already ran in a saved partial terrain chunk,
its completion and deferred biome work are resumed without rerunning it. Existing completed terrain without such a decision is not a source of
original terrain, and is not retroactively rebuilt. An opt-in footprint crossing
such a boundary without a compatible decision is skipped. Bump the layout
revision when changing the floor algorithm or payload interpretation.

### Native procedural structures (`moddedmc:worldgen_procedural_structures` v1)

Register a configured datapack structure ID before worlds load. The engine uses
the normal structure set, biome filter, generation step and locate pipeline.
The start callback receives the seed, candidate chunk coordinates, height
bounds, sea level and a registration tag. It can query quart-coordinate noise
biomes and the generation heightmap, consume the start's random stream, and
emit up to 2,048 pieces within eight chunks of the start.

Each piece has inclusive block bounds and up to 4 KiB of opaque payload copied
during discovery. The total payload limit is 256 KiB per start. The placement
callback can read and compare-and-replace states within the intersection of
the piece and the chunk under generation. It also receives the supplied
generation random stream. Callbacks are synchronous and may run concurrently.
The engine reconstructs procedural pieces from the seed and generator when
needed. SDK: `worldgen_procedural_structures::require()`.

Version 2 adds `replace_with_block_entity` and `next_i64` for the placement
callback. Call `Structures::require_block_entities()` at startup. Supply one
Java NBT compound with a named root (at most 64 KiB). The host checks the
expected state, rejects occupied or pending entities and derives the entity ID
and position from the replacement block and target cell. The signed 64-bit
draw uses the piece random stream, including for container loot seeds.

### Create ladders (`create:ladders` v1)

Tag add-on metal ladder blocks `create:metal_ladders`. Forward normal item use
on those blocks to `Ladders::use_block`. The add-on's placement callback reads
`assisted_state` for the target position and returns the selected state during
the synchronous placement call. Create handles the item debit, the saved
waterlogging state, and wrench use for all tagged ladders.

Registered ladder-shaped blocks in `moddedmc:floating_ladders` can be placed
and remain in the world without a backing block. They retain the standard
ladder collision plane and waterlogging.

### Create Potato Cannon add-on actions

An add-on can publish `<namespace>:potato_cannon_action/<action>` v1 for
the `on_block_hit.type` in a Potato Cannon projectile definition. The provider
plans a replacement ammunition stack and a separate projectile stack without
mutating inventory. Create commits ammunition with projectile spawn. On block
impact, the provider receives the borrowed world, block position, face, and
projectile NBT. A handled impact suppresses the ordinary recovery drop.

### Create tracks (`create:tracks` v1)

The Create add-on service registers one standard-gauge track's block, item and
track states in the caller's registrar. The material ID identifies track
segments in the saved graph. The provider owns placement, graph reconciliation
and persisted curves. The caller forwards its content events from the world
tick and the held track's use callback. All registrar, world, event and item-use
borrows end at the return of the synchronous call.

`register_without_collision` extends the v1 table for standard-gauge tracks
with empty collision geometry. The original `register` callback still supplies
Create's flat-track collision. Call `Tracks::require_without_collision` before
registering a material that needs the extended table.

The optional register_mixed_crossing entry registers the add-on carrier for
standard-gauge tracks that cross without connecting. It takes the block ID,
display name, graph material and resource location prefix for the piece models.
The block entity saves PrimaryMaterial and SecondaryMaterial in the upstream
axis order. Model locations are <prefix>/<material-path>/<track-shape>.
Call Tracks::require_mixed_crossing before registering.

The appended signal_aspect query borrows the world and a loaded signal position
and returns Create's last graph aspect (invalid or absent = 0, red = 1,
yellow = 2, green = 3). Call Tracks::require_signal_aspect to require it.
It does not rebuild the graph or depend on the signal light display.

`Tracks::require_seated_controls` requires the appended `submit_seated_controls`
entry. Call it from a loaded world's tick with the non-player rider's UUID and
six wireless strengths in forward, backward, left, right, jump/brake, horn
order (0–15). Create resolves the actual rider and captured carriage seat,
checks adjacent facing controls, rejects a controlling player or active
schedule, and translates inputs to its own manual train driver. The lease
expires after six ticks without renewal; a neutral input releases it without
ejecting the passenger. The host borrows both arrays only for the call. No
input lease is persisted across a restart.

The independent `create:train_relocation` v1 service exposes
`create_train_relocation::require()?.configure_railways(unlimited_creative)`.
Steam 'n' Rails registers its server policy once at startup to enable
nearby-station parking for ordinary trains. The boolean permits Creative
players to exceed the usual distance from the selected carriage. Survival
range and destination checks still apply. A second registration returns false.

The appended declare_liquid_fuel entry lets one add-on identify its mounted
fuel tank family, measure in mB, empty-fuel speed policy, and a synchronous
callback returning running ticks for one measure of a fluid. Create consumes
fuel in carriage order, reverses that order when driving backwards, and
persists remaining running ticks with the train.

The optional `set_bogey_pathfinding_gauges` and `declare_universal_material`
entries are appended after the portable-train entries. A registered bogey may
admit additional gauges for scheduled routing while retaining its own gauge;
the provider rejects unknown bits or masks omitting the bogey's own gauge.
A universal material admits every gauge, but scheduled routing still requires
at least one gauge common to all bogeys of the train. Both SDK methods return
`None` if the provider does not expose the appended entry, or `Some` with its result.

`declare_curve_parts(material, tie, left, right)` optionally supplies three
item model IDs for a previously registered track material. Create places the
released-style tie and individually transformed rail partials along each
Bezier interval using the full item display transform. Registration requires
that host extension; absent or duplicate materials are rejected. The displays
remain anchored at the primary endpoint and are removed with the curve.

`declare_portable_pump(item, models)` selects the articulated pump profile for
a registered portable train. The four model IDs are the first-person handle,
coupling rod, large cog and small cog. The three existing portable model IDs
provide the frame, wheel and normal handle geometry. The provider copies the
identifiers at registration; duplicate or invalid declarations are rejected.
The original portable-train declaration and table prefix are unchanged.

`declare_switch(block, placement_range)` registers an add-on block item for
straight-track targeting. Its block must expose `facing` and `locked` states.
The track provider saves the target and controls access to its junction legs.
`cycle_switch` applies the requested directional interaction or full cycle.
`switch_output` reports 0 for straight, 1 for left or 2 for right for use by
the registered block's comparator callback.

`enable_automatic_switch(block)` adds wrench-controlled manual and automatic
modes to a declared switch. An unlocked automatic switch exposes inactive exits
to train routing and acknowledges requests from traversing wheels on its update
interval. The selected mode persists with the target and exit.

`create:switch_views` v1 is a read-only presentation service. Its revision
changes with the railway graph, switch route state and signal placement/removal. `snapshot(world)`
copies the current dimension's switch positions, target positions, track
axes and directions, selected exit, available exit mask (straight/left/right
in bits 0/1/2), graph-location validity, and whether a signal point on the
same edge is within 0.75 blocks (sideways overlay) in one visit. Add-ons cache this
snapshot by revision and use their own loaded-block display lifecycle. The
provider retains no visitor pointers; visitors must not reenter Create.

`declare_coupler(block, strict)` registers an add-on two-target coupler. Its
block exposes `mode` and `powered` properties, and the track provider supplies
the wrench spacing setting. `coupler_output` reports the two occupied-target
bits plus the split or join operation bit. `inspect_coupler` also reports
target validity and mode restrictions, and emits each occupied target's train
name for the viewer's goggles.

`register_gauged` appends narrow and wide track registration. The callback
borrows the same material and model identifiers as `register`, then takes the
gauge (1 for narrow, 2 for wide, 3 for monorail) and a collision flag. Create keeps the gauge with
the registered material, applies the release's gauge-specific outline and curve
radius, and retains the material identifier in saved curves. Call
`Tracks::require_gauges` before using the appended entry.

`Tracks::add_bogey_sizes` pairs two already-registered bogeys of the same gauge.
Station assembly places the small bogey by default and switches the existing
block between sizes without spending another casing. Narrow and wide gauges
each accept one default pair. Monorail registers one fixed-size bogey by passing
an empty large ID. Call `Tracks::require_bogey_sizes` before use.

`MobAi::idle_ticks` at byte 336 (table size 344) reads a mob's native no-action
counter for random-stroll gating. The SDK returns `None` for a non-mob or an
older host.

`MobAiExtension::RuntimeNavigator` extends the table to 360 bytes with
`set_navigator` (344) and `navigation_waypoint` (352). The former replaces
only a registered mob's own native navigator and discards its old route;
call it on movement-mode transitions. The latter reads the current active
path waypoint and speed modifier without moving or replanning. Navigator
profiles 5 and 6 select a breaching water/lava swimmer and ground navigation
with zero water/lava malus respectively. Require the extension before using
those profiles with older hosts. The custom travel callback remains
responsible for its movement integration.

`MobAiExtension::AquaticControl` appends `set_aquatic_control` at byte 360
(table size 368). A positive movement multiplier selects the aquatic
controller with the requested yaw limit and optional lava buoyancy. Zero
restores ordinary ground control. Use it on movement-mode transitions
alongside the matching native navigator.

`MobAi::request_jump` at byte 368 (size 376) requests a jump from the native
jump controller. `prepare_pack_animal` at byte 376 (size 384) initializes a
fresh adult unowned horse, mule, or llama and leashes it to a nearby live
entity. Horses receive a saddle; chested pack animals receive up to fifteen
borrowed stack NBT entries, with llama strength set to five. The SDK exposes
size-checked availability checks for both entries.

`MobAiExtension::FlightAndClimbing` extends the table to 408 bytes:
`set_flight_control` (384) selects either native vanilla flying control
(turn limit and hover flag), or direct body-size-aware acceleration control
(finite multiplier in 0 through 8, optionally facing the combat target).
`move_control_has_wanted` (392) reports whether a native controller has a
destination, with -1 for an unavailable actor. `set_climbing` (400) adds
a transient climbable state to a registered mob, without replacing ordinary
climbable blocks. Clear it when attachment ends. The lifecycle suppression
flag `ROOSTING` (16) disables the bat carrier's native roosting and flight
tick without disabling the logical mob's own movement controller.

`WorldExtension::NoiseColumnTop` appends `World::noise_column_top` at byte 800.
It predicts the first Y above the highest matching native block in a noise
column without loading terrain. The SDK returns `None` when the generator is
flat or custom, or the column lacks the requested block. The generation seed
is available through `WorldExtension::GenerationSeed` at byte 808.

`WorldExtension::LocalSnow` appends `World::snowing_at` at byte 832. It checks
native precipitation exposure and position-dependent biome temperature in a
loaded cell. It returns `None` for an older host or an unloaded cell.

`WorldExtension::EntityTicking` adds `World::entity_ticking(pos)` at byte 848.
It checks the same loaded and active chunk sets used for entity simulation
without creating a ticket. An inactive or unloaded chunk returns `Some(false)`.
An older host returns `None`.

`WorldExtension::RingBell` appends `World::ring_bell` at byte 840. It invokes
the native bell activation on a loaded cell matching the supplied state, with
a horizontal vanilla direction (2 north, 3 south, 4 west, 5 east). The native
bell owns its sound, block event and cancellation. An older host, stale state,
non-bell cell or invalid direction is rejected.

`Equipment::powder_snow_boot_marker` at byte 288 registers a custom-data key
before worlds load. A true byte at that key on a living entity's feet equipment
provides native powder-snow footing, lift from inside the block and resets
freezing from contact. Already saved stacks with the key keep working.

`Equipment::on_player_equipment_admission` at byte 296 registers a pure
additional armor admission predicate for an owned item or block item. It
receives the server's profile name and UUID (or no profile for a non-player),
exact canonical stack NBT and the native equipment slot index. It may deny
an equip without changing vanilla component/slot checks or ordinary storage.
Pickup, shift-click, swap, drag, creative equipment writes, right-click
equip, dispenser admission and equipped item transactions share the predicate. A denied predicted equip
is corrected from the server inventory; the callback must not mutate inventory
or perform I/O.

### Named projectiles (`moddedmc:named_projectiles` v1)

The pre-world interface `moddedmc:named_projectiles` v1 registers server-side
projectile factories backed by the calling mod's existing native actor
callback. Require it with `projectile_world::require_named()`; register
each namespaced ID after registering the actor kind. IDs must be unique
and may not use the vanilla namespace. Width and height are finite values
in 0.001–16 blocks. Failed mod registrations do not publish staged types.

`NamedProjectiles::spawn` takes the registered ID, world, non-nil UUID,
position and bounded mod-owned payload. An empty payload invokes the
registered `ProjectileFactory::default_payload` callback; an explicit
payload preserves launch-specific state. Both paths require a loaded
chunk and use the registered geometry. The actor's owner, payload and
named ID are persisted through the ordinary native actor save path.
`/summon <id> [pos]` and `/execute summon <id>` use the ownerless factory
default. Positive and inverted `@e[type=<id>]` predicates resolve the logical
type, including after a restart. A named projectile is excluded from the
vanilla interaction type predicate.

Version 2 appends `on_summon(reg, id, callback)` at byte 24. Register it once
for a type staged by the same mod, or use `require_named_commands()` and
`NamedProjectileCommands::register` to install both factories at once.
An explicit `/summon <id> <pos> {nbt}` supplies a bounded canonical NBT compound,
the resolved command position and validated base motion to
`ProjectileFactory::summon_payload`. SDK helpers read root numbers and UUIDs
during the callback. The mod interprets its release-specific tags and returns
the full actor payload. A rejection prevents spawning. The server applies
public carrier fields such as tags, name, rotation and UUID, while preserving
the registered shape, host-owned data and the command position. For a v1
factory only the public carrier fields are applied.

Named projectiles publish their logical ID and the `flight` pose to tracking
companions through `moddedmc:mob_presentation`. The companion looks for
`assets/<namespace>/moddedmc/mob_models/<type-path>.json` and renders the
pack-provided model on the interaction carrier. A version-two mod may call
`set_presentation(projectile, variant, fallback_id)` (byte 32) to select a
texture variant and link one live vanilla block-display fallback. The client
hides that display only when both entity identities match and the projectile
model is available. Server collision and persistence use the underlying actor.
The v2 table is 40 bytes on 64-bit targets.

The pre-world interface `moddedmc:block_physics` v1 appends
`set_landing_damage_multiplier(reg, block_id, multiplier)` at byte 16 (table
size 24). Register once on a block staged by the calling mod; all its states
share the override. Finite nonnegative multipliers are accepted: 0 prevents
fall damage, 0.5 halves damage before native rounding, and 1 uses normal
damage. The engine applies the multiplier to the distance above the entity's
safe-fall threshold, with its ordinary damage attributes and protections.
This replaces the inherited template's landing distance reduction for that
block only; unregistered blocks and bounce behavior are unchanged. Require
`block_physics::require()?.require_landing_damage_multiplier()?` at startup
before using the extension.

| Interface extension | Function | Contract |
| --- | --- | --- |
| `moddedmc:block_physics` v1, byte 24 (size 32) | `set_state_predicates(reg, exact_state, piston, opacity, mask, values)` | Piston: 0 normal, 1 destroy, 2 block, 3 ignore, 4 push-only; opacity: 0–15. 255 inherits either. Mask bits 0–3 select solid, redstone conductor, solid render and can occlude; values must be a subset of mask. Register once per staged exact state. Omitted values inherit the physical template. SDK: `block_physics::require()?.require_state_predicates()?` and `set_state_predicates`. Face and center support are independently set through `block_placement::set_face_support`. |
| `moddedmc:block_physics` v1, byte 32 (size 40) | `set_connection_overrides(reg, exact_state, pane_mask, pane_values, wall_mask, wall_values)` | Independently override pane/iron bar and wall attachment on each horizontal face of a staged exact state. Bits 0-3 denote north, south, west, east of the target block. A selected bit forces its corresponding value (0 denies, 1 allows); unselected bits retain normal tag and face-sturdiness rules. Values must be subsets of their masks; register once per state. Does not alter sturdy faces, collision, or other gameplay. SDK: `block_physics::require()?.require_connection_overrides()?` and `set_connection_overrides`. |
| `moddedmc:block_physics` v1, byte 40 (size 48) | `set_sound_profile(reg, block, break, step, place, hit, fall, volume, pitch)` | Set five independent vanilla sound event identifiers (optionally prefixed with `minecraft:`) for all states of a staged custom block, once per block. Volume and pitch must be finite and nonnegative. Overrides the sound template without changing other physical properties. SDK: `block_physics::require()?.require_sound_profile()?` and `set_sound_profile` with `SoundProfile`. |
| `moddedmc:block_physics` v1, byte 48 (size 56) | `set_falling(reg, block)` | Enable vanilla falling behavior on a staged custom block. Placement and neighbor updates schedule the normal persistent block tick, and the engine moves the exact state using a native falling block entity. SDK: `BlockPhysics::require_falling()` and `set_falling`. |

| `moddedmc:block_physics` v1, byte 56 (size 64) | `on_step(reg, block, callback)` | Attach to a staged custom block. Receives a borrowed world, exact state, position, and entity along with the engine's careful-step check. Runs from the native supporting-block step event. SDK: `BlockPhysics::require_step()` and `on_step`. |
| `moddedmc:block_physics` v1, byte 64 (size 72) | `set_mining_experience(reg, block, min, max)` | Stage an inclusive experience range once on a registered block. Both bounds are nonnegative 16-bit values and the minimum must not exceed the maximum. The native block drop path applies its normal eligibility, Silk Touch and block experience event rules. SDK: `BlockPhysics::require_mining_experience()` and `set_mining_experience`. |
| `moddedmc:block_physics` v1, byte 80 (size 88) | `on_piston_block_entity_policy(reg, callback)` | Register one synchronous callback per mod. The callback receives the exact logical state ID. Return true to permit the block entity to move after native piston checks. Any registered policy may opt in. The engine carries server-side data through animation and save/reload. SDK: `block_physics::require()?.require_piston_block_entity_policy()?` and `on_piston_block_entity_policy`. |
| `moddedmc:block_physics` v1, byte 88 (size 96) | `on_piston_connection_policy(reg, callback)` | Register one synchronous policy per mod. The callback receives exact logical state IDs for a moving block and its neighbor plus the face from the first to the second (down/up/north/south/west/east = 0-5). Return 0 for native behavior, 1 to connect or 2 to deny the connection. Denial takes precedence when multiple mods register. All resulting blocks use native piston movement checks and the push limit. SDK: `BlockPhysics::require_piston_connection_policy()` and `on_piston_connection_policy`. |
| `moddedmc:block_physics` v1, byte 96 (size 104) | `set_falling_with_entity(reg, block, enabled, callback)` | Register one landing decision for a staged content block with a block entity. Enabled blocks schedule native support checks. Takeoff journals removal of the exact loaded cell and publication of a native falling actor carrying the complete entity NBT. `Landing::commit` consumes that actor and places the exact block state and relocated NBT into an unchanged destination cell. An optional caller-owned, already-persisted saved-data preimage is compared and replaced in the same decision. A rejected commit leaves the actor available to retry. A fall that cannot place its block produces no item. Disabling takeoff still lets existing actors land. SDK: `BlockPhysics::require_falling_with_entity()` and `set_falling_with_entity`. |

For furnace fuel, use the native `minecraft:cooking_fuel` default component
with its integer `burn_time` (ticks). Supply it through
`items::require_defaults()` for standalone items or
`items::require_block_defaults()` for block items; see Item defaults below.
Do not use a combustible visual carrier to approximate the burn duration.

The pre-world interface `moddedmc:compostability` v1 starts with its byte size
and exposes `register(Reg, Str, f32) -> i32`. Register a custom item or block
item after adding its definition in the same registration transaction. The
chance must be finite and between zero and one inclusive; repeated definitions
are rejected. The native composter uses this probability for both player and
hopper input, including vanilla's guaranteed first layer. This is a
server-side value, not a vanilla wire component, so probabilities such as
0.9 remain exact. Other items retain their vanilla component behavior.
Require it via `items::require_compostability()`.

The pre-world `moddedmc:vanilla_item_overrides` v1 table has size (byte 0),
`compost(Reg, Str, f32) -> i32` (8), `fuel(Reg, Str, u16) -> i32` (16),
and `remainder(Reg, Str, Str) -> i32` (24). Require it in startup with
`items::require_vanilla_overrides()`. During registration, pass a canonical
`minecraft:` item ID other than air. Compost probabilities must be finite and
within [0, 1]; fuel is normal furnace ticks (zero disables fuel, blast furnaces
and smokers use half the duration). Remainder accepts a vanilla item ID or an
empty string to explicitly suppress all crafting remainders (SDK: `None`).
Unspecified properties retain vanilla behavior. Overrides apply to native
player and automated operations and host queries, not wire components.
Any mod may opt in; the last successful registration in host registration
order wins independently for each item/property, including repeated calls
within one mod. Failed registration transactions publish no overrides.
Overrides are process-local and rebuilt on restart from enabled mods.

The pre-world interface `moddedmc:wandering_trades` v1 starts with its byte
size and exposes `register(Reg, *const WanderingTradeDefinition) -> i32`.
Use `wandering_trades::require()` and register after defining any custom items
used in the trade. Cost and result item IDs and nonzero counts, max uses,
experience, and a finite nonnegative price multiplier describe one fixed
offer; pool 0 adds to common trades and pool 1 adds to uncommon trades.
Offers join the native pool (including datapack replacements) before its
normal random sampling; they do not add extra guaranteed offers or replace
vanilla offers. Counts must fit the respective item stack limits; offers
whose items or counts cannot resolve when a trader generates offers are
omitted. Existing saved offers are unaffected. Both interfaces commit only
after successful mod registration.

| Interface | Operation | Contract |
| --- | --- | --- |
| `moddedmc:villager_trades` v1 | `register(Reg, *const VillagerTradeDefinition) -> i32` | Pre-world registration; table size 16 bytes, register at byte 8 on 64-bit hosts. Add a fixed trade to a vanilla profession's level 1–5 pool. Cost and result are registered item IDs (custom items must be defined first), with nonzero counts, positive max uses, nonnegative XP and finite nonnegative price multiplier. Entries are sampled without replacement by native offer generation, including datapack pools; the number of selected offers is unchanged. Identical entries are deduplicated. Unresolvable items or counts exceeding stack limits are skipped. Native demand, pricing, restock and saved offers remain intact. Require via `villager_trades::require()`. Registration commits only on success. |

The appended `moddedmc:block_world` v1 field `is_thundering(world)` reads the
world's thunder state. Require `WorldExtension::Weather` before using it.
`dimension_id(world)` returns the loaded world's static dimension identifier.
Require `WorldExtension::DimensionId` before using it.

#Version 3 accepts physical actors through `NamedActors::register_physical`.
The factory uses the same default and command NBT callbacks and the physical
body supplied at registration. `NamedActors::assign` adds a registered
identity to a legacy actor or to an actor published through an existing
transaction. Assignment checks the registered owner and physics class and
persists the identity for type selectors. Clients keep the native carrier
protocol.

## Automated block-item placement

`moddedmc:block_world` v1 appends `place_block_item` at byte 648 (64-bit
prefix size 656). Require `WorldExtension::PlaceBlockItem` at startup.
The Rust entry point is
`World::place_block_item(pos, face, hit, yaw, pitch, stack)`.
Supply exactly one item as named-root saved ItemStack NBT, including its
components. The face is the vanilla clicked face (down, up, north, south,
west, east), the hit is relative to the target cell in [0, 1], and angles
are in degrees. The target must be loaded and inside the build limit and
world border. It never redirects placement to a neighboring cell.

The engine uses a temporary survival actor that is not admitted to the
world's player roster, does not watch chunks, and has no connected client.
Native block selection, replacement, survival, obstruction, component
application, block placement hooks and neighbor updates still apply.
Non-block items, fluid buckets and fireworks are not accepted by this
operation; their native use strategies are separate. There is no player
advancement or source-inventory decrement.

The return value authorizes settlement of one item from a source the caller
has already reserved. A rejected operation must release the reservation.
This API is not a durable cross-storage/world transaction: a mod must not
perform an unreserved placement followed by a fallible extraction, and must
not claim crash-atomic settlement without a shared durable transaction.

For a source inventory stored in one to eight registered content block
entities, `WorldExtension::JournaledBlockItemPlacement` adds
`place_block_item_journaled` at byte 656 (prefix size 664). Pass exact
`multi_entity_cas::Participant` preimages and replacements accounting for
one item; do not debit separately. Native placement checks select the
destination state before the shared journal commits source and destination.
An unsupported operation, stale source, unchanged debit or occupied target
returns false without a debit. A committed but incomplete transfer requires
restart recovery. This initial journaled path deliberately admits only an
empty destination and vanilla blocks without registered placement behaviour
or block entities. Other placements remain live-only; do not route them
through this restricted transaction or silently fall back to an unjournaled
placement for a durable inventory.

`WorldExtension::JournaledBlockItemPlacementPlan` adds
`place_block_item_plan_journaled` at byte 664 (prefix size 672). Its arguments
are identical to the original journaled entry. Native placement selects
the complete destination plan before settlement. Replaceable passive vanilla
cells, both halves of vanilla doors, and fresh barrels or shulker boxes with
item-supplied block-entity data and components are supported. Each destination
has its exact state preimage and complete saved postimage in the same transfer
journal as the source edits. All destination cells must be loaded, distinct
from each other and from source participants. No arbitrary placement hook is
run after the decision. Unsupported behaviours, custom placement callbacks,
existing vanilla inventories, protected cells and stale preimages reject
without consuming anything. The original single-cell entry remains unchanged.
Crash recovery applies the recorded state and canonical entity images rather
than repeating placement hooks or debiting a second item. Live notifications
are issued only after the complete plan is installed. Do not fall back to the
non-journaled entry when a plan is rejected.

`WorldExtension::DimensionMinimumY` adds `min_y(world)` at byte 672
(table size 680). It returns the dimension's minimum build Y, including
custom dimensions, or `i32::MIN` for an invalid world handle.

The appended `moddedmc:block_world` v1 fields `in_biome(world, pos, biomes)`,
`surface_height(world, x, z, heightmap)` and `can_see_sky(world, pos)` answer
spawn placement questions: whether the loaded biome is a biome id or `#tag`
(1, 0, or -1 when unloaded), vanilla `Level.getHeight` for a `heightmap` type
(`i32::MIN` when unloaded or unknown), and vanilla `Level.canSeeSky`. Require
`WorldExtension::Surface` before using them.

## Mob storage (`moddedmc:mob_storage` v1 and v2)

`save(entity, out)` writes a live registered mob's or vanilla villager's named-root NBT with its
UUID and mod data, excluding passengers. Vanilla villagers that are sleeping,
riding, or carrying passengers are rejected. It never removes the entity.
`restore(world, kind, nbt, at)` restores that registered carrier or vanilla villager and UUID at an
unoccupied, loaded position and clears movement and fall distance. A live or
dormant duplicate UUID in any dimension, an incomplete entity-region UUID
index, invalid data, or rejected spawn returns -1. The engine reconstructs
the dormant UUID index from entity regions on startup and reserves identities
during asynchronous chunk unloads. This guard is not a cross-file crash
transaction for removing or giving a capsule. The SDK exposes
the calls through `mobs::require_storage()`. The saved data is limited to 64 KiB.

The v1 table also appends `lookup(world, uuid, out_chunk, out_dimension)`.
`mobs::require_lookup()` returns a live or dormant location (save-relative
dimension folder and signed chunk coordinates), absent, or unknown. An
incomplete index, in-flight entity checkpoint, or duplicate UUID returns unknown.
Duplicates remain ambiguous within a single saved chunk, including nested
passengers. A dormant location identifies the chunk storing the root record.
No chunk is loaded or activated. The result is a point-in-time observation.

The appended `clone_snapshot(kind, nbt, original_uuid, out_uuid, out)` is
available through `mobs::require_clone()`. It validates the saved carrier
and UUID and copies the snapshot with a fresh UUID, leaving the original
unchanged. It never spawns or reserves an entity. Callers must keep the new
UUID distinct from their own archived entities. Native living kind IDs can also
be cloned from snapshots held by a v2 consumer.

`mobs::require_durable_storage()` negotiates v2. `storable_hostile` reports
whether a living root can be stored and whether it is hostile. Mods apply their
ownership, type and capture policy. `restore_archive` compares a persisted
archive and queues the saved UUID at the supplied loaded, clear position and
yaw in the same journal decision. A pending publication owns the entity after
commit and recovers before it can become visible again. Failure before the
decision leaves the archive unchanged. Native spawn event handlers that could
veto publication make the operation unavailable.

`moddedmc:interaction` v1 appends `on_use_item(reg, callback)`
(`InteractionExtension::ItemUse`). One callback per mod receives the held
content item, world and player, and the look angles for the action. It edits
the borrowed hand stack through the existing stack calls. Success or consume
writes the hand back. Pass and fail leave that slot alone.

`moddedmc:entities.damage` (`EntitiesExtension::Damage`) adds `Entity::hurt`.
It resolves a registered damage type, including types defined in mod datapacks,
and applies damage without an attacker through the normal entity damage path.
The return value reports whether the hit took effect.

`moddedmc:entities.player` (`EntitiesExtension::Player`) exposes a borrowed
player handle for a player entity, so item and entity callbacks can use the
SDK's dialog and other player methods. The handle shares the entity callback's
lifetime. A player callback can also borrow the player's current world and entity
through `Player::with_entity_context`.

`moddedmc:interaction.player_placed` (`InteractionExtension::PlayerPlaced`)
notifies a mod after a player successfully places one of its registered blocks.
The callback borrows the world and player and receives the placed state and
position. The block entity has been initialized when the callback runs.
Commands and world generation use their own placement paths.

`moddedmc:interaction.block_item_placed` (`InteractionExtension::BlockItemPlaced`)
registers one `on_block_item_placed` callback per mod for successful Java player
placement of its content block items. It supplies the world, player, final
position and state, the placing hand, original stack NBT (before consumption),
and the mutable remaining stack after the survival decrement (unchanged count
in creative). Edit the supplied stack rather than the inventory slot; it is
written back to the placing hand after the callback. Failed or denied placements
do not call it. A consumed last item has count zero; use the original NBT to
restore placed block entity data in that case. All borrows are callback-scoped.

## Controlled arrow recovery (`moddedmc:arrow_recovery` v1)

Require the interface with `arrow_recovery::require()`.
`step_recoverable_arrow` sweeps a leased vanilla arrow against loaded
collision shapes and filtered living entities. The mod supplies the
ammunition it has debited as an exact one-item saved stack. Empty bytes
select a plain arrow. The spectral arrow carrier accepts spectral ammunition.
The ordinary carrier accepts plain and tipped arrows.

A real block contact can embed the arrow and return it to native simulation
with survival pickup enabled. Border and entity contacts leave it controlled.
The mod stops driving or discarding an arrow after an embedded result.

The optional typed operations spawn a leased native arrow from the exact
ammunition and firing weapon and apply its post-hit effects after the mod
accepts damage. The damage entry at byte 32 (table size 40 on x64) computes
native enchantment damage from the retained weapon before contact multipliers.
Use the SDK's `arrow_recovery::require_typed()` and
`arrow_recovery::require_damage()` to check availability.

The impact entry at byte 40 (table size 48 on x64) applies attributed native
arrow damage to a living target. Optional ignition occurs before damage; a
rejected hit restores the target's previous fire timer. Use
`arrow_recovery::require_impact()` before calling it.

## Arrow ammunition (`moddedmc:arrow_ammo` v1)

`bind(reg, item, velocity_multiplier, water_inertia, after_hurt)` makes an item
staged by this mod with the `minecraft:arrow` carrier usable in bows and
crossbows. The velocity multiplier is finite and positive. Water inertia is
between 0 and 1. A successful hit against a living entity invokes
`after_hurt(item, target)` synchronously after normal arrow damage and effects.
The item id and target reference live for the call. The SDK requires
`moddedmc:entities` for a usable target reference and uses one callback per mod
for its bound arrows. The projectile saves its ammunition stack and pickup
rules with the chunk. Include the bound item in the `moddedmc:dispensable_arrows`
item tag to use it in dispensers with native arrow pickup.

The appended `bind_post_hit(reg, item, callback)` field adds contextual effects
after the existing successful-hit callback. The callback receives the target,
the arrow's unscaled base damage and the target's native underwater breathing
ability. The host applies the returned active blocking item wear to players
and any positive finite bonus as ordinary arrow damage with the actual
projectile and its owner, retaining vanilla invulnerability handling.

## Worn and held equipment (`moddedmc:equipment` v1)

The hook calls stage a hook for an item this mod registered. Each item takes at
most one hook of each kind. The SDK passes one handler per mod for each kind,
and the handler receives the item id. Require the table with
`equipment::require()` in `Mod::start`.

- `on_worn_hurt(reg, item, callback)`: before a player wearing `item` in a head,
  chest, legs or feet slot takes damage. The callback borrows the world and
  player, the four armor item ids in head, chest, legs, feet order
  (`minecraft:air` when a slot is empty), the damage type id, the amount and the
  player's fall distance. It returns the damage to take. A negative value
  cancels the hit. A player wearing several hooked items gets each distinct
  item's hook in that slot order, each with the amount the last one returned.
- `on_weapon_hit(reg, item, callback)`: during a direct melee hit by a player
  holding `item` in the main hand, after the `moddedmc:interaction` melee
  modifier and before the target's defenses. The callback borrows the world,
  attacker and target, the damage type id and the amount, and returns the
  damage to deal. A negative or non-finite result keeps the original amount.
- `worn_armor(player, out)`: read the player's four namespaced armor item IDs
  in head, chest, legs, feet order, with `minecraft:air` for empty slots. The
  sink receives one newline-separated UTF-8 value at key 0; false for a
  non-player or invalid handle. This is an appended optional field; the SDK
  returns `None` on older hosts that do not provide it.
- `on_successful_weapon_hit(reg, item, callback)` (offset 32 on 64-bit): once
  after a successful direct player melee hit on a living target, including a
  lethal hit, with the borrowed world, held item ID, attacker, target and
  actual net health plus absorption lost. It is not called for rejected hits,
  sweep targets, projectiles or damage invoked by another callback. Require
  `Equipment::require_successful_weapon_hit` at startup.
- `living_armor(entity, out)` (offset 40 on 64-bit): the same four IDs and
  sink format as `worn_armor`, for any living entity. Nonliving entities
  return false; the old player-only query keeps its original semantics.
  Require `Equipment::require_living_armor` at startup.
- `stack_slot(stack)` (offset 48 on 64-bit): Pumpkin's native preferred equipment
  slot for a saved stack, resolving the effective equippable component including
  custom item defaults and stack patches. Returns -1 for invalid or empty stacks;
  indices 0–7 are main hand, feet, legs, chest, head, offhand, body and saddle.
  Require `Equipment::require_stack_slot` at startup.
- `stack_prevents_armor_change(stack)` (offset 56 on 64-bit): resolve the
  effective enchantment effects through Pumpkin, including the native
  prevent-armor-change effect. Returns 1 for prevented, 0 for allowed, or -1
  for invalid or empty stacks. Require `Equipment::require_armor_change`.
- `living_held_item(entity, main_hand, out)` (offset 64 on 64-bit) and
  `living_held_stack(entity, main_hand, out)` (offset 72):
  read a living entity's native main hand (true) or offhand (false), including
  the player's selected hotbar slot. Emit the namespaced item ID or canonical
  Java named-root stack NBT at sink key zero, respectively. Return false
  without emitting for empty hands, invalid handles or nonliving entities.
  Obtain the borrowed entity by ID with `Entities::with_entity`. These
  operations do not mutate inventory or equipment. Require
  `Equipment::require_living_hands()` at startup.
- `set_living_equipment(entity, slot, stack, suppress_drop)` (offset 80):
  replace a living non-player's native slot, using the indices from
  `stack_slot`. Zero bytes clear the slot. A nonempty input must decode
  to a valid saved stack with its count within the stack limit. The host
  updates equipment attributes and tracking clients. `suppress_drop` sets
  the native drop chance to zero for mod-owned inventories. False preserves
  the current chance, including any earlier suppression. Clearing or switching
  item types in an active hand stops its use. Updates to the same item type,
  such as shield wear, retain elapsed use.
- `start_living_use(entity, main_hand, ticks)`, `stop_living_use(entity)`,
  and `swing_living_arm(entity, main_hand)` (offsets 88, 96 and 104):
  act on living non-players. True selects main hand, false offhand.
  Zero ticks selects vanilla duration, including for bows and crossbows.
  Blocking items always use the native duration and shield delay. Repeating
  a start on the active hand preserves elapsed use. Starting another hand
  while busy fails. Stop cancels without a release action. Swing broadcasts
  the animation and leaves the combat decision to the caller.
- `on_blocking_hit(reg, id, defending_mob, callback)` (offset 152) runs after native hand, delay, direction, pierce and damage-type checks. It reports the original damage, blocked amount, durability cost, attacker, direct source, and native disable duration. A matching owned mob handler takes precedence over a matching owned item handler. The callback can reduce the blocked amount and set nonnegative wear. Native code applies wear and disable to the original hand after it returns. The handler may update mod-owned policy state. It must leave native equipment and damage untouched.
- `on_death_drop(reg, item, callback)` (offset 224) sets a pure policy for one
  owned item when native mob equipment drops are evaluated. Receive the saved
  stack, native slot, whether the lethal cause was a player, that player's
  Looting level and native RNG. Return `Vanilla`, `Suppress` or `DropIntact`.
  Pumpkin owns removal and publication and applies its ordinary death loot
  and vanishing gates. The callback has no world or entity handle.
- `regional_difficulty(mob)` (offset 232) reports the native
  effective difficulty at the mob's position. Require both appended operations
  with `Equipment::require_spawn_drop_rules()`.
- `on_blocking_hit_with_damage(reg, item, callback)` (offset 240) registers an owned item for the same admitted block with an optional separate damage hit on the defender. The callback may return a static damage-type registry key and a finite positive amount no larger than the incoming hit. The engine applies native block wear and disable, then attempts the second hit with no acting entity, direct entity or source position. Unknown types and secondary hits with no original source position are ignored. Existing callbacks keep their behavior and a defending mob callback retains precedence.
- `attack_strength(entity)` (offset 160) reports the player?s native attack charge from zero to one at zero interpolation. Invalid and non-player handles return -1.
- `damage_active_shield(entity, amount)` (offset 216) checks a player's live active hand and shield-blocking component, awards the shield-use statistic and applies native durability damage to that hand. It synchronizes or clears active use after wear or breakage. Require `Equipment::require_damage_active_shield` at startup.
- `living_use_details(entity)` (offset 144) returns the same active-hand flags, elapsed ticks, remaining ticks and dominant-arm preference. Idle timers are zero.
- `living_use_state(entity)` (offset 112): `-1` for invalid or nonliving,
  `0` for idle, `1` for main hand or `2` for offhand. Bit `4` reports
  native blocking after the blocking delay. The query also accepts players.
  Require `Equipment::require_living_actions()` for the five operations.
- `on_spawn_equipment(reg, kind, callback)` and
  `roll_spawn_equipment(world, entity, table, out)` (offsets 120 and 128,
  prefix size 136 on 64-bit hosts): observe native mob equipment population
  after default slots have been filled. The callback borrows the new mob and
  world, and receives a random sample in `[0, 1)`. Saved mobs skip the hook
  when loaded. The loot call uses the actual mob and position as selector
  context and emits the first nonempty saved stack at key zero. Require
  `Equipment::require_spawn_equipment()` at startup.
- `on_vanilla_spawn(reg, kind, callback)` (offset 136, table size 144):
  require `Equipment::require_vanilla_spawn()`. Stage a handler for a vanilla
  mob ID, e.g. `minecraft:zombie`. After fresh publication, default equipment
  and type goals are present; the handler receives the borrowed world, mob,
  stable `vanilla_spawn_reason` code and native RNG. Draw as many values as
  needed with `SpawnRandom::next_u64` or `next_f32`. Only registered types
  dispatch, and saved entities do not reroll on load. Native goal control's
  `add` accepts the current vanilla mob during this callback only.
  `MobAiV1::add_spawn_goal` (offset 184, table size 192) attaches an individual
  callback goal during the same scope; require `MobAi::require_spawn_goal()`.
  Individual goals are transient, so persistent behavior must be restored by
  type goals or other persisted state. The existing equipment and type-goal
  registration hooks retain their semantics.
- `damage_after_absorb(target, attacker, damage_type, damage, absorption_after)`
  (offset 168 on 64-bit): apply source-specific armor, toughness, attacker
  armor-effectiveness enchantments, resistance and damage protection. Consume
  the target's absorption without damaging its health or armor. Return the
  remaining damage and write the remaining absorption to the output pointer.
  Invulnerable targets return zero damage; invalid inputs return NaN.
  The attacker may be null. Require `Equipment::require_damage_after_absorb()`.
- `on_blocking_hurt(reg, item, callback)` (offset 176 on 64-bit): dispatch
  incoming damage while a living entity is blocking with the registered
  content item, before native direction, damage reduction and durability
  checks. The callback receives the world, item, blocker, optional causing
  entity, whether the cause and direct source IDs coincide, damage type
  and amount. It returns extra durability damage for that active hand
  (zero or negative does nothing). The host checks that the hand and item
  still match after the callback. Native blocking continues normally.
  Require `Equipment::require_blocking_hurt()`.
- `on_causing_weapon_hurt(reg, item, callback)` (offset 184 on 64-bit):
  observe incoming damage to a living target from a living causing entity
  holding this registered main-hand item, including mobs and indirect damage.
  The callback receives the world, item ID, attacker, target, source ID and
  raw damage before native blocking and mitigation; return finite nonnegative
  adjusted damage. Runs before `on_blocking_hurt`. Require
  `Equipment::require_causing_weapon_hurt()`.
- `blocking_use_duration(reg, item, ticks)` (offset 192 on 64-bit):
  register a nonnegative maximum blocking duration for an owned content
  item. Applied to stacks with the native blocks-attacks component, including
  their native blocking delay calculation. Vanilla items retain their duration.
  Require `Equipment::require_blocking_use_duration()`.
- `player_attack_aimed(player, bonus_reach)` (offset 200 on 64-bit): execute
  the native player melee attack on the nearest pickable living target along
  the view ray before an outline block hit, excluding the player's own
  riding group. Base reach is 4.5 blocks (5 in creative mode). Returns false
  if no target was selected. Require `Equipment::require_player_attack_aimed()`.
- `player_stack_cooldown(player, slot, ticks)` (offset 208 on 64-bit):
  resolve the nonempty inventory stack's native use-cooldown group.
  With -1 return whether it is ready; with nonnegative ticks replace
  the cooldown even if already active. Invalid player, slot or duration
  returns false. Require `Equipment::require_player_stack_cooldown()`.
- `EntitiesV1::is_attackable(entity)` (offset 408 on 64-bit): whether the
  entity is living, alive and can be hit (excludes spectators and marker armor
  stands). Damage immunity is checked by
  the damage operation itself. Require `EntitiesExtension::Attackable`.

## Fish buckets (`moddedmc:fish_buckets` v1)

`bind(reg, item, mob)` associates an item carried by `minecraft:cod_bucket` with a custom mob carried by cod, salmon, tropical fish, or pufferfish. Both definitions must already be staged by the same mod. Each item and mob can participate in one binding. Pumpkin handles water-bucket pickup, release, and the carrier's bucket data, including health, name and persistent flags. The item and released fish keep their registered mod identities.

`bind_lava(reg, item, mob)` (offset 16 on 64-bit) uses the same mob carriers and metadata with a `minecraft:lava_bucket` item carrier. Pickup requires a lava bucket and release places lava rather than water. Dispensers release bound mobs with their saved metadata and return an empty bucket. Require `FishBuckets::require_lava` at startup; older hosts retain the water-only prefix.

## Spawn eggs (`moddedmc:spawn_eggs` v1)

Require `mobs::require_spawn_eggs()` during startup. `bind(reg, item, mob)`
associates an already staged custom item, carried by a vanilla spawn egg, with
an already staged custom mob from the same registration. An item can be bound
only once. The mob's own carrier determines native spawn behavior.

Pumpkin handles block use, source-fluid raycasts, dispensers, and ordinary and
trial spawners. It consumes the egg according to native rules, with creative
hand use exempt. Entity use only spawns offspring of the exact registered kind
when its carrier supports a baby form; mobs sharing a carrier remain distinct.
Custom spawners save the vanilla display carrier and the registered kind in
`SpawnData.entity."pumpkin:custom_spawn_kind"` (trial spawners store the same
field in their spawn potentials). A missing mod kind never silently becomes
a vanilla carrier. Replacing the spawner with a vanilla egg clears the custom
kind. Custom baby geometry beyond the carrier's own age support requires the
age/dimensions extension.

`spawn(world, pos, stack)` (offset 16 on 64-bit) uses the serialized item stack
format of `moddedmc:item_stacks` to spawn one creature at the center of the
given loaded block, at its base Y coordinate. Require `SpawnEggs::require_spawn`
at startup. The host resolves native egg type overrides and custom bindings
and applies the native spawn-item initialization, name, variants and entity
data without a player. Invalid stacks, privileged entity data, unloaded or
out-of-bounds positions, peaceful restrictions and cancelled spawns return
false. The operation never debits the stack: consume one egg only on true.
Older hosts still support the registration-only prefix.

## Structure mobs (`moddedmc:structure_mobs` v1)

Structure templates can name any registered mob by its namespaced id. The host creates
the mob with its registered carrier and attributes at the template's transformed
position. The host applies the template's rotation, health and persistence flag.

During registration, `on_load(reg, kind, callback)` attaches an initializer to a mob
staged by the same mod. Before the mob joins the world, the initializer receives its
borrowed handle and the named-root template entity NBT, up to 64 KiB. Mods can copy
their own saved properties onto the entity during the call. The normal mob spawn,
binder restore and chunk reload paths already have their own state and skip this hook.

## Mob loot (`moddedmc:mob_loot` v1)

`MobLoot::suppress` assigns the empty death loot table to a registered mob.
The override is saved with the mob. Equipment drops and experience have their
own rules.

`MobLoot::defer_death_drops(mob, flags, pickup_delay, experience)` is available
in the initial native death callback. The host captures the exact table
loot and equipment with the lethal context and normal drop rules. Native
eligible XP can use a supplied reward in 0?65534 or the carrier reward.
The pending batch and animation duration are saved on the dying mob.
At the final death tick the items spawn stationary, with the requested
pickup delay, glow, gravity and lifetime flags. XP spawns at the mob's
position. In that tick's callback, `prepare_delayed_items(mob)` finds the
first loaded replaceable cell above the death position in the same column.
It sets the publication point for pending items and returns the cell so
the mod can prepare the surrounding blocks. The default drop point is the
mob's final position. Require the appended operations through
`MobLoot::require_deferred_death_drops`.

The append-only pulsed loot suffix requires
`MobLoot::require_pulsed_death_drops`. From the exact registered corpse's
death tick, `release_deferred_item` publishes one randomly selected native
pending stack at a loaded nearby position with explicit bounded velocity.
It never repeats the loot roll; a refused publication retains the stack,
and the native final tick settles any remainder. This suffix also admits
`IMMEDIATE_EXPERIENCE` on the initial deferred setup, keeping native XP at
the kill while items are held.

`Entity::incoming_hit_region` exposes the exact zero-based native part
chosen for that entity in a synchronous damage callback. An ordinary
unsegmented hit or a different actor has no region. Require
`EntitiesExtension::IncomingHitRegion` before using it.

`MobLoot::set_immediate_death_drop_flags(mob, flags)` applies `GLOWING` and/or
`EXTENDED_LIFETIME` to native table and equipment drops in the initial death
callback. It preserves native item and XP timing, velocity, gravity and pickup
delay. Immediate options and deferred drops are mutually exclusive. Deferred
drops also accept `EXTENDED_LIFETIME` when `UNLIMITED_LIFETIME` is clear.
Require `MobLoot::require_immediate_death_drop_flags` before using either new
option. Item age and glow persist with the drop.

The append-only `MobLoot::select_default` operation selects a different native
entity loot table from the registered mob's namespace while its original
registered default is active. Call it from the death callback when choosing by
mob state; an explicit override (other than the identical default ID) or
suppression is left alone, and the native seed, damage context, Looting and
mob-drop rules remain in the native loot path. Older hosts expose only suppress;
use `require_select_default` during startup to require the appended field.

The appended `killer_looting_bonus(reg, kind, bonus)` stages a positive additive Looting level for a registered logical killer. It applies to the native victim loot roll and equipment drop chance in death contexts, not to other enchantments or ordinary loot rolls. SDK: `require_killer_looting_bonus`, `killer_looting_bonus`.

The appended `append_death(entity, table)` queues a separate native loot-table roll after the base table, even when the base is overridden or missing. Only the dying registered mob's death callback may queue tables in its own namespace; duplicate tables and more than 16 additions are rejected. The transient queue uses the normal death loot context, seed policy, and mob-drop rule. SDK: `require_append_death`, `append_death`.

## Direct mob health (`moddedmc:mob_health` v1)

The standalone table starts with its byte size and exposes
`set_health(EntityRef, f32) -> bool`. It accepts finite positive health up to
the maximum of a living registered mod mob. The operation updates tracked
health directly and skips attack or healing events. Use
`mobs::require_health()` at startup and `MobHealth::set` in a callback.

The appended `moddedmc:mob_health` v1 field `set_attribute_base(entity, attribute, value)`
updates a vanilla base attribute on a registered mod mob. Require it with
`MobHealth::require_attributes()` before using it.

The appended field `set_death_animation_ticks(entity, ticks: u8) -> bool`
sets the removal delay for a dying registered mob. The default is 20 ticks;
zero and living entities are rejected. Check `MobHealth::require_death_animation()`
before using it.

## Named attributes (`moddedmc:attribute_modifiers` v1)

The table begins with its byte size. `set(entity, attribute, id, amount, operation, permanent)`
sets or replaces a named modifier on an existing native living-entity attribute, including
players. Operations are 0 (add value), 1 (add multiplied base), 2 (add multiplied total).
The base and other modifiers are preserved. Use a unique namespaced id, such as
`alexsmobs:roadrunner_speed`, and a finite amount. Permanent modifiers are serialized
by the native entity; transient modifiers are not. Repeating the same call does not resend
attributes. `remove(entity, attribute, id)` is idempotent. Invalid ids, unknown attributes,
and nonliving entities return false. Both calls update native client attributes on a change.
Require this table using `mobs::require_attribute_modifiers()` during startup.

## Temporary beds (`moddedmc:temporary_beds` v1)

Request `world_lifecycle::require_temporary_beds()` at startup. Pass a
`SleepingPlace` containing the head and foot positions and their expected
state IDs. The mod validates its deployment and owns both blocks, including
the occupied property and removal rules.

- `safe` checks adjacent halves of the same native content block, both
  loaded states, support under each half, room for the sleeping pose and
  an available stand-up position. It does not test the time of day.
- `start` uses the player's world. It refuses stale pairs, occupied heads,
  spectators, dead or mounted players, and destructive bed dimensions.
  It runs the normal sleep rules including range, time, obstruction,
  nearby hostiles and the cancellable bed entry event. The host rechecks
  the pair after the event. Success starts normal player sleep without
  setting a respawn point. The night skip rules still apply.
- `occupied` and `wake` use a world and exact head position. They check
  live players, including when the head block has already disappeared.
  `wake` returns false if no player was sleeping there. Use the sleep
  observer below for natural wake-ups. Both transitions can synchronously
  call observers, so release storage locks before starting or waking.

[The server fixture](../tests/scenarios/abi-temporary-bed.txt) checks the
saved spawn after both refusal and success and compares a normal bed.

## World lifecycle (`moddedmc:world_lifecycle` v1)

Request the interface at startup with `world_lifecycle::require()`, then
subscribe once during registration. Each callback is optional. Entities and
worlds are borrowed for the duration of the callback.

- `sleep` receives the player or mob, the bed's head position and the new
  sleeping state after a successful native transition. A failed bed claim
  emits no event. Sleep callbacks run synchronously on the transition path.
  Keep them nonblocking and avoid reentering bed or AI operations on the sleeper.
- `veto_night_skip` runs when the native sleep quorum would advance a night
  to dawn. Each subscriber sees the source and proposed destination day
  times. If any callback returns true, the engine leaves the time, sleepers
  and weather as they were after ordinary tick processing. It can propose
  the skip again on the next tick. SDK callback panics do not veto the skip.
- `night_skipped` runs after the clock advances, players wake and any weather
  reset is applied. Commands that set time do not emit a skip event.
- `raid` receives the world-local raid ID, center, number of waves spawned
  and phase. Creation emits `Started`, a new wave emits `Wave` with a
  one-based count, and completion emits `Victory`, `Loss` or `Stopped`.
  The current native raid engine produces victory or stop. Loss is available
  for native defeat handling. Celebration cleanup emits no additional end event.
  Events are delivered in order on the world tick after the native raid
  manager is restored and unlocked. Extending or loading a raid does not
  replay creation or previously spawned waves.

## Mob lifecycle (`moddedmc:mob_lifecycle` v1)

This independent size-prefixed table is available through
`mobs::require_lifecycle()`. Existing mob tables and layouts are unchanged.
`configure(reg, kind, suppress, tick, travel)` attaches optional synchronous
callbacks to a mob type staged in the same registration. Each type may be
configured once; unsupported suppression bits or unstaged types are rejected.
The SDK uses one tick and one travel handler per library; handlers may dispatch
using `Mobs::kind`. Require the content and entities interfaces during startup
to receive typed world and entity handles in callbacks.

- `tick(world, mob)` runs once after the native mob tick for each living,
  nonremoved managed mob. Registration applies again on chunk load.
- `travel(world, mob, input)` runs immediately before effective-AI movement
  (excluding client-controlled riders). Returning a finite replacement vector
  selects standard native travel with that input, including collision, gravity
  and friction. Returning no replacement preserves the carrier's travel.
  This also permits zero input while an animal is stationary, without freezing
  its physics. Entities with arbitrary callbacks use conservative tick reach.
  Mobs without either callback bypass its dispatch via the corresponding
  native per-entity flag; they do not look up the registered kind on each tick.
  A mod can keep a countdown in its mob state and publish a visual pose through
  `mob_presentation` without reserving MOVE/LOOK goal controls.
- `carrier_behavior::EGG_LAYING`, `FLUTTER` and `CURL` independently disable
  native egg laying, wing flutter/slow falling and armadillo shell rolling,
  respectively. They do not suppress the carrier's other goals or lifecycle.
- `age(entity)` returns native signed age ticks for ageable mobs.
  `name(entity)` returns plain text with a custom name taking priority.
  The appended `no_ai(entity)` reads the native mob flag without serializing
  NBT; returns no value for non-mobs or older host table prefixes. The appended `monster_class(entity)` returns the native carrier Monster classification; logical mods can distinguish their own species independently.
  The appended `monster_category(entity)` is available through
  `mobs::require_monster_category()`. It tests the carrier's spawn category and
  accepts dead entities. It includes kinds such as ghasts and slimes that do not
  inherit the native Monster class.
  `attribute_base(entity, attribute)` reads the unmodified base value of a
  recognized attribute on a living entity, without serializing its NBT.

Callbacks and returned data use borrowed handles for the current call only.

## Mob presentation (`moddedmc:mob_presentation` v1)

The standalone size-prefixed table begins with
`set(world, entity, pose, variant) -> bool`. The Rust SDK exposes it through
`mobs::require_presentation()`. Publish only transient visual state from the
mod's authoritative simulation; private saved mob bytes are never sent. Pose
and variant are case-sensitive ASCII names up to 64 bytes, restricted to
letters, numbers, underscore, hyphen and dot. Empty names mean default.
Unknown registered mobs, mismatched world/entity identity and invalid names
are rejected. Repeating the same pair preserves its animation age; changing
either starts a new presentation. The state is sent to current and newly
tracking clients and is removed from the host when the entity unloads.
Mods republish from their simulation after reload. The operation does not
change movement, collision, damage, persistence or native carrier metadata.

The appended operation at byte 16, `set_parts(world, entity, parts, count)`,
replaces the complete transient sample (up to 64 unique nonempty part names).
The appended operation at byte 24, `set_scatter`, publishes a compact
repeated-part range. See the first mob presentation section for bounds and the SDK.

## Save-global data (`moddedmc:saved_data` v1)

This table exposes a save-global NBT snapshot to drop-in mods without tying data to a
loaded chunk, block entity or process-local world pointer. It is available by exact
`HostApi::get_interface("moddedmc:saved_data", 1)`; the table begins with its byte `size`
and contains:

- `register_key(Reg, Str name, *mut u64 out) -> i32`: stage a mod-local name (1–128
  lowercase ASCII bytes: `a-z0-9_.-/`, no empty, `.` or `..` path segments). A successful
  registration returns a nonzero process-local handle; the handle is activated only when
  the entire mod registration succeeds. Duplicate names within a registration fail.
- `read(WorldRef, u64 handle, Sink) -> bool`: return the complete value under sink key 0,
  or false if it has never been written or the handle/world is invalid. An empty stored
  payload is distinct from a missing key.
- `write(WorldRef, u64 handle, Str bytes) -> bool`: atomically replace the in-memory value;
  return false for invalid input or a payload larger than `MAX_SAVED_DATA_BYTES` (8 MiB).
  No borrowed pointer is retained. Data is scoped by the mod id associated with its
  registration handle; another mod cannot accidentally register the same persistent key.
- Appended optional `commit(WorldRef, u64 handle, Str bytes) -> bool`:
  synchronously replace the value and persist the complete save-global snapshot using
  the same atomic file replacement as inventory transactions. A failed commit leaves
  the previous in-memory value intact. SDK `SavedData::commit` returns `None` on
  hosts with only the original table, and `Some(false)` on failure. This is a
  durable claim for effects that must not be replayed (e.g. corpse item spills);
  it does not atomically commit chunk entities or player inventories. A crash after
  the claim but before those effects are persisted can lose them.

The payload is opaque bytes. Mods can use named-root binary NBT, JSON or their own stable
encoding. The host stores owner-qualified keys in a save-global snapshot at
`<save>/moddedmc/saved_data.nbt`, separate from per-dimension world data. It loads once per save and flushes dirty data on world save and shutdown via an atomic temporary file rename. Corrupt or unreadable files fail closed without silent replacement. A crash before world save can lose recent writes; `write` does not flush immediately. Each save is bounded to 64 MiB and 4096 keys and shared by all its dimensions. The host never loads chunks; `WorldRef` is borrowed for the current callback only.

| Interface | Operation | Contract |
| --- | --- | --- |
| moddedmc:saved_data v1 extension | compare_transfer(world, source_key, source_before, source_after, destination_key, destination_before, destination_after) | Appended after commit (byte 40 on 64-bit). Both distinct registered records must already be durably present and match their exact preimages. The host journals both replacements in a single durable decision; false means no decision committed. The caller owns item accounting in opaque bytes and must not separately write either replacement. Use SavedData::compare_transfer; older hosts return None. Legacy write and commit remain single-record operations. |


Mods require this interface in `Mod::start`, reserve their handles in `Mod::register`,
and read from the first appropriate world callback after worlds load (e.g. the registered
Create content-tick callback). Do not read a world in `Mod::start`; do not persist
handles across restarts. Use SDK `saved_data::{require, SavedData, Key}`. A server lacking
the named table fails the mod's `start` requirement without changing ABI major 1.

## Player damage (`moddedmc:player_damage` v1)

Require `player_damage::require()` during mod start. The independent 64-bit
table has a 24-byte prefix with size at byte 0, `on_pre_damage` at byte 8, and
`last_damage_type` at byte 16. A mod may register one global synchronous
callback with a borrowed world, player and exact incoming damage registry key
(including datapack types). Returning true rejects the hit before health,
armor wear and hurt cooldown change; dispatch stops at the first veto.
The callback is independent of equipped items and applies to unarmored players.
`PlayerDamage::require_source` checks for the 32-byte table with
`on_pre_damage_with_source` at byte 24. Choose either veto registration per
mod. The source-aware callback also receives optional borrowed direct and
causing entities. A projectile is normally direct and its shooter is causing.
Environmental damage may have neither entity. The incoming amount is
available before player scaling or armor. The handles expire when the
callback returns.
`last_damage_type` copies the player's previous damage registry key through
the supplied sink, returning false if absent or expired (40 ticks).
During a pre-damage callback this is still the previous hit, not the incoming
key; a veto does not replace it.

## Player death drops (`moddedmc:player_death` v1)

`on_drops(reg, callback)` stages one callback per mod. Call it through
`player_death::require()` in `Mod::start` and
`PlayerDeaths::on_drops` in `Mod::register`. The callback borrows the player,
world, UUID, death position and a batch of saved ItemStack NBT. Slots
0–8 are the hotbar, 9–35 are storage, 36 is feet, 37 is legs, 38 is chest,
39 is head and 40 is the offhand. Use the world to query the death dimension.

The host invokes the callback with inventory locks released, before
removing the pending inventory stacks. Empty batches, retained inventories and
items destroyed by Curse of Vanishing do not enter the callback. Call
`Death::claim(key, record)` to save a record of the entire batch under
one of the mod's saved-data keys. The host persists the exact player preimage,
then commits the archive replacement and player debit in the same durable
transfer journal. The claim settles the player file before retiring the
live inventory. A rejected claim leaves the batch available. The first
successful claim suppresses world drops and
stops dispatch, even if the callback fails after it committed. If no mod
claims the batch, the engine drops each stack normally. Callbacks for
different players can overlap.

The claim covers one live death event. Startup recovery completes a durable
claim interrupted after the journal write, before players join. An unavailable
player checkpoint, stale batch or unchanged archive record rejects the claim;
the normal drop path remains available. No interface layout changes are needed.

`tests/scenarios/abi-player-death.txt` exercises accepted and declined
claims, a failed write, keepInventory and saved data after a restart.

### Textured managed screens (`moddedmc:native_screen` v2)

`native_screen::Screens::show_textured` accepts a namespaced resource-pack PNG
and up to eight unscaled atlas regions. Each region must fit both the atlas
and the managed layout. The descriptor also sets the vertical position of
the status line. The companion uses the same inventory slots, control
policy and session token with plain rendering when the PNG is unavailable.
`local_client_assets.json` can name PNGs from an authorized release jar so
the server can offer the art without storing it in the source repository.

## Companion presentation (`moddedmc:client_presentation` v1)

Require `client_presentation::require()` for the 32-byte table on 64-bit
hosts. `Presentation::set_fov` sends a finite scale from 0.05 through 4 to
one player's first-person camera for up to 1200 ticks. Zero ticks clears it.
`set_mob_overlay` selects a named resource-pack texture overlay and/or baked
bone attachments on a registered mob and keeps its current pose age. Empty
clears the selection. `update_moving_audio`
updates volume, pitch and remaining ticks on an active loop or record started
with `Effects::start_entity_audio`. `Effects::stop_entity_audio` retires the
instance. Updates retain its playback ID and the new values are replayed to
late trackers. The appended `set_mount_hint(player, mount, ticks, text)` field
at byte 32 leases a private HUD line for the mount's live entity ID. Text is
bounded to 128 UTF-8 bytes and the lease to 300 ticks. A zero duration clears
the hint. The companion shows it while the recipient is riding that entity.
The SDK returns false for hosts with the original 32-byte table.
The appended `set_mount_choices(player, mount, ticks, choices, count)` at
byte 40 leases up to eight private item-model icons with counts beside the
crosshair. Each `MountChoice` borrows a namespaced item model identifier
(at most 128 ASCII bytes), has a count from 0 to 99999, and a selected flag.
At most one choice may be selected. A zero duration or empty array clears
the display. Duration is bounded to 300 ticks. Earlier hosts return false.
See the [companion wire format](COMPANION.md#local-fov-and-moving-audio-version-1).

## Managed inventory screens (`moddedmc:native_screen` v1)

Require `native_screen::require()`. The appended `available(player)` field at
byte 24 reports whether the player advertised the managed-screen channel.
The SDK returns false for the original 24-byte table. Use this query when
changing the player's normal interaction only on clients that can display the
managed layout. After opening any managed menu variant,
call `Screens::show` or `Screens::show_view` with the player, registered kind
and inventory ID. Either function decorates that exact open view once. The
layout supplies panel size, up to 54 native slot positions and the player
inventory and hotbar origins. `Screens::show_view` returns the handle to pass
to `Screens::update` to replace the status line, optional percent and disabled
control mask. An update is rejected after the view closes, including when the
same inventory opens again. The host validates control masks against the
controls declared in the layout and underlying menu. The appended
`Screens::context` at byte 32 returns the opening context and the current
update handle for a matching, valid, presented view. A mod action can use
this handle to publish status after committing a change. The context remains
server-side. Older hosts or closed views return no context.

Storage, input and equipment roles use the managed menu's ordinary
admission and stack limits. Equipment roles supply the matching empty
slot icon. Display slots must start read-only. Result slots must start
take-only. The host prohibits result placement and offers pickup and
shift transfer through the managed menu's existing trial and persistence
callback. Control slots use existing action tags. Cursor controls can also
fire with a held stack, which the host leaves in the cursor for the action
callback to inspect or settle through an archive transaction.

See the [companion protocol](COMPANION.md#managed-inventory-presentation-version-1).

## Native container withdrawal (`moddedmc:native_container_withdraw` v1)

Require `containers::require_native_container_withdraw()` and call `withdraw` from a deferred menu action after screen locks have been released. The source must be loaded, match the supplied state and complete saved stack, and allow extraction from the given face. The host resolves double chests in native slot order.

The host delivers the debit with its original components to the exact open registered stock menu cursor or to the player's inventory with durable overflow. It rejects unsupported inventories, stale menus or cursor preimages, credits beyond the cursor stack limit, and players with saving disabled. The source, player and any overflow share one journal decision. A false return means the debit was rejected before commitment.

Version 2 preserves the v1 prefix and appends `withdraw_to_inventory`. It
journals the same exact sided native slot debit with player inventory delivery
and overflow in the same loaded dimension, preserving the cursor. Invoke it
outside a staged hand transaction.

Version 3 appends `withdraw_to_cell`. It debits one exact native slot in the
same journal decision that places a matching block state in a reachable,
loaded air or liquid cell. Both states must be free of block entities. The
host checks the player's build permission, reach, spawn protection and world
border before preparing the transaction.

Version 4 appends `withdraw_to_remote_inventory` and
`place_from_container` through `containers::require_native_container_deliveries()`.
`to_inventory` accepts a loaded source dimension in the same save as the
player. It journals the exact sided debit with inventory credit and publishes
any overflow in the player's dimension. `place` uses the version 3 placement
checks and can initialize a default native block entity in the same decision
as the debit. This path supports the engine's replayable barrel and shulker
box records. The caller chooses the final state and handles placement effects
such as sound.

## Inventory menus (`moddedmc:inventory_menu` v1)

Use `inventory_menu::require()` at startup and `Menus::register` to register
one change callback. `Menus::open` opens a stock chest screen with one to six
rows. Each slot has independent take and insert permissions and carries saved
ItemStack NBT. Views with the same world, menu kind and inventory ID share one
slot array while any view is open. The host calls the initializer on the first
open to read the latest saved slots. Slot permissions apply to each view.

The host stages vanilla clicks against the displayed slots, player inventory
and cursor. If a click changes mod-owned slots, the callback receives the
complete proposed slot array and the acting player's UUID. Call
`Change::commit(key, record)` with the mod's replacement saved-data value.
Only a successful write applies the click. A declined or failed write
preserves the menu, player inventory, cursor and pending drops. Keep the
callback focused on validation and persistence, as the host holds the
inventory locks until it returns.

If multiple inventories share one saved-data record, the mod must serialize
read-modify-write operations on that record, including writes from other hook
types. Acquire the mod's record lock inside the change callback and initializer.
Release it before calling any operation that opens or mutates a menu.

`Menus::restore_matching` works on the active view. Pass unique source slots
and unique destination slots in the order to restore. Player slots use the
same indices as the death-drop interface. Once all matching stacks are in
place, the host tries to pack displaced stacks and stacks marked
`ANY_PLAYER_SLOT` into free inventory space. The callback receives any
remainder in `Change::overflow()`. Include those stacks in the replacement
record to keep them available to the player.

Mods with clickable controls require `inventory_menu::require_actions()` at startup.
Use `Actions::menus()` to register the inventory kind, then `Actions::on_action`
to register the control callback. `Actions::open` takes the world that supplied
the items, unique control slots, and their mod-chosen tags. Each control slot
must forbid taking and inserting.
The initializer supplies an ordinary item stack as the control's display.
All live views of one inventory must declare the same control slot positions.

A left click with an empty cursor calls the action handler with the player, world,
inventory ID, and tag after releasing the screen lock. The handler can restore
matching slots or open another view. Other click modes leave the control item
in place. Existing mods can continue using the original v1 table prefix.

For a position- or identity-bound inventory, use
`inventory_menu::require_validity()`. Register a change callback and a
read-only validity callback with `Validated::register`. Open with
`ValiditySlots { world, access, context }`; the host copies at most 4096
bytes of immutable per-view context and checks that the player remains in
the opening world. The callback receives the live player, world, inventory
ID and copied context before opening, during screen ticks and before
clicks or matching-slot restoration. Returning false rejects interaction
and closes the invalid screen through the existing player tick path.
Keep the check inexpensive: validate the backing block/entity identity
and reach directly, without loading chunks, reading whole archives, opening
menus, mutating inventory or acquiring locks held by menu callbacks.
Change callbacks must still validate backing state at commit time.

For externally mutable inventories, require the appended v1 managed extension
with `inventory_menu::require_managed()`. On 64-bit hosts the table extends
the 56-byte validity prefix with `register_managed` (56),
`open_managed` (64), and `mutate` (72), for a total of 80 bytes.
Older hosts return interface unavailable.

The managed table appends `open_limited` at offset 80 (88 bytes total).
`Managed::require_limits` checks this extension. `open_limited` takes the
same request as `open_managed` plus one borrowed byte per container slot:
zero keeps the native stack limit, otherwise the smaller of the native
limit and the supplied maximum applies to all native slot operations.

The table then appends `accept_cursor` (88), `cursor` (96) and
`replace_cursor` (104), for 112 bytes. `inventory_menu::require_cursor()`
checks them. They act on the player's open view of a registered kind and
inventory, and fail without one or from inside a change callback.
`Cursor::accept` takes a bit mask of registered control slots that also fire on
a left click while the cursor holds a stack. It supports legacy and managed
views. Call it after each open because a new view starts with none. In the action handler, `Cursor::get` returns the held
stack as saved bytes (empty for an empty cursor). The legacy `Cursor::replace`
entry retains its ABI offset but rejects actual stack changes because it has
no durable source or destination participant. An unchanged matching preimage
may succeed. Use `ArchiveTransfers::compare` with a cursor edit and the backing
archive preimage/replacement to journal both owners together. Reopening a view
from a native menu keeps the held stack on the new view instead of
returning it to the inventory, since mods refresh a view by reopening it.

The opener extension appends `open_tracked` and `opener_count` at bytes 184 and
192 (200 bytes total). Open a validated stock inventory against a loaded
custom block entity and its process-local incarnation. The existing validity
callback still governs access. Each player contributes at most one viewer
per incarnation, regardless of private inventory ID or overlapping reopens.
Replacing the entity starts at zero. The host queues neighbor updates for the
anchor and the block beneath when the viewer count changes. The SDK exposes
`inventory_menu::require_openers`, `Openers::open` and `Openers::count`.

The catalogue extension appends `open_catalogue` at byte 200 (208 bytes total).
Require `inventory_menu::require_catalogue()` to open a private read-only sample
view without binding to the held item. Its deferred callbacks have the same
saved stack and cursor snapshots as ghost clicks. Mark actionable container
slots with the sample mask. Left and right pickup and shift quick-move carry
their original click kind and button. The ordinary drop key over a sample
delivers the single-item pickup button `CATALOGUE_SINGLE`. Player inventory
clicks retain normal behavior. The view itself owns no sample items.

The managed view lifetime extension appends `managed_view_open` at byte 208 (216 bytes total).
`Managed::require_open_view` checks the host supports it. `Managed::is_open`
reports whether the world, kind and inventory ID still have a live managed
view, without opening a menu or changing slots. Use a unique ID per open to
track an individual view, and check the backing record's incarnation before
committing any view-local data after close.

The ghost editor extension appends `open_ghost` at byte 176 (184 bytes total).
Call `inventory_menu::require_ghost()` during startup and bind a validity and
click callback with `Ghost::bind`. Open using a registered legacy menu kind,
one to six rows, a bit mask of sample slots and immutable context (at most
4096 bytes). Every container slot is read-only and each open loads a private,
fresh projection of the samples and controls. The host captures the selected
hotbar slot and its exact stack (including count and components); it rejects
clicks and invalidates the view when either changes. The owner slot cannot
participate in native inventory clicks, swaps or pick-all.

The deferred `GhostClick` handler runs outside screen and inventory locks,
after rechecking validity. `Pickup` reports left/right clicks on container
slots, `QuickMove` reports shift-clicks on samples or unlocked player slots,
and `Drag` reports all visited sample slots in one mask at drag completion.
The event carries the clicked screen slot, native player slot when applicable,
button, saved clicked stack and cursor (empty descriptors for empty stacks).
For drag, both slot indices are absent, the stack is empty and the button is
the drag mode (0 left, 1 right, 2 creative middle). Copy or clear samples in
the owner using its exact preimage, then reopen with the updated context and
projection; the host preserves the cursor on reopen. Ghost actions never
debit player items or the cursor. Throw and swap on sample slots are rejected;
clone uses the normal creative-only native cursor rules. Mixed drags visiting
samples copy to those samples without distributing real items into player
slots. `Cursor::get` works on the matching valid ghost view.

The v1 table appends `before_slots` at offset 112 (120 bytes total).
Call `inventory_menu::require_before_slots()` during startup if the mod
requires exact preimages. `Change::before_slots()` returns the complete
native pre-click slot array from the same locked trial as `Change::slots()`,
including empty entries, for both legacy and managed callbacks and matching-slot
restoration. Compare these saved stacks with the current backing record before
committing; stale views must not overwrite current claims. Older hosts return
interface unavailable, and the original callback structs are unchanged. This
extension by itself does not establish that the host supports crash-atomic
player persistence: hosts containing only the preimage implementation can
still expose this prefix. The checkpoint table appends the pointer-sized
`checkpoint_version` at offset 120 (128 bytes total on 64-bit hosts).
Call `inventory_menu::require_durable_checkpoint()` during startup when
joint saved-data/player recovery is mandatory; it requires both the appended
field and checkpoint version 1 or later.

The wide-storage extension appends `open_wide` at byte 128 and
`mutate_wide` at byte 136 (144 bytes total). Call
`Managed::require_wide()`. These operations take one u32 logical capacity
per container slot; zero uses the candidate item's native maximum. Control
slots must have zero capacity overrides. The initializer and change callbacks
use exact saved stack identity/components and a positive NBT int `count`
(long if greater than i32::MAX); an empty descriptor means zero items.
Only wide storage accepts these oversized counts, never player slots,
cursor stacks, item entities or the vanilla wire codec. Compare the exact
preimage and commit the complete backing record with `Change::commit`;
the saved-data journal checks the full logical count, including nested
bundle contents. The ordinary menu interfaces remain unchanged.

Wide views share logical contents and limits; a guarded `mutate_wide` can
replace them only if all proposed counts fit. Opening with different limits
or mixing wide and native views of the same inventory fails. The server
projects at most one native-sized stack to vanilla clients. Pickup, drag,
shift, hotbar swaps, double-click collection and drops operate on the logical
contents; withdrawals into native destinations are capped at the item
maximum. A whole-stack swap that cannot fit the native destination is
refused; a throw-all click drops at most one native stack. Custom bundle
component interactions within wide slots are not yet implemented.

The candidate capacity extension appends `open_capacity` (offset 152,
160-byte table). It opens an exclusive wide view with a pure synchronous
callback receiving immutable view context, slot index, one-item saved NBT,
and effective native maximum. Return the exact logical capacity, or zero
for the native maximum. The callback applies to initialization, pickup,
swap, quick move and drag. Control slots always keep native limits.
Dynamic-capacity views are exclusive. External wide mutations retain the
current callback and validate replacement stacks against it before persisting.
Reopen with new context after capacity policy changes.

The conversion extension appends `open_conversion` (offset 160, table
size 168). A pure mod callback may return one replacement native stack
for an installed single item and a cursor token on right click. Slot
access and candidate capacity are enforced; survival consumes exactly
one cursor token, creative retains it. The durable journal records the
converted slot and verifies unchanged player inventory, every other
logical slot, cursor debit and absence of overflow/drops. Rejected
persistence rolls back the complete click. No conversion is allowed
without a durable player checkpoint.

The journal replacement extension appends `replace_journaled` (offset 168,
176-byte table). Require it with `Managed::require_journal_replacement()`.
`Managed::replace_journaled` accepts regular saved stacks or wide logical
stacks (with one capacity per slot), plus an exact owned archive edit and/or
a loaded cell edit. The host validates the proposed view, fences and flushes
the cell preimage, journals the complete backing preimages and replacements,
and settles the decision before publishing the new view. Recovery reapplies
only missing after-images before any player is admitted. The mod is
responsible for item accounting and for deriving the projection from its
backing records. At least one durable participant must change. The existing
`mutate`, `mutate_infinite` and `mutate_wide` callback operations retain
their semantics; an arbitrary callback does not declare its persistent
participants, so use the new entry for cross-owner crash atomicity.

Negotiated companions receive a read-only play payload on
`moddedmc:player_actions`: version 1, opcode 32, one unsigned screen id,
one unsigned slot count (9 through 54, multiple of nine), then that many
big-endian u32 quantities. It follows the vanilla slot projection; the
companion binds it to the current chest menu and renders exact counts
without creating oversized client-side item stacks.

The infinity extension appends `gamemaster` at offset 144 (152 bytes total).
`Managed::require_infinity()` gates `open_infinite` and `mutate_infinite`.
Infinite managed slots expose a native-sized extraction stack but preserve
their exact saved seed across successful clicks. Occupied slots reject
insertion. Survival slots permit anyone to seed empty slots; admin slots
require the player's live gamemaster permission to seed them. Both allow
extraction by ordinary players. Mods must separately enforce upgrade removal
and backing inventory access. Only native-sized managed menus accept infinity flags.

The entities table appends `with_entity_uuid` at offset 488. Require
`EntitiesExtension::GlobalLookup` to visit a loaded entity by UUID in any
dimension, with its actual world. The mob storage table appends `transfer`:
prepare and spawn a registered mob from its NBT in a loaded, collision-free
destination, then discard the source; a rejected destination leaves the source
intact. `ItemStacksV1Damage` appends native durability wear, which returns
an updated saved stack or an empty result when it breaks.
`ItemStacksV1Pickup` (after ItemStacksV1Portable) appends dropped-item thrower UUID lookup and an atomic
one-item removal conditioned on the exact observed saved stack.
Require `ItemStacks::require_pickup` before using either operation.

`moddedmc:ground_entities` v1 is a separate, size-checked table. Require it
with `stacks::require_ground_entities()`. Query a loaded-world AABB for item
entities (`orbs=false`) or experience orbs (`orbs=true`); the host returns
entity IDs, which must be resolved anew with `Entities::with_entity`.
Read positions, exact stack bytes and thrower UUIDs through the existing
entity and stack interfaces. `pickup_delay` returns the full signed tick
count, including the never-pickup sentinel 32767. `take_items` compares
the full canonical stack image and removes the requested positive count
under the stack lock; stale, excessive, removed and never-pickup sources
are rejected. Positive finite delays require explicit opt-in. This operation
is live-only; persistent destinations should use journaled transfers.
For XP, use the existing `Effects::experience_orb_snapshot` and
`Effects::debit_experience_orb` guarded value/count operations. Mods remain
responsible for their own remote-movement policies.
Register `GroundEntities::on_void` to receive a borrowed live item at the
native void-removal threshold, before the stack-only loss veto. Returning
true skips removal for that tick. No engine hook is installed without a
successful registration; the callback may inspect the item or move it.

`GroundEntities::on_tick_below(reg, item, max_y, callback)` runs before
native item processing for that registered item ID strictly below `max_y`.
The borrowed handles expose the live world, position and thrower UUID.
Return true to consume the entire dropped stack after a successful action.
Returning false continues normal ticking, including void handling. The SDK
keeps the original table prefix usable and checks the appended callback field
through `require_tick_below`. The callback and its gameplay side effects
are synchronous live operations.

`GroundEntities::require_item_tick` checks the appended `on_item_tick` field
(byte 48 on 64-bit hosts). Register once for an item already declared in the
same mod registration, including a native block's own item (not a block with
an item alias or no item). The observer receives the live world, the item entity,
its position and its optional thrower UUID before native movement, aging or
void removal. It runs once per native tick while the item is below the
exclusive Y limit. Pass `f64::INFINITY` for every height. The callback may
inspect the stack through the existing stack API and discard the whole entity
through `Entity::discard`. Item and world handles are borrowed for one call.
The observer runs without the stack lock, and a discarded item skips the rest
of its native tick. This is a live hook with no crash-atomic guarantees.

### Carried item ticks (`moddedmc:carried_item_ticks` v1)

`carried_item_ticks::require()` negotiates `moddedmc:carried_item_ticks` v1.
Register a handler for an item or block item staged by the same mod. Each
player inventory tick snapshots matching occupied slots in inventory order.
The callback receives the borrowed world and player, the item ID, the slot
index and the stack count. Slots 0–35 are the main inventory, 36–39 are feet
through head, and 40 is offhand. Inventory locks are released before dispatch.
The callback observes the snapshot and has no direct mutable stack handle.

`ItemStacksV1Portable` appends `portable_block_entity`. Require it at startup
with `ItemStacks::require_portable_block_entity`. It attaches full saved
custom block entity NBT to a matching single block item, preserves other
custom data, removes the old coordinates and makes the result nonstackable.
Normal placement validates the entity type and publishes the destination block
and relocated entity together before placement callbacks. Invalid data, an
unloaded destination, or a changed destination state rejects placement.
The operation returns no stack if it exceeds the 160 KiB saved-stack limit.
It does not remove the source block or provide cross-file crash durability;
the caller must coordinate pickup and item delivery.

The entities table appends `set_incoming_damage` at offset 496. Require
`EntitiesExtension::IncomingDamage` for raw damage changes within a synchronous
mob hurt callback. Negative and non-finite amounts or calls outside that
callback are rejected. Nested damage callbacks have independent scopes.

`collision_box_clear` follows at offset 504. Require
`EntitiesExtension::CollisionBox` for a native collision and border check on
an absolute bounding box, rejecting unloaded anchor chunks.

`set_pitch`, `air_supply`, `set_air_supply` and `navigation_state` follow at
offsets 512, 520, 528 and 536. Require `EntitiesExtension::NativeMotion`.
Pitch is finite degrees (mob only), clamped to [-90, 90]. Air is a living
entity's signed supply (players use their native 0–300 breath counter).
Navigation returns a `NavigationState` with the native done, path_found,
can_reach, stuck and idle booleans; an asynchronous request may be non-idle
before a path exists. Invalid handles or unsupported entity types return false.

`is_projectile` at offset 544 identifies a native projectile independently
of its owner. Require `EntitiesExtension::ProjectileIdentity`.

The `*` selector on `on_damage_accepted` observes accepted damage globally,
including players and vanilla mobs. The SDK exposes it as
`Entities::on_any_damage_accepted`. The damage-source query is valid during
the borrowed callback.

`EntitiesExtension::CombatRandom` exposes bounded integer, unit float and
standard normal draws from the entity's native combat stream. Use the calls
at gameplay decisions that need RNG. The standard normal draw shares the
same stream and retains the cached sample between calls.

`on_damage_accepted` at offset 552 registers a non-vetoing per-mob
observer after an accepted native living hit, including absorbed hits, with
the pre-mitigation amount, health loss, absorbed amount and scoped damage
source. Pass `minecraft:player` to observe the same accepted damage event on
players. Each mod can register one player observer. Require `EntitiesExtension::DamageAccepted`.

`drop_damage_loot` at offset 560 rolls a native entity loot table using the
current scoped damage source, victim, position, damage type and attacker luck.
Returns true only if a nonempty stack was dropped. Require
`EntitiesExtension::DamageLoot`.

`previous_position` at offset 568 reads the native last movement-tick
position. Require `EntitiesExtension::PreviousPosition`.

`on_damage_observed` at offset 576 registers a read-only attempted-hit
observer before the native invulnerability and hurt-cooldown checks, with
the original source scope. Require `EntitiesExtension::DamageObserved`.

`on_damage_rejected` at offset 584 registers a non-vetoing per-mob observer
when native living damage returns false, including immunity, cancellation and
hit cooldown. The callback receives the original amount and scoped source;
it runs before the damage call returns. Require `EntitiesExtension::DamageRejected`.
`EntitiesV1::perception_state` (offset 592) reports the native invisibility flag,
projectile classification (including projectiles without a resolved owner),
entity age in ticks and previous position. Require
`EntitiesExtension::PerceptionState` before using it.

`EntitiesV1::player_activity` (offset 616) reads a player's native burning,
sprinting and active block destruction flags in one `PlayerActivity` snapshot.
Mining uses the server's active mining flag, not a swing animation or a completed
break event. The query returns false for non-players or null handles/outputs.
Require `EntitiesExtension::PlayerActivity`; `Entity::player_activity()` returns
`None` if the query is unavailable or the entity is not a player.

`EntitiesV1::teleport_with_passengers` (offset 648) moves a vehicle in its
current world and corrects each passenger to its existing seat. Require
`EntitiesExtension::MountedTeleport` and check destination clearance before
calling. The host sends a native absolute position to trackers and an immediate
companion snap, with an optional client-side portal trail. The synchronous
callback runs after those packets and before passenger corrections and receives
the vehicle's silent flag for audio. Invalid or unmounted vehicles return false.

| Interface extension | Operation | Contract |
| --- | --- | --- |
| `moddedmc:entities` v1 (offset 656) | `discard_journaled(world, entity, key, expected_present, expected, ctx, plan)` | During the serial world tick, transfer ownership of a saved root entity to a registered saved-data inventory and discard the entity without drops. The pure synchronous planner receives the complete canonical saved entity NBT and emits exactly one replacement archive value at sink key zero; it owns item accounting and must not write world or inventory state. The expected archive value must match the durable preimage (absence is distinct from empty bytes). Players, mounted entities and roots with passengers are rejected. False means no decision committed; failure after the decision requires restart recovery. On success the archive already holds the replacement: do not credit it again. Require `EntitiesExtension::JournaledDiscard` and use `Entity::discard_journaled`. Legacy `discard` remains live-only. |

A mod may register one legacy menu kind and one managed menu kind together.
Their callbacks are independent. The v1 action registration attaches to the
most recently registered kind; register each action immediately after its kind.

`Managed::register` registers the change, deferred action, validity,
insertion predicate and quick-move routing callbacks. `Managed::open`
combines controls and validity; it copies the immutable context. Unlike
legacy views, all managed viewers share the same access permissions.
The initializer reads the backing record only when creating the first view.
Return false if the access permissions supplied at open no longer match
that record. Control positions must be identical in all live views.

The insertion predicate receives context, slot index and candidate stack NBT.
The routing callback receives context and stack NBT and returns a bit mask
of eligible destination menu slots (bits 0–53), with bit 63 allowing
fallback to the other player inventory section. Taking, insertion and
quick moves still obey shared permissions. These callbacks are read-only.

`ManagedChange::commit_external` invokes a synchronous backing-record
write under the inventory transaction lock. Return true only if the write
committed, and false only if the backing record remains unchanged.
Use an identity-bound compare-and-write for block entities. The saved-data
commit remains available through `ManagedChange::change`.
`ManagedChange::commit_block_entity` combines the external menu transaction
with the loaded block entity's state/incarnation/NBT CAS. Bind the view to the
original block entity incarnation and any resident generation; on each click,
compare the current record's decoded slots with `Change::before_slots`, then
encode the proposed complete record and pass the current snapshot to this helper.
Unloaded, replaced or concurrently modified block entities reject the transaction.
On hosts with managed block checkpoint support, a native menu player checkpoint
and the complete loaded backing cell are committed in the same durable transfer
journal through this helper (also through a single `world.compare_entity` call
inside `commit_external`). The cell and player preimages must be checkpointable
and share a save root. A rejected decision leaves both inventories unchanged;
an interrupted committed decision is recovered before admission. Do not write
the backing record separately or perform another backing CAS in the same callback.
Outside a native menu checkpoint, the existing live compare behavior is retained.
For multi-cell backing storage, call `MultiEntityCas::compare` or
`MultiEntityArchiveCas::compare_archive` once inside
`ManagedChange::commit_external`. On hosts with managed multi-cell checkpoint
support, the same decision includes the proposed player inventory and cursor
image, all changed cells and, when supplied, the changed archive. Unchanged
cells guard the decision. The player and cells must share a save root;
repeated or stale commits are rejected. Older hosts reject this nested call.
The caller accounts for resources across every backing record.
`Managed::mutate` accepts a world, kind, inventory ID, complete replacement
slot NBT and access arrays, and a synchronous persistence closure. It
serializes with clicks and updates shared state only after successful
persistence, including when there are no viewers. Controls must remain
nontransferable. Viewers receive the replacement in their normal screen
updates; a click against stale projected slots/access is rejected and
resynchronized. Call mutate from deferred actions or world hooks, never
from a change, predicate, initializer, or validity callback. Release mod
record locks before calling menu operations; acquire them inside the
persistence closure. Managed views do not support legacy restore_matching.

On hosts with the durable native menu checkpoint implementation (#407),
`Change::commit` jointly journals the exact native inventory trial, player
inventory (including equipment), held cursor, and archive overflow before
publishing the click. The archive key is host-owned and fenced against
ordinary writes while a committed checkpoint awaits player recovery.
Recovery verifies the player-file lineage and exact preimage or after-image,
then retires the checkpoint; repeating recovery cannot transfer the stack
again. Player-only edits in these menus use the same checkpoint machinery.
The mod must still check the exact native preimage against its current record,
hold its backing-record lock across validation and commit, and include all
overflow in its proposed archive value.

Native-menu slot throws and outside-window cursor throws use the same saved-data
checkpoint. The host decides one entity UUID, exact native stack, dimension and
position before committing the source. After the player file acknowledges that
decision, retirement atomically transfers ownership to a pending publication.
The entity record is fenced from activation, pickup and merging until its region
write is durably acknowledged and the pending publication is retired. Recovery
reuses the same UUID and record rather than generating another entity. Once
published, the item follows ordinary world-entity persistence rules.
Full-inventory closes still retain the cursor rather than spilling an unjournaled
entity. `ManagedChange::commit_external` retains its live compare-and-write
semantics and cannot commit world drops. On a persistent player in the shared
save root, a successful callback that has not already acknowledged a combined
durable transfer journals the exact player inventory and cursor before the
host publishes the click. Recovery settles that player image exactly once,
without calling the mod again. The boolean callback does not identify a
durable backing participant: a crash during the callback or before the
player decision is recorded, or a separately lost backing record, can still
split item ownership. Full cross-owner durability requires an acknowledged
combined transaction. Independent save roots and nonpersistent players
retain the legacy behavior.

The host's internal transfer journal extends the same save-global archive with
checksummed, bounded exact before/after images of persistent player UUIDs,
entity UUIDs, dimension/block positions, and archive keys. Archive edits and
the commit decision share one atomic replacement. External storage adapters
must hold mutation fences, durably establish preimages before commit, and
acknowledge exact after-images before retirement. Recovery rejects conflicting
images and skips already applied edits. Adapter callbacks must not reenter
saved-data operations while the archive lock is held. This is a journal
foundation, not an advertised crash-durable cross-file ABI: live player,
block, and entity persistence adapters and startup replay are still required.

`moddedmc:block_output` v1 (SDK `block_output::require`) journals one
complete loaded custom-cell state/NBT transition, an optional registered
archive exact preimage/replacement, and one saved native item stack.
The cell and archive are debited before the preselected entity record can
enter the durable publication queue; restarting replays the same identity.
The call rejects stale cells, unloaded participants, invalid stacks and
cancellable external spawn handlers. Successful calls may publish the item
on a later tick. The mod owns accounting inside its opaque archive.

The append-only `protect` callback in the same table reserves the registering
mod's custom block states for journal-only transitions. Ordinary native cell
writes and piston movement are refused; break and explosion paths delegate
to the owning mod before ordinary drops. The callback returns true only
after the exact cell transition is durably committed; false retains the cell.
The SDK requires the appended field with `require_protection`.

| Appended field | Contract |
| --- | --- |
| `break_drops(world, cell, stacks, count)` | Atomically removes an exact loaded custom block entity and queues up to 64 saved native item stacks at the block position, each with its own durable UUID. The destination state must differ and have no block entity. The mod owns accounting for the contents and any block item; do not spawn or debit them separately. A zero-length list removes the cell without drops. Stale, invalid, unavailable or contended inputs reject before commit; committed pending decisions require restart recovery. Use `BlockOutputs::require_break_drops` and `break_drops` in an opted-in protected break callback. Ordinary breaks and the single-item output API retain their existing behavior. |
| `item_at(world, cell, stack, position, velocity)` | Replaces the exact loaded block entity and journals one item at explicit loaded coordinates with the supplied initial velocity. Use `block_output::require_positioned()`. On success the journal owns the item and may publish it later. |

`tests/scenarios/abi-inventory-menu.txt` exercises taking and quick moves,
two viewers, rejected changes, and equipment restoration with overflow.
`tests/scenarios/abi-inventory-actions.txt` exercises matching-slot restoration
and opening another view from controls using vanilla menu packets.

## Persistent nonliving actors (`moddedmc:native_entities` v1)

Require the interface in `Mod::start` and use `Actors::register` to register
one actor kind per native mod. `Actors::spawn` creates a stock
`minecraft:interaction` carrier in a loaded chunk with the given width,
height, position, UUID and opaque state. Use a stable nonzero UUID to identify
an actor across saves. Spawn rejects an already loaded UUID.

| Extension | Operation | Contract |
| --- | --- | --- |
| Journaled spawn (appended at byte 128, after `set_data_journaled`) | `spawn_journaled(settings, player, slots, count, archive, block)` | Require `Actors::require_journaled_spawn()`. Select exactly one source via `SpawnSource`: player main/offhand slot debits, a registered persisted archive preimage and replacement, or a mod block entity preimage and replacement. The actor UUID must be new and its nonempty opaque payload must account for the removed inventory. The host journals the exact source and full actor record, retires the debit before publishing the actor, and recovers the same UUID after a restart. False means no decision was committed; after a committed decision an incomplete apply requires recovery. A true result may precede the actor's Loaded event. Never repeat the spawn or separately debit the source. Legacy spawn remains live-only. |
| Item spawn conversion (appended at byte 136) | `on_item_spawn(reg, width, height, physics, plan)` | Require `Actors::require_item_spawn()`; register after the actor kind. The pure planner receives the complete canonical saved stack of a newly spawned item in the mod's namespace. Return false to retain the item, or true and emit one nonempty actor payload at sink key zero accounting for the entire stack. The replacement preserves UUID, entity ID, position and velocity; the original is published if actor preparation or spawn fails. Empty, aged and infinite-pickup-delay items are excluded, as are silent publications and chunk restores. The planner must not mutate world state or debit the drop. This is live spawn replacement, not an independent crash-atomic transaction. |
| Seat policies (appended at byte 144) | `seat_policies(actor, entries, count)` | Require `Actors::require_seat_policies()`. Stable seat admission, yaw and floor-search policies. |
| Struck region (appended at byte 152) | `on_damage_region(reg, callback)` | Require `Actors::require_damage_region()` before registering damage. The event extends source-aware damage with the exact zero-based region selected by the engine, or -1 when no multipart region was selected (SDK `None`). Older callback prefixes and registration functions are unchanged. |
| Exact player spawn (appended at byte 160) | `spawn_player_journaled(settings, player, slots, count)` | Require `Actors::require_player_journaled_spawn()`. Compare 1 to 41 distinct physical slots, including armor, against their complete saved stack images. Journal their replacements together with one persistent native actor. This permits component and durability changes alongside an inventory debit. Call outside borrowed hand use with an exact loaded player and a new actor UUID. A true result can precede publication. Recovery publishes the same actor once after the durable decision. The caller owns the resource accounting in the payload and slot replacements. |
| Horizontal actor visual (appended at byte 168) | `show_horizontal(actor, visual, face_down)` | Require `Actors::require_horizontal_visual()` to display a horizontal model while retaining native collision and identity. |
| Persistent dismount (appended at byte 176) | `dismount_persistent(world, actor, passenger_id, expected_payload)` | Require `Actors::require_persistent_dismount()`. Call from the serial world tick on a root actor with an exact saved payload and a persistent living direct passenger without riders of its own. The stable seat must have a configured dismount offset and floor search disabled. The vehicle and destination entity chunks must be active. The host honors cancellation, checks the native position and exact saved tree, and can retire one provable prior standalone passenger record in the same dimension, including from a dormant chunk. It journals the saved edits before changing ownership and publishes the live unlink after the writes are durable. False means no decision committed. A committed apply failure stops the server for startup replay. Use the ordinary dismount for player riders. |

Actor events borrow the world and actor. The host delivers `Loaded` when a
carrier joins the world, `Tick` after the world's parallel entity workers
have joined, and
`Used` with the acting player on a right click. Return true from `Used` to
consume the use. `Unloaded` follows a chunk unload and leaves the saved actor
available. `Removed` follows permanent removal. The state is still readable
in both callbacks. The other phases ignore the callback's return value.

For held-item interactions, register `Interaction::on_use_actor` after
`Actors::register` and require the `ActorUse` extension at startup. The
borrowed target is the actor and the held stack is the actual clicked hand,
including offhand, empty stacks and creative state. Non-pass results prevent
the legacy `Used` event; existing mods without this hook are unchanged.
`Actors::data(entity)` and `Actors::set_data(entity, bytes)` expose the same
saved actor payload to this callback without needing a lifecycle event.

The combat extension appends `on_damage` at byte 104. `Actors::require_combat` lets a mod register
`Actors::on_damage` after registering its actor kind. Only opted-in actors are
eligible for projectile collision; ordinary interaction entities remain
unchanged. The callback receives the borrowed actor, world, direct source,
causing entity, optional impact position, positive damage amount and native
damage death-message id. Return true only for accepted damage. The mod owns
health, immunity, persistence and destruction (discarding an actor delivers
the existing permanent-removal event). Avoid recursively damaging the same
actor from its own callbacks.

The source-aware extension appends `on_damage_details` after the original
combat prefix. `Actors::require_damage_details` selects this callback during
`Actors::on_damage` registration. Its event retains the original prefix and
adds the namespaced damage registry key and the native actor tick counter
(signed 32-bit). Existing callbacks still receive the original event unchanged.
The new SDK fields are absent on legacy callbacks; callers requiring registry
identity must require the extension rather than infer it from a message ID.

The region-aware extension additionally retains the region index selected by
native melee, damaging projectile or multipart explosion collision. It is
an index in the actor's published multipart region order, not an index inferred
from the damage source position. Ordinary damage without a region remains
unclassified. Existing registrations still receive their original event type.

Opted-in actors may use `Mobs::set_multipart_regions` to publish origin-relative
hitboxes. `Mobs::step_controlled_projectile_contact` selects the first
intersected region before blocking terrain and returns the actor ID, region
index and multiplier; callers must explicitly accept actors in their filter.
The region index lets a mod distinguish damage destinations even when their
multipliers are identical. Prior controlled sweeps remain living-only.

Use `Actor::data` and `Actor::set_data` to read and replace up to 64 KiB of
opaque bytes. The carrier saves this data with the entity. It stays nonliving
and the host applies no gravity. Set `Spawn::physics` to enable collision for
movement that the mod applies through `actor.entity`.
Physical native actors whose kind registers a damage callback participate in
native explosion exposure, damage and knockback. Vanilla interaction entities
and actors spawned with `physics: false` remain explosion immune.

`moddedmc:item_transfer_hooks` v1 (SDK `player_transactions::require_transfer_hooks`)

registers synchronous pickup and block-pick handlers. Pickup is offered before
native inventory insertion, including when the inventory is full, after the
pickup delay and plugin cancellation checks. Returning true suppresses native
insertion for that contact, including a partial transfer. A false result must
leave the source unchanged. Survival block pick is offered only if vanilla
cannot find the requested stack in the inventory. Handles and complete stack
NBT are borrowed for the call. Registration is staged with the owning mod;
the legacy hooks do not themselves transfer or persist any items.

| Interface | Appended function | Contract |
| --- | --- | --- |
| `moddedmc:item_transfer_hooks` v1 extension | `on_journaled_pickup(reg, callback)` | Opt-in read-only proposal returning a registered saved-data stack key or zero to decline. The host compares the exact offered stack and destination preimage, debits the entire ground entity and credits the destination in one durable journal decision. Initialize and durably save the key first (empty bytes for an empty slot). Nonmatching components, insufficient capacity, stale images and unavailable checkpoints reject without a debit. A committed but incomplete apply requires restart recovery. Read the destination after success; never increment it or mutate the source separately. Require `player_transactions::require_journaled_pickup_hooks()`. Legacy arbitrary pickup callbacks and direct player-slot insertion are not covered by this extension. |
| `moddedmc:item_transfer_hooks` v1 extension | `on_block_pick_journaled(reg, callback)` | One exact archive debit and player inventory edit through the host's durable transfer journal. Register via `TransferHooks::on_block_pick_journaled` and submit the plan through `BlockPickTransaction::compare` without independent writes. |

The appended `on_block_pick_journaled` registration accepts a planner callback
with a host-owned `BlockPickTransaction`. The planner may read its archive and
player snapshot, then submit one `ArchiveEdit` through `BlockPickTransaction::compare`.
The edit must guard the current selected hotbar slot, place the exact picked
stack in its destination hotbar slot and include the archive's exact present
preimage and replacement. The host rejects cursor and dropped-item participants,
armor/offhand edits, stale selections, malformed stacks and repeated commits.
It writes the durable archive/player decision before publishing the new player
image. A pending committed decision is completed by restart recovery. The
planner must not mutate the archive, player or any other owner independently;
callbacks that do so should continue using the legacy live-only registration.

`moddedmc:archive_item_transfer` v1 (SDK `player_transactions::require_archive_transfers`)
provides an exact archive read, a coherent player snapshot (41 physical slots,
cursor and selected hotbar slot), and a journaled compare-and-replace. Compare
accepts a registered saved-data key, exact old and new archive bytes, optional
slot/cursor/selection edits and an optional live dropped-item UUID and exact
stack debit. Empty stack bytes mean absence; archive absence is separately
represented. Unchanged slots may guard carrier identity. The host persists the
decision before applying the live changes, rejects contention and stale
preimages, and fails closed if a committed decision requires recovery.
The mod remains responsible for accounting within its opaque archive.
For plain player-slot transfers, `Transactions::compare_archive` offers the
same durable protocol with the original main/offhand slot limits. Supply the
actual registered archive key and complete pre/post images; do not separately
write that archive. The host cannot journal arbitrary caller-owned memory or
files from the legacy slot-only compare signature. Such mods must move their
durable inventory into registered saved data (or use the actor transfer
interface for native actors) and submit both owners in one call.
Version 5 (`player_transactions::require_archive_placement_transfers`) adds
a player-initiated placement variant. It applies final player permission and
spawn protection, compares the exact loaded replaceable state without a
block entity, and checks the candidate's native entity obstruction within
the cell checkpoint before journal settlement. A rejected placement leaves
the inventory, cell and archive untouched.

Version 2 (`player_transactions::require_archive_cell_transfers`) adds
a complete loaded block cell transition alongside the archive and player.
Compare the existing state, incarnation and full custom entity NBT (or
zero incarnation and absent NBT for an entity-free cell), and supply
the destination state and optional complete custom entity NBT. This
version rejects a simultaneous dropped-item debit, vanilla block entities,
unloaded cells and external plugin block data. State and entity images
are persisted together, using stable state names and properties for
startup recovery. The host emits block-change notifications after releasing
the player and block fences; the caller owns item accounting and placement
permissions.

### `moddedmc:private_containers`

Version 1 registers one synchronous native chest-cart/item-frame provider per
mod. Proposals are read-only and run before entity publication; an accepting
provider reserves the native source and its persistent owner namespace without
changing the entity type or UUID. The source is canonical named-root NBT:
`LootTable` and `LootTableSeed` for carts, or `Item` for frames.
`inspect(entity, owner, sink)` copies the immutable source only for a matching
owner, with the family as sink key. Use the existing entity UUID and runtime ID
to distinguish a persistent identity from a particular loaded incarnation.

The use, damage and viewer callbacks are dispatched to the reserved owner.
Returning true from frame use permits native rotation; returning true from damage allows
native destruction without releasing the reserved reference loot. A frame
viewer callback controls whether that viewer sees the reference item, not
whether a claim exists. Callbacks must not independently publish private loot
and mutate its archive; use the existing durable archive transaction authority.
Without a provider, reserved loot fails closed rather than falling back to a
vanilla shared inventory.

The appended `claim_drops` at byte 24 (32-byte v1 table) accepts a live
reserved frame, its owner namespace, exact canonical source NBT, saved stack
outputs, and a registered archive compare-and-replace from that namespace.
It requires a unique loaded entity UUID, fences the entity and world,
checkpoints the unchanged reserved source, and commits the archive and output
UUIDs through the durable drop journal. It never consumes the reference item;
other viewers retain their own claim. An invalid or stale source fails without
publishing outputs. Do not publish the same drops separately.

### `moddedmc:archive_drops`

SDK `block_output::require_archive_drops()` exposes `spawn` at byte 8 in
the 16-byte v1 table. Compare the complete registered archive preimage
with a changed replacement and queue up to 64 exact saved item stacks at
an explicit loaded world position. An absent archive preimage can start
a claim. A claim with zero outputs is valid. An optional source guard
requires a loaded custom block entity with the same runtime state,
incarnation, and complete saved NBT. The host holds its fences through
the archive decision. The source cell stays unchanged.

The archive and all output UUIDs share one durable decision. The journal
owns the output records until retirement and the durable publisher owns
them until each entity record is acknowledged. A failed admission leaves
the archive and all outputs uncommitted. A committed pending decision
requires startup recovery. Callers account for the exact item IDs,
components and counts in the opaque claim and must not independently
write the replacement or spawn any of the outputs.

Version 2 preserves the v1 prefix and adds `discard` at byte 16 (24-byte
table; SDK `block_output::require_archive_discard()`). Its synchronous
planner receives the exact saved root entity NBT and returns a replacement
archive plus up to 64 exact stacks, emitted at sink keys 0 and 1..N.
The actor drop extension appends `discard_actor` at byte 24. Use
`block_output::require_actor_discard_drop()` and run `discard` on the serial
world tick. The root's exact native payload is compared before journaled
removal and publication of one saved item stack, using its current position.
The serial world tick must own a live, uniquely indexed root without
passengers. The host journals the archive change, root removal and deferred
drop records together; outputs cannot publish before source retirement.
The planner must be pure, and the caller must account for every output.

Native deferred container conversion on the engine revision supporting
single-slot sources additionally admits unopened decorated pots and untouched
suspicious sand/gravel with a nonempty loot table, empty item slot and no
prior brush progress. The existing proposal callback and source/seed CAS
are unchanged. A mod must register its own destination and interaction
handler; an unsupported destination remains vanilla.

`moddedmc:actor_transaction` v3 appends `compare_player` to journal exact physical player-slot edits and an exact actor payload replacement outside staged hand use. Both this operation and `compare_publish` preserve serialized rider trees across the transaction. The host holds entity mutation fences on the tree through checkpoint and publication.

### `moddedmc:staged_actor_spawn`

`moddedmc:staged_actor_spawn` v1 (SDK `native_entity::require_staged_actor_spawn`)
provides `compare_spawn(settings, player, stack, expected, replacement)` at
byte 8 in a 16-byte table. It identifies the active main or offhand slot
from the borrowed item-use stack handle. The complete expected stack must
match both the staged copy and the live inventory. The nonempty replacement
preserves the item ID and count and may be identical in creative mode.
Nested, already committed, stale and unavailable callbacks are rejected.
The player checkpoint and actor publication share one durable decision.
The host mirrors the committed stack into the callback and queues the
actor for publication after retirement. Use a fresh actor UUID per action
and perform any associated effects only after success. False leaves the
stack and actor uncommitted. A committed pending decision requires startup
recovery. This interface leaves reload and item-use control to the caller.

The appended `debit_spawn(settings, player, stack, expected)` at byte 16
uses the same protocol for item use and admitted item-on-block callbacks, and spends exactly one item. Creative players retain
the stack. A committed use increments the native item's use statistic. Require
the suffix with `native_entity::require_staged_actor_debit()`.

### `moddedmc:journaled_projectile_launch`

`compare_hand(world, player, stack, expected, replacement, shots, count)` replaces the exact active hand image during staged item use and durably queues 1–64 leased native arrows, snowballs or fireballs owned by that player. Each shot specifies a fresh UUID, a loaded in-bounds position and finite motion with each component within ±10 blocks/tick so native reload preserves it. A nonempty replacement keeps the same item and count. An empty replacement removes a single-item stack in survival. Damageable items must be at their last point of durability and eligible to break. Creative permits an unchanged nonempty stack. False means no committed decision. True means the hand edit and every UUID are committed, and publication can follow asynchronously. Resolve by UUID and renew the ordinary three-tick lease. The mod owns its flight state and any restart reconciliation. Unowned and arbitrary vanilla projectiles are outside this contract. Require `projectile_world::require_journaled_launch()`.
Version 2 (SDK `native_entity::require_staged_actor_pair`) provides
`compare_spawn_pair` at byte 8 in a 16-byte table. It applies the same staged
preimage checks and commits two distinct native actor UUIDs in the same
decision as the stack. Both target chunks must be loaded in the same server
save, and the first actor must be in the player's current world. An unchanged
replacement is allowed for a durability attempt that caused no wear. For a
non-creative player, an empty replacement is allowed when the expected stack
contains one item at its last point of durability. Each actor is published
from the journal after retirement, including after recovery.

### Controlled projectile persistence (`moddedmc:projectile_state` v1)

`moddedmc:projectile_state` v1 is available through
`projectile_world::require_state()`. Register a resume callback against the
mod's ID before worlds open. Native carriers save the mod ID and up to 4096
opaque bytes alongside their owner UUID, position, motion, and controlled
lease. The host calls the callback at the first native tick after admission
or loading, and the mod must then renew the lease through the ordinary
controlled step. Replace flight bytes with `set_state` after each surviving
step. An unclaimed lease expires as usual.

`spawn` admits a native arrow, snowball or fireball with initial state and an
optional owner. `compare_hand` journals the exact staged player hand edit
and complete native records for up to 255 carriers in the same chunk.
The journal assigns fresh UUIDs and publishes the batch together after the
stack edit settles, so its carriers begin native ticking together.
An empty replacement consumes the last item when its durability breaks.
The caller emits launch effects after success. Mob and dispenser spawns
participate in normal native saves.

### Journaled launch (`moddedmc:journaled_projectile_launch` v1)

The interface is available through
`projectile_world::require_journaled_launch()`. Its original `compare_hand`
takes caller-assigned projectile UUIDs and standard native flight data. The
caller resolves the published UUIDs and renews their controlled leases.

Version 2 retains the v1 prefix and adds `consume_hand` at byte 16.
`projectile_world::require_journaled_vanilla_launch()` compares an exact
staged hand image and consumes the requested number of items on survival
players. Creative players keep the compared stack. The decision queues a
fresh player-owned vanilla projectile with ordinary native gravity and hit
behavior. A bounded named-root entity data value may be installed before
publication. The destination must be loaded and the kind must support
publication from its default native factory. Position, motion, and ownership
must be saveable. The host refuses the decision if a spawn plugin could veto
the result. The appearance of the projectile is asynchronous, after the
source checkpoint is durable.

Version 3 retains the earlier prefixes and adds
`consume_hand_with_display`. Require it with
`projectile_world::require_journaled_item_launch()`. It admits the native
Snowball carrier only and uses a one-count copy of the same exact compared
hand image as the stock flight display. The Item field survives native
save and does not add a pickup, a second item payment, or any hit authority.

### `moddedmc:managed_mob_transactions`

Require `inventory_menu::require_managed_mob_transactions()`. Version 1
has a 16-byte table with `commit` at byte 8. Within a managed menu callback,
commit the opaque registered mob state and the host's proposed player
inventory and cursor checkpoint as one durable decision. The 72-byte
`ManagedMobStateEdit` carries the mob UUID, exact position, expected state
and replacement state at offsets 0, 16, 40 and 56 respectively.
The mob must be alive, registered to the menu's namespace, present in the
same world and uniquely indexed as a root entity. Its state and position
must still match. Unavailable checkpoints, stale state, unchanged state,
world drops and repeated commits are rejected. The mod validates menu
ownership, the backing slot mapping and opaque state accounting; the
host validates the proposed menu transfer and journals the exact player
and entity images before publishing either. False means no decision was
committed; incomplete committed decisions require startup recovery.

`moddedmc:actor_transaction` v1 is a separate named interface; require it
with `native_entity::require_transactions()`. It compares the actor's full
UUID (a borrowed 16-byte array in the C ABI), optional opaque payload, up to 32 distinct namespaced saved compounds
(the same keys used by `Entity::data`) and optionally up to 37 exact physical
player slots in one live operation. Absent compounds are represented by empty
bytes; a payload can itself be empty. Compounds are compared as complete NBT,
including item components, and each is limited to 64 KiB. The reserved
`moddedmc` namespace is not writable through this operation.

Pass no player and no slots for an actor-only commit, including inside a
managed-menu commit callback. Player slot edits use the same exact-stack
validation and client synchronization as `player_item_transaction`; calls
from a staged held-stack interaction must defer to a context where the
player inventory is not borrowed. Invalid or stale inputs, actor removal
observed before commit, or lock contention return false without applying
the edits. The mod owns accounting inside its opaque compounds.
Version 2 (`native_entity::require_block_transactions()` and
`Transactions::compare_with_block`) additionally coordinates one loaded custom
block entity, using the same position, state, incarnation and complete saved
NBT guards as `player_item_transaction`. A stale block, actor or player
preimage rejects the entire transaction. The v1 signature remains available.
Actor, player and optional custom block participants flush exact preimages
and journal the decision before publishing changes, including the
player/cursor image of a managed-menu actor commit. The block journal
identifies a cell by dimension and coordinates, and stores the stable block
name/properties and complete entity NBT. Unavailable saves, ambiguous
identities, unloaded block entities, external plugin block data and
contended checkpoints reject the operation. A committed incomplete
decision stops the host for startup recovery. Spawn-once and unloaded-actor
ownership are not provided by this interface.

Version 3 appends `compare_publish` to the v2 table (offset 16, size 24 on
64-bit hosts). Require it with `native_entity::require_actor_publication()`.
Compare a native interaction actor's exact UUID and opaque payload and one
registered archive preimage, then replace both and queue 1–64 native actor
outputs in the same durable journal decision. All outputs have fresh distinct
UUIDs, nonempty payloads, registered kinds and loaded positions in the same
world. Source admission retains the root-entity restrictions above (no
vehicle or serialized passengers). This covers custom projectile actors and
their machine index, not arbitrary vanilla projectile types. Output records
are deferred until retirement and published exactly once by UUID; callers
must not separately spawn outputs or write either source.

`Actors::require_visual` checks the visual extension. `Actor::show_sleeping`
attaches a stock mannequin or skeleton to an actor.
The model follows the actor with the supplied offset, and Java right-clicks on
the model are routed to the actor after the normal reach checks. The model
disappears with the actor and is recreated by the mod on `Loaded`.
`Actors::player_profile` captures the player's profile for the mannequin,
including available signed skin properties, visible skin layers, and the
main arm. The visual also accepts
saved item stacks for both hands and the four armor slots.

`Actors::require_horizontal_visual` checks the appended
`Actor::show_horizontal` operation. Use it for an unsaved mannequin or
skeleton that lies face up or face down. The companion applies the rotation
to the tracked visual model, including equipment. The owning actor retains
the original physics and interaction behavior.

`Actors::require_seats` checks the appended native actor seating extension.
`Actor::configure_seats` takes 1–512 yaw-relative seat offsets and up to 512
ordered dismount candidates, all finite and within 64 blocks per axis.
The seat count is a hard passenger limit, including forced mounts. Dismount
candidates are checked against the world by Pumpkin before use. Reapply the
configuration in `Loaded`; it is not part of the saved opaque actor payload.
Riders keep their indices when other passengers mount or dismount.
Saved non-player passengers also retain their indices when loaded; a removed
seat in a new layout is reassigned to the first free index. Player sessions
and the layout itself are managed separately from nested passenger NBT.
`Actor::mount_seat` selects an explicit vacant index (occupied and out-of-range
indices are rejected), while ordinary mounting uses the first vacant index.
`Actor::passenger_seat` returns the assigned index for a direct passenger.
`Actor::switch_seat` moves a mounted rider to a vacant seat without reordering
passengers. `Actor::set_seat_dismounts` accepts one exact yaw-relative point per
seat (or an empty slice to clear it); the host uses it if the standing rider's
bounding box is collision-free and inside the world border, otherwise it uses
the ordinary safe dismount candidates and vanilla fallback.
`Actor::clicked_hit` (also `Actors::clicked_hit(entity)` in held-item
callbacks) returns the finite client hit coordinates relative to the actor's
origin in world axes, before yaw rotation. It returns none outside the
positioned interaction, including interactions without a hit vector.

`tests/scenarios/abi-native-entity.txt` covers use, chunk unload and load,
clean restart, the two stock models, and permanent removal.

## Player actions (`moddedmc:player_actions` v1)

The optional Fabric companion advertises semantic key actions. Require this named
table in `Mod::start` to stage actions before worlds load. Its original C prefix is two
pointer-sized fields: `size: usize` (offset 0) and
`add(Reg, Str id, Str translation, Str default_key, u8 phases, PlayerActionCallback) -> i32`
(offset 8, prefix size 16 on 64-bit). The appended
`subscribe(Reg, Str id, u8 phases, PlayerActionCallback) -> i32` is at offset 16
(prefix size 24 on 64-bit). The appended
`add_target(Reg, Str id, Str translation, Str default_key, u8 phases, TargetActionCallback) -> i32`
is at offset 24 (table size 32 on 64-bit). Registration copies the strings; duplicate custom ids are
rejected and definitions become visible only after successful mod registration.
The callback is `unsafe extern "C" fn(WorldRef, EntityRef, Str id, u8 phase)`.
All handles and the id are borrowed for the call. The phase mask selects
pressed (1), held (2), and released (4); the callback receives one phase at a time.
The Rust SDK exposes `player_actions::require` and `PlayerActions::add`.
Use a single Rust callback per mod and dispatch by action id.

`PlayerActions::require_target` checks the appended field; `add_target` registers
a rebindable action that requires an entity under the client crosshair.
Its callback is `unsafe extern "C" fn(WorldRef, EntityRef player, EntityRef target, Str id, u8 phase)`.
Both entity handles are borrowed. The server resolves the id and UUID in the
player's world and checks alive status, authoritative entity interaction range
and unobstructed line of sight before invoking the registering mod. The mod
still checks gameplay-specific authorization.

`PlayerActions::require_mounted` checks the appended field. Subscribe with
`PlayerActions::subscribe` and the SDK constants for `moddedmc:mounted_attack`,
`moddedmc:mounted_use` (pressed, held, released), and
`moddedmc:double_tap/forward`, `moddedmc:double_tap/back`,
`moddedmc:double_tap/left`, `moddedmc:double_tap/right` (pressed only).
Each registered mod may subscribe once to each built-in; callbacks are dispatched
to every subscriber of the requested phase. Direction is encoded in the id to
preserve the existing callback signature. Mounted inputs use the player's
current vanilla key mappings and do not create additional controls. Attack and
use are intercepted while the host confirms that the player rides a mod mob;
movement keys still steer normally. Double taps require two rising edges on
the same key less than 300 ms apart. Input state resets when the mount changes.

Use namespaced action ids, translation keys and Minecraft key names such as
`key.keyboard.r`, `key.keyboard.unknown` (unbound), `ctrl+key.keyboard.4`, or `alt+key.keyboard.z`. The modifier is required in addition to the rebindable base key.
The companion creates rebindable controls grouped by action namespace and stores
the chosen keys locally. Stock clients do not receive or send action packets.
An untargeted pressed-only action can use `moddedmc:shift_scroll/<item_model>/<+|->`.
The companion sends the matching action and consumes vertical scroll when the
player holds the item model in the main hand and sneaks outside a screen.
The server callback must verify the held item's identity and the player's sneak state.

An action namespace can ship `assets/<namespace>/lang/en_us.json` with its
translation keys and category label `key.category.moddedmc.actions.<namespace>`.
A pressed-only, untargeted action can use
`moddedmc:inventory_button/<x>/<y>/<creative-x>/<creative-y>` as its default key.
The offsets are relative to the survival or creative inventory and each is in
the range -1024 through 1024. The catalog uses the same input packet as a key.
Ship both sprites at
`assets/<namespace>/textures/gui/sprites/inventory_button/<action>.png` and
`assets/<namespace>/textures/gui/sprites/inventory_button/<action>_highlighted.png`.
Mods must still validate gameplay conditions such as ownership, cooldown and riding.

Configuration capability bit 2 on `moddedmc:negotiate` enables the play channel
`moddedmc:player_actions`. Its protocol is version 1: client requests the
catalog with bytes [1,0] on join; server replies [1,1], a big-endian u16 count,
then each entry's id, translation and key as u8 byte lengths followed by UTF-8,
then its u8 phase mask. Client input is [1,2,phase,id-byte-length,id bytes].
Subscribed built-ins appear once in the catalog with key `moddedmc:mounted`,
translation equal to their id and the union of subscribed phases. A companion
queries a newly observed vehicle with [1,3,vehicle-id:i32 BE]. The host replies
[1,4,vehicle-id:i32 BE,confirmed:u8] (1 only if that vehicle is the player's
current registered mod mob). The companion requires a matching local vehicle
and confirmation before intercepting inputs; the host independently checks
current mounted status on every built-in action. The query shares the input
rate limit. The host can also send [1,5,duration:u32 BE] to request a bounded
fall-flying boost (0 cancels). The companion applies it only during eligible
flight; this packet is server-to-client only. Original v1 action packets and
catalog layout are unchanged.
A targeted pressed action can use `moddedmc:attack_click/<logical-item-id>` in
place of a separate key. With that item in its main hand, an unblocked local
player's attack on an entity sends the existing targeted player action and
swings the hand. The companion consumes that entity attack. Misses and block
attacks retain the vanilla path. Older companions ignore the binding. Validate
the player's selected item and gameplay state in the callback. Target action
validation checks identity, reach and visibility before dispatch.

After the original catalog request, a capable companion sends [1,9] to
negotiate target actions. The host replies with the same catalog including
targeted entries marked by phase bit 128; legacy catalogs omit these entries.
Target input is [1,10,phase,id-byte-length,id bytes,entity-id:i32 BE,UUID:16 bytes].
The host accepts it only after negotiation and applies the existing action rate
limits. Untargeted input cannot invoke a targeted callback.
The host caps the catalog at 128 actions, ids and translations at 128 bytes,
keys at 64 bytes, checks the action and phase, rejects dead players and
rate-limits input to 128 packets per second and repeats of the same phase
of an action to 40 ms (held: 150 ms). Held input is sent every four client ticks.

## Inter-mod services (`moddedmc:services` v1)

Mods can publish immutable, process-lifetime `#[repr(C)]` function tables to other native
`.mmc` mods. The service registry is a host interface discovered from `Mod::start` with
`moddedmc_api::services::require_host()`. Its C table begins with `size: usize` followed by
`publish(Reg, Str name, u32 version, *const c_void table) -> i32`. The service name uses
`<provider_mod_id>:<path>`; only a mod can register a service under its own namespace.
Versions are independent for each service. Duplicate (name, version) or invalid pointers
and names are rejected. No Rust-owned objects, string allocations or vtables cross the ABI.

The publisher uses `unsafe { services.publish(registry, "create:kinetics", 1, TABLE_PTR)? }`
from its `Mod::register`. The pointer must identify an immutable static table beginning
with its byte `size` and stay valid until the server exits. The host stages service
publication along with other mod definitions and makes it visible only after successful
registration. The SDK consumer uses `unsafe { moddedmc_api::services::require::<T>("create:kinetics", 1)? }`
inside `Mod::start`. `T` must match the provider's exact published C layout. The SDK
checks the table's byte size and fails initialization if it is unavailable; mods must
check the published table's `size` before reading any appended extension.

For a consumer to require a service during startup, its `.mmc` `mod.json` must declare
a `dependencies` array of provider mod IDs, e.g.

```json
{"id":"my_addon","version":"1.0.0","abi":1,"dependencies":["create"]}
```

The loader processes dependencies deterministically, registering providers before running
their consumers' `Mod::start`. Missing or failed providers and cycles skip the affected
mods with an explicit log message. A missing service version also fails `Mod::start`
without starting the consumer. Mods without dependencies retain existing startup order
and first-tick registration timing unless they request a pre-world content interface.

### Create fan processing v1

Create publishes `create:fan_processing` version 1. An add-on declares a
namespaced processing ID, priority, optional timer flags, and two process-lifetime
callbacks during startup. Declarations are frozen before the first fan query.
Create's native priorities are 100 (blasting), 200 (smoking), 300 (haunting),
and 400 (splashing); native types win equal priorities.

The validity callback receives the catalyst block ID and the still-fluid ID
only for actual liquid blocks. The recipe callback additionally receives the
saved input stack and returns a JSON array of plain Create processing results
(`id`, optional `count` and `chance`) in sink key zero. Both callbacks are
synchronous read-only queries; Create owns stack mutations, result rolls,
airflow and persistent timers. `DOUBLE_TICK` models add-ons that run a Java
mixin alongside Create's own processing pass; `RETRY_TRANSPORT` permits
another match after a transported item's timer reaches -1.

### World energy plans (`moddedmc:energy_world` v1)

`services::energy_world` requests an exact plan for a loaded port, its face and
block state, a transfer direction and an amount. The host returns the plan
through the sink so the consumer can settle it with the matching carried
energy participant.

### Portable item storage v1

An item owner may publish `<item namespace>:item_storage` v1 through `services::item_storage::publish`.
Consumers resolve it with `for_item` after registration. The process-lifetime C table starts
with its byte size. `inspect(stack, sink)` returns capacity in items, or zero for unsupported
carriers. Each visit supplies a positive quantity as the key and a one-item stack as the
value. Empty storage has a positive capacity and no records. The SDK accepts up to 4,096
records and twice `MAX_STACK_BYTES` of sample data per carrier.

`plan(stack, sample, amount, insert, sink)` returns the quantity accepted and emits a full
replacement carrier at key zero on success. Both calls are synchronous and pure. Preserve
the order of unrelated records. The SDK checks capacity, the requested delta and unrelated
items using the consumer's component-aware sample key. The consumer checks carrier ID and
count and commits the exact preimage with the other participant. Storage backed by an
external archive must use a transaction that also covers that archive.

### Item energy v1

Optional item fluid providers publish `<item namespace>:item_fluid` v1 with `services::item_fluid::Table`. Read-only inspection enumerates ordered tanks, including empty tanks, and returns canonical fluid IDs, canonical component patch bytes, amounts and capacities in millibuckets. The pure plan operation emits one complete replacement stack at key zero and returns the amount moved. The SDK checks the exact resource balance and rejects proposals that change another fluid. The caller compares and settles the held item with the counterparty.

The SDK’s `ItemFluid::first_drain` asks for each distinct resource in accessible tank order, skipping a resource only when its provider cannot propose a positive transfer at the supplied limit. It returns the exact component-bearing resource, moved amount and replacement stack, without mutating anything. Choose the limit at the source’s decision point: Create’s Item Drain requests one bucket, the CAA burner first simulates the whole container then requotes to fit, and Refined’s Fluid Grid selects a resource before applying its gesture limit. A consumer which rejects the chosen fluid must not silently try another one.

For archive-backed carried energy, `<package ID>:carried_energy` v1 exposes `inspect`, `exchange_item` and `exchange_block`. The caller lends the world, live player identity, exact physical carrier slot and its complete stack image. Item exchange also guards the other exact physical slot and returns accepted FE. World exchange checks the face and exact block state, incarnation and entity payload and either moves all requested FE or rejects. Providers compare and commit their own archive and all physical participants in one journal decision. Sophisticated Backpacks publishes `sophisticated-backpacks:carried_energy` v1.

`moddedmc:energy_world` v1 dispatches pure `<package ID>:energy_transfer_plan` v1 planners for loaded registered content block entities. A planner receives a complete NBT preimage, state, face, direction and exact FE quantity. It emits complete replacement NBT at key zero or rejects. It may neither call the host nor perform side effects. The host checks state, incarnation, NBT and that the proposal changes the image. `EnergyWorld::move_exact` settles two planned cells in one transaction. An archive-backed carried provider can settle a block plan with its archive and checked player slots through `MultiEntityPlayerCas`.

Optional item energy providers publish `<mod_id>:item_energy` version 1.
Consumers can use `services::item_energy::for_item(canonical_item_id)` after
registration to resolve the item's namespace without a mandatory package
dependency or a hardcoded provider list. Missing providers return `None`.
Inspection and transfer are synchronous pure proposals over a saved item stack;
simulation returns the accepted FE without a replacement. A positive real
proposal returns the full replacement stack. The SDK checks energy conservation
and capacity, and the consumer must check the replacement's item identity and
count and compare the original preimage before committing and debiting its source.

### Create stationary energy v1 routing suffix

The `create:stationary_energy` v1 table retains its original `Table` prefix.
The additive `RoutingTable` suffix permits `declare_composite` when the
advertised table size covers the extension. Ordinary `declare` providers
retain the nonrecursive leaf contract. A composite transfer can call other
endpoints synchronously in the same world, but not revisit a block position
already on the active route (including through a different face), or exceed
32 active endpoints. Access callbacks must remain leaf queries. A simulated
transfer cannot initiate a committing nested transfer. The dispatcher does
not hold the endpoint registry lock across provider callbacks. The composite
provider is responsible for releasing its owner locks before invoking another
endpoint. The additive `IdentifiedTable` suffix provides `declare_identified`,
`reserve_simulated`, and `refund_simulated`. Composite consumers require this
suffix with `require_accounting`. A leaf quote supplies the canonical physical
store position and slot and its total available FE in the requested direction;
the normal transfer callback still enforces the per-call limit. Aliased faces
and multiblock members must quote the same identity. The dispatcher scopes a
shared capacity ledger to the outermost simulated route, keyed by provider,
physical identity and direction. Nested calls to unidentified legacy leaves
fail closed; direct leaf dispatch remains compatible. Composite callbacks may
reserve a nonempty path of distinct, provider-local edge IDs and available FE
in the simulation overlay, then refund only the unaccepted part. Real routes
must reserve and settle their own live edge budgets. Quotes and simulation
must not modify any live state. This does not provide cross-owner crash atomicity.

The additive `ExtractionTable` suffix enables `declare_extractor` for an
identified leaf and `move_to` for a synchronous source-to-receiver route.
The dispatcher checks the source capability and identity, quotes extraction,
excludes every alias of the source physical store, and simulates receiver
admission. The source callback reserves its own FE before invoking the
single-use `Sink`; it must hold no owner lock across the sink invocation and
refund any rejection directly to the original store. Extraction-only owners
must not rely on their public receive capability for refunds. Legacy sources
without an extractor fail closed; direct transfers remain unchanged. The
sink may not be retained or called asynchronously. `move_to` returns only
the accepted FE, not the reserved amount. This is synchronous conservation,
not a cross-owner durable transaction.

The mounted energy v1 service also offers an additive identified suffix:
`quote` identifies the unique live external-bearing body, aggregating all
its validated accumulator groups rather than identifying the dock block.
All docks of the same body quote the bearing position and reserved slot
`u32::MAX`. `extract_to` forwards the same single-use sink to Create, which
owns the mounted NBT, releases its bearing mutex before delivery and restores
the unaccepted extraction to the original group distribution. Ambiguous or
pending-save bodies reject read-only quotes. The original mounted-energy
table prefix remains unchanged.

### Create heat v1

The typed `moddedmc_api::services::create_heat` table is provided by Create.
Require it with a `create` package dependency during `Mod::start`. During
registration, call `HeatSources::declare_state` for each exact heater state,
including cold states. The add-on owns heat transitions. Create resolves the
selectors to runtime state IDs once after registration and uses them for
basin and boiler heat queries. `HeatSources::heat_for_state` also reads native
Create burners; an unrecognized state returns `None`, distinct from a recognized
cold heater (`Some(Heat::None)`). The C wire values are 0–4 for none, smouldering,
fading, kindled and seething; 255 means unrecognized. The service does not grant
native blaze-burner item interactions or arm fueling to other blocks.

The append-only boiler extension is available through `require_boiler_heat()`.
Older providers remain usable through the original `require()` prefix. Register
an exact state with `BoilerHeatSources::declare_state` when its numeric boiler
heat differs from its basin heat: -1 is cold, 0 is passive and 1–18 are active
heat units. `BoilerHeatSources::heat_for_state` returns `None` for an unknown
heater. Without an override, the native burner mapping remains -1, 0, 1, 1, 2.
The numeric declaration does not change the basin heat classification.

### Create mounted energy v1

`moddedmc_api::services::create_mounted_energy` declares an upright,
square energy multiblock with a per-block capacity and bounded width/height.
The exact registered states have `bottom` and `top` boolean properties.
Controllers own `Size`, `Height`, `EnergyCapacity` and
`EnergyContent.energy`; member `Controller` coordinates use int[3].
Create captures the complete validated group, translates member pointers
when joining contraptions, and restores one controller on upright rotation.
A sideways placement splits into capacity-bounded single stores, preserving
total FE. The add-on owns stationary topology and must ignore moved removal
notifications. The v1 table appends `declare_interface` and `transfer` for
six-facing portable energy interfaces. Opposed matching interfaces dock to a
live mounted body; redstone at the stationary end prevents transfer. Transfer
is capped at 5,000 FE per call, supports simulation without mutation, and
changes the captured controller NBT rather than creating a second store.

### Create contraption hooks v1

`moddedmc_api::services::create_contraption` exposes
`create:contraption_hooks`. Require it during start and declare exact native
block-entity IDs during registration, with one transform/settlement dispatcher
pair per add-on. Registration opts the block into movement and captured NBT;
Create retains ownership of the captured state and compound. Existing special
mounted energy, tank and vault storage contracts retain precedence.

The pure transform gets the original runtime state, coordinate-free native NBT,
destination and rotation (X/Y/Z = 0/1/2, right-handed quarter turns 0–3).
Return the same block's valid runtime state and a complete replacement compound
(at most 64 KiB, including the NBT root),
or reject the placement. No world mutation, Create reentry or retained borrows.
The provider copies and validates the output before placing anything, then
places with UPDATE_MOVED and restores native NBT under the usual rollback path.
No new runtime states are allocated for transient rotation.

After the entire body's placement and NBT restoration succeed, each registered
block receives one synchronous settlement notification, with its destination
and the complete destination position list (excluding the controller).
Callbacks can rebuild their own graph from the restored world and distinguish
internal from external links; they must not reenter Create. There is no
notification on rejected proposals or rolled-back placement. This is an
in-process placement contract, not a crash-atomic transaction. Add-ons must
ignore moved-removal destruction callbacks and rebuild caches from authoritative
NBT on load.

### Create transported processing v1

`moddedmc_api::services::create_transport` registers exact processor states
above a Create belt or depot (two blocks above the transport). Require the
service during start, then declare each state during registration using one
dispatcher per add-on. The callback receives the processor's exact saved NBT,
transported stack NBT, state, incarnation, position, world identity, signed
RPM after overload handling, and whether the stack is already held.

On arrival return Pass or Hold; on subsequent held ticks return Pass, Hold,
Replace (same item and count, complete replacement stack and processor NBT)
or Convert (count consumed, complete outputs and processor NBT). Remaining
items stay held; outputs leave the belt processor. Create validates outputs
and checks the machine's exact snapshot before changing the in-memory
transport; failed comparisons retain the input. Both modified participants
are marked for saving, but this is not a crash-atomic transaction across
block entities. Do not reenter Create or mutate the world during a proposal.
Output count and bytes are bounded, and output stacks are split at their
effective stack limit. No custom recipe or sequenced-assembly registry is
provided by this interface.

### Create fluid tanks v1

The typed `moddedmc_api::services::create_fluid_tanks` service integrates an
add-on's single-fluid block entity tank with Create's pipe network. Require it
during startup; during registration declare each exact state, capacity in mB,
face mask (bits down, up, north, south, west, east), and the root NBT tank field.
The field holds `{Fluid:{id,amount,components?}}`; absent or empty means an empty
tank. Declared faces allow insertion and extraction. Create guards writes against
the entity state, incarnation and saved preimage and preserves other owner fields.
This is a single-tank storage contract, not a general item-fluid capability or
multi-tank callback interface.

### Create kinetics v1

The SDK table `moddedmc_api::services::create_kinetics` is provided by Create.
Declare the `create` package dependency and call `create_kinetics::require()` in
`Mod::start`. An add-on registers its own loaded custom block entity with
`Kinetics::register(world, pos, Drive, restore)`; a generator supplies signed
world-axis RPM and capacity per absolute RPM, and a consumer supplies stress
impact per absolute theoretical RPM. Axes are X=0, Y=1, Z=2 and shaft face bits
are down/up/north/south/west/east. A motor with a single east shaft uses bit 5;
a through-X shaft uses bits 4 and 5. Only faces along the declared axis are valid.
The provider uses Create's ordinary rotation propagation, gearing and stress
network, so effective RPM becomes zero during overstress while theoretical RPM
remains available in `Reading`. `shaft_faces` supplies the connection mask for
placement logic, even when a native Create block is stopped.

Call `register` on placement (`restore=false`) or load (`restore=true`), `update`
when speed, capacity or impact changes, `remove` when a block is physically
removed and `unload` for chunk unload. Call remove then register for shaft geometry
changes. These calls are synchronous world-tick operations, not reentrant
callbacks from a Create-triggered world mutation. Initial attachment happens
on Create's next tick. The provider persists its own `CreateKinetics` compound
using the entity identity and guarded NBT update; consumers must preserve that
compound when saving their own fields. No host ABI table changes are needed.
Providers needed by an addon register eagerly before worlds load.

Only explicit dependencies on native `.mmc`/other discovered mod IDs are supported;
this is not a Java classloader, Java `ServiceLoader` or a binary interface for Rust
trait objects. The table is synchronous and its callbacks must not unwind across C.
Tests: `tests/fixtures/abi-services` packs two independent native DLLs;
`tests/scenarios/abi-services.txt` verifies startup ordering and round trips, and
`tests/scenarios/abi-services-missing.txt` verifies a missing provider is skipped.

`moddedmc:content` v1 appends `on_random_tick(reg, block, callback)`.
Bind one callback per block already staged by the calling mod. The SDK uses
one Rust callback for the list of block IDs passed to `Content::on_random_tick`.
Pumpkin selects positions from ticking chunk sections using the world's random
tick speed. It dispatches custom samples in dimension order on the server
tick thread after the parallel world workers have joined. It skips samples
whose state has changed or whose chunk is no longer loaded.
Require the field with `Content::require_random_tick()` in `Mod::start`.

`moddedmc:entities` v1 appends combat and projectile operations after `age`.
All SDK calls check their individual field offsets and return `None` if an
older host lacks the field.
Require `EntitiesExtension::CombatEffects`, `Freezing` or `Projectiles`
at startup when the corresponding group is mandatory.

- `Entity::hurt_by(attacker, damage_type, amount)` uses the registered damage
  type with the loaded attacker as both direct and causing entity. Damage
  still passes through the engine's usual damage hooks and mitigation.
- `Entity::remove_effect(id)` removes an active vanilla status effect and
  reports whether it was present. Players use the player-specific removal path.
- `EntitiesExtension::EntityEvents` requires three appended fields:
  `broadcast_event(EntityRef, u8) -> bool` (byte 416) broadcasts the Java
  entity event to tracking players and the entity itself;
  `remove_all_effects(EntityRef) -> bool` (424) removes all active effects
  using native removal semantics, returning false if none were removed;
  `set_custom_name(EntityRef, Str) -> bool` (432) accepts a UTF-8 JSON text
  component (up to 64 KiB) and updates entity name metadata. Saved item stacks
  also preserve styled `minecraft:custom_name` components as vanilla NBT.
  Each SDK method returns `None` when the field is absent.
- `EntitiesExtension::Senses` requires `player_fall_state(EntityRef, *mut PlayerFallState) -> bool`
  (byte 440), copying native fall distance (f32), last reported movement
  ([f64; 3]) and whether a player is currently
  falling normally (bool), excluding grounded, mounted, water, gliding, creative,
  spectator, flying and slow-falling players; and
  `game_events(WorldRef, EntityRef, f64, u64, *mut c_void, GameEventVisit) -> u64`
  (byte 448). The latter polls a registered mod mob's recent native dispatched
  game events, within its radius and the event's vanilla notified sections.
  The returned cursor is supplied on the next poll (initially zero). Callback
  arguments are borrowed for the synchronous call: context, event name, Vec3,
  source entity ID (-1 absent), source UUID pointer (null absent), source flags
  (1 sneaking, 2 silent, 4 spectator), and world tick (i64). The SDK copies them.
  Observations are transient, retained for two ticks and capped at 4096 per world.
- `EntitiesExtension::MobGeometry` requires
  `mob_geometry(Reg, Str, f32, f32, f32, bool, Str) -> i32` (byte 464),
  which registers a staged mob's unscaled width, height, eye height, push/knockback
  immunity and optional pass-through block ID (empty means none). The native
  dimensions follow the entity scale and are restored on load.
  `mob_spawn_clear(WorldRef, Str, Vec3) -> bool` (byte 472) checks the adult
  native box at a candidate feet position against loaded terrain, collidable
  entities and the world border.
  `eye_height(EntityRef) -> f64` (byte 480) reads the native pose/scale-dependent
  eye height for any entity (NaN for an invalid reference).
  Both SDK methods return `None` on an older host.
- `entity_vertical_collision(EntityRef) -> i32` (appended at byte 760) reads the
  native vertical movement collision flag (1 true, 0 false, -1 invalid entity).
  SDK `Entity::vertical_collision()` returns None on older hosts.
- `world_random_int(entity, bound)` (offset 792 on x64) draws from the entity's
  current world gameplay stream with an exclusive positive bound. It returns -1
  for invalid inputs. Require `EntitiesExtension::WorldRandom` before calling
  `Entity::world_random_int`.
- `trace_motion(EntityRef, context, ProjectileFilter, *mut Pos, *mut u8, *mut i32) -> i32`
  (appended at byte 768) queries the entity's current motion against collider shapes
  and filtered entities, without moving it or invoking impacts. Returns 0 for a
  miss, 1 with block position and face (down, up, north, south, west, east), 2
  with entity ID, or -1 for invalid input. SDK `Entity::trace_motion` returns
  `Option<MotionHit>`; require `EntitiesExtension::MotionTrace` for this feature.
- `EntitiesExtension::OnGroundSpawnPosition` requires
  `on_ground_spawn_position(WorldRef, Str, Pos) -> bool` (appended at byte 688).
  SDK `Entities::on_ground_spawn_position(world, kind, pos)` evaluates vanilla
  ON_GROUND placement for a vanilla entity registry ID, independently of the
  type's default spawn location. It checks the entity-specific floor, feet and
  head states (including fluids, signal sources, dangerous blocks and the
  prevent-mob-spawning-inside tag) and the world border. No entity is created,
  no chunks are loaded or generated, and missing positions or unknown IDs
  return false. It does not check light, difficulty, entity AABB clearance or
  the entity's natural-spawn rules. Older hosts return false; require the
  extension at startup when this behavior is necessary.
- `EntitiesExtension::GroundedArrowCleanup` requires
  `clean_grounded_arrows(WorldRef, u32) -> usize` (appended at byte 696).
  Discards loaded native arrows and tridents with disallowed pickup and ground
  time strictly greater than the supplied tick threshold. Returns the number
  removed; never loads chunks. The SDK returns None on older hosts.
- `EntitiesExtension::HurtCooldown` requires `on_hurt_cooldown(Reg, HurtCooldownFn) -> i32`
  (appended at byte 704). A mod may stage one global living-entity damage
  policy, including players. Its callback receives the world, target and
  native damage message ID (for example `inFire`), rather than the registry
  key. Returning true resets the hurt cooldown before the native cooldown
  check; it does not bypass invulnerability, shields or other damage rules.
- `EntitiesExtension::VillagerPoiRelease` requires `discard_villager(EntityRef, bool) -> bool` (byte 712). Discards a native villager and releases its home and meeting POIs, and its job site if requested. Failed removal leaves POIs untouched.
- `EntitiesExtension::BurningRaidBanner` requires `burning_raid_banner(EntityRef) -> bool` (byte 720), which checks a burning dropped item against the native raid captain banner including stack count and components. The entity flags also expose `ENTITY_AGGRESSIVE` (1024) for a mob with its native attacking flag set.
- `EntitiesExtension::Pickable` requires `is_pickable(EntityRef) -> bool`
  (appended at byte 728). SDK `Entity::is_pickable()` reports native hit
  selection eligibility (`can_hit`), including nonliving entities, and excludes
  spectators. It returns `None` on older hosts. It does not imply the entity
  is living, attackable, or physically collidable.
- `EntitiesExtension::WaterContact` requires `water_contact(EntityRef) -> i32`
  (byte 600). Bits 0, 1 and 2 report native body water contact, underwater
  including fluid-surface-aware eye immersion, and body lava contact respectively.
  Negative denotes an invalid reference; SDK returns an optional tuple.
- `EntitiesExtension::ItemDestroyed` requires `on_item_destroyed(Reg, ItemDestroyedFn) -> i32`
  (byte 456). Registers a synchronous observer of permanent dropped-stack loss, after
  the engine claims the stack. It receives the borrowed world, complete saved stack NBT
  including item identity and components, and the damage-type registry key or `despawn`.
  Pickup, merging, explicit discard and chunk unload do not invoke it.
- `EntitiesExtension::ItemLoss` requires `on_item_loss(Reg, ItemLossFn) -> i32`
  (byte 608). The read-only callback receives saved dropped-stack NBT and the damage
  registry key, `despawn` or `void`. Returning true vetoes the native damage or
  removal before it occurs. Pickup, merging, explicit discard and unloading are
  unaffected. This is not a replacement for durable ownership transactions.
- `EntitiesExtension::ItemExplosionImmunity` requires `on_item_explosion_immunity(Reg, ItemExplosionImmunityFn) -> i32`
  (byte 624). A read-only callback receives the borrowed world and complete saved
  dropped-stack NBT before an explosion affects that item entity. True skips both
  damage and knockback; false leaves normal explosion behavior. Any registered
  callback may veto, and a panic defaults to false. Mods can select individual
  stacks by their components; ordinary item damage and pickup are unaffected.
- `entity_horizontal_collision(EntityRef) -> i32` (byte 632) reads the native
  horizontal movement collision flag. `entity_in_wall(EntityRef) -> i32` (byte 640)
  reads the native suffocating wall overlap. Both return 1 for true, 0 for false,
  and -1 for unknown; the table size is 648 bytes. SDK `Entity::horizontal_collision()`
  and `Entity::in_wall()` return `None` on older hosts or unknown results.
- `Entity::attribute_value(id)` reads the computed living attribute, including
  modifiers. Invalid IDs and nonliving entities return `None`.
- `Entity::ticks_frozen()` and `Entity::set_ticks_frozen(ticks)` read and write
  the vanilla frozen counter, including values above the 140-tick full-freeze
  threshold, and update client metadata. Negative inputs are rejected.
- `Entities::spawn_projectile(world, kind, owner, target, position, velocity)`
  creates a supported vanilla projectile in a loaded chunk. A shulker bullet
  requires a loaded target; other projectile types ignore it. The return is
  the new entity ID. `Entity::projectile_owner()` returns the resolved owner
  ID or `None`.

- `Entity::can_freeze()` reads Pumpkin's existing vanilla freeze eligibility
  predicate, including entity type, mob overrides, spectator status and
  freeze-immune wearables. Require `EntitiesExtension::CanFreeze`; an older
  host returns `None`.
- `Entity::shulker_bullet_target()` returns the bullet's current loaded target
  ID, or `None` for other entities, missing targets or older hosts (ABI -1
  for absent targets). Require `EntitiesExtension::ShulkerBulletTarget`.

- `Entity::player_inventory_item(slot)` returns the namespaced ID of a
  nonempty stack; `Entity::player_inventory_stack(slot)` returns its Java
  named-root stack NBT. Slots 0–35 are the main inventory (0–8 hotbar),
  36–39 are armor (feet to head), and 40 is offhand. Both return None for
  empty or invalid slots, nonplayers and older hosts. Require
  `EntitiesExtension::PlayerInventory`. Each read is a snapshot of one slot.

- Require `EntitiesExtension::PlayerFlight` for fall-flying state and
  mod-controlled glide start/stop, a companion acceleration request (0 cancels,
  1–1200 ticks), and the server's selected hotbar slot (0–8), usable with the
  inventory ID and NBT queries above. A mod starting glide must renew it each
  tick and stop it when eligibility ends. This extension sets the
  `ENTITY_IN_WATER` and `ENTITY_ON_CLIMBABLE` flags from native movement contact.
  The companion applies the requested acceleration
  only while airborne and gliding. This extension also provides native
  translated-box collision testing, item cooldown readiness/start,
  held-item durability damage and attack-strength reset. Older hosts
  safely reject these calls.

`moddedmc:block_world` v1 appends `World::set_weather(mode, ticks)` and
`World::raycast(from, to, except)` after `can_see_sky`. Weather modes are
0 (clear), 1 (rain), and 2 (thunder), with positive durations in ticks.
Require `WorldExtension::WeatherControl` and `WorldExtension::Raycast`
respectively.
Raycast uses collider shapes without fluids and returns the first block
position and the nearest hittable entity before that block, excluding
the supplied optional entity ID. It rejects nonfinite/out-of-world endpoints
and rays longer than 256 blocks. A successful miss is `Some((None, None))`;
invalid input or a missing host field is `None`.
The engine treats unloaded blocks as air; the ray does not load chunks.

`moddedmc:block_world` v1 appends `weather_state(world, out)` and
`set_weather_state(world, state)` at byte offsets 304 and 312 on 64-bit hosts.
Both return bool. `WeatherState` is a 16-byte C struct: clear, rain and thunder
timers (i32 ticks), then raining, thundering and cycle-enabled flags (bool).
The setter changes the two timers independently, rejects negative durations,
and leaves the weather-cycle gamerule unchanged. Require
`WorldExtension::WeatherState` to use both fields; SDK calls are size-checked.

`moddedmc:block_world` v1 appends `signal(world, position, direction) -> u8` and
`update_neighbors(world, position) -> bool` at byte offsets 320 and 328 on 64-bit hosts.
`signal` is vanilla `Level.getSignal`, with the direction in down, up, north, south, west, east
order; it gives 0 when unloaded. `update_neighbors` is vanilla
`Level.updateNeighborsAt(position, block)` with the block now at the position, for blocks whose
output changes without a state change; it returns false when unloaded. Require
`WorldExtension::Signal`.

Current Pumpkin does not expose damage-event causing/direct entities or
outgoing last-hurt history. These require engine changes before
they can be exposed accurately. `MobAi::last_hurt_by` remains available
and returns the victim's tick count at the last attributed hit.

`moddedmc:block_world` v1 appends `raw_brightness(world, pos, sky_darken)`.
It returns the greater of block light and sky light minus the supplied darkening,
or -1 outside loaded positions. This query never loads a chunk. Require
`WorldExtension::RawBrightness` and call `World::raw_brightness`.

The fixture in `tests/fixtures/abi-random-tick` and scenario
`tests/scenarios/abi-random-tick.txt` check disabled ticking, a callback that
replaces its sampled block, and raw light in both loaded and unloaded chunks.

Three appended `moddedmc:block_world` v1 operations support saved tools and block interactions.

- `can_transform_block(world, pos, face, stack)` probes the native transformer without mutating blocks; returns 1 for a match, 0 for no match, or -1 for unavailable/invalid input. `ready_for_shearing(entity)` reports the live mob's native shearability without shearing it.
- `apply_block_transformer(world, origin, direction, tool)` traces a one-block outline ray
  from the center of a loaded position, ignoring fluids. On a hit it applies the saved
  tool's block transformer, including its world effects. The caller owns the saved stack.
  Require `WorldExtension::BlockTransformer`.
- `redstone_conductor(world, pos)` queries the loaded state's redstone conduction.
  It returns 1 for a conductor, 0 otherwise, and -1 when unloaded.
  Require `WorldExtension::RedstoneConductor`.
- `block_drops_with_player_actor(world, pos, tool, out)` rolls block loot with the saved
  tool and an unspawned player-typed loot actor. It uses the same stack sink as
  `block_drops` and leaves the block and world unchanged.
  Require `WorldExtension::PlayerActorBlockDrops`.

The appended `InteractionExtension::HeldTracker` exposes the player's sneak
state through `UseItem::sneaking` and permits a borrowed held stack's mod data
and lodestone target to be updated together through `Stack::set_lodestone`.
A target of None clears the tracker. Immediate item-use writeback checks the
original inventory slot and stack before committing; this is not a rollback
mechanism for arbitrary callback side effects.

`WorldExtension::ChestObstruction` exposes `World::chest_blocked`, using the
host's vanilla chest obstruction logic, including sitting cats. Unloaded
positions return None.

`WorldExtension::ContentEntityTransaction` provides `World::entity_snapshot`
and `World::compare_entity` for loaded custom block entities. A snapshot
contains the exact block state, live incarnation and full saved NBT. A
compare-and-replace rejects mismatched state, incarnation or NBT, preserving
the entity type and position. A successful update changes the live fields and
pending chunk record together. Incarnations identify live objects only and
must never be persisted as durable container IDs. These operations neither
convert vanilla block entities nor provide cross-file crash atomicity.

The published block-world v1 prefix includes `write_with_neighbor_shapes`
at byte 216 on 64-bit targets. Chest obstruction, guarded entity operations
and game time follow it. Rebuild packages compiled with the alternate
workstream layout before using them on main. The two layouts report the same
table size.

The appended `World::set_door_open(pos, open)` operation runs the loaded
door's normal server behavior, including its other half, sound and game event.
Require `WorldExtension::DoorOpen` when the operation is needed.

`WorldExtension::ClipColliders` appends `World::clip_colliders(from, to)` at
byte offset 784 on 64-bit hosts. It traces block collision shapes without
fluids or entities, treating unloaded blocks as air. It returns the exact
location, block position and face including on a miss. The returned
`OutlineHit` has `tagged = false`. Invalid endpoints and segments longer than
256 blocks return `None`.

### Create Display Link source providers

Create publishes the versioned `create:display_sources` service (v1) through
`moddedmc:services`. Add-ons register a source block ID, saved source ID, mode
integer, menu label, flags and a synchronous read callback during their own
registration callback. Multiple modes may share a source ID. The block and
source IDs must use the add-on's namespace.

The callback receives a borrowed world handle, source/display-link/target
positions, target width, available line count, target line, selected mode and
the source configuration as UTF-8 JSON. It emits zero-based UTF-8 text lines
through the sink. Create copies the lines before the callback returns and
clears unused rows for `MULTI_LINE` providers. `ALLOW_LABEL` enables the
Display Link's label editor. A single-line mode can request `NUMERIC_LAYOUT`
for numeric flaps or `PROGRESS_LAYOUT` for wide pixel flaps; without either
flag it uses the alphabet layout. These flags are mutually exclusive and
cannot be combined with `MULTI_LINE`. The context, world handle, source configuration
and sink are valid only during the callback; providers must never retain them.

### Create threshold observable providers

`create:threshold_observables` v1 exposes the released
`ThresholdSwitchObservable` scalar contract. Register one provider per owned
block ID with synchronous read and format callbacks. Each callback receives
the borrowed world, position, exact block state and live block entity
incarnation. The owner must validate that identity and may return false when
the target is unavailable. Read supplies signed integer minimum, current and
maximum values; the maximum must exceed the minimum. Create clamps the
current value to the range and samples observables before inventory or fluid
handlers, independent of the item filter. Fill Level normalizes the complete
range; the switch persists the released `CurrentMinAmount` NBT field.

Format receives a scalar value and emits plain UTF-8 text at sink key zero
(at most 128 bytes, no control characters). Create copies it synchronously
and uses it in the threshold interaction readout. Providers must not retain
the context, world, or sink, and must not unwind across the ABI.

### Farmer's Delight heat providers

`farmersdelight:heat` v1 accepts a read-only state resolver during registration.
The resolver returns `-1` for an unrecognized state, `0` for a cold source or
`1` for a hot source. Farmer's Delight consults the resolver only for blocks
in its heat-source tag, either directly below cookware or below a conductor.
The registered callback is borrowed for the lifetime of the process.

### Create item emptying

`create:item_emptying` v1 is a read-only query for a single unit of a saved item
stack. `simulate(stack, sink)` checks portable fluid storage, the active drain
recipes and built-in containers in the same order as Create's item drain.
Zero means no exchange. A positive result is the amount in mB. Sink keys are
0 for the namespaced fluid ID (up to 1024 UTF-8 bytes), 1 for its optional
component patch, and 2 for the complete replacement item stack. The latter
two fields use saved NBT bounded by `MAX_STACK_BYTES`. All borrows end with
the call. The consumer must commit the held debit, remainder and fluid credit
together. The query itself consumes nothing.

### Create processing recipe conversion

`create:recipe_conversion` v1 registers a synchronous provider before initial
recipe loading. During a reload it receives a recipe path and the active
source JSON as borrowed bytes. A converter may return up to eight standalone
`create:deploying` or `create:cutting` JSON recipes through consecutive sink
keys starting at zero. Inputs and outputs are limited to 64 KiB per recipe.
Create reads the generated recipes through its own processing index.
Deploying recipes can set `wear_held_item` to wear damageable tools and retain
items without durability.

### Farmer's Delight cutting board service

`farmersdelight:board` v1 accepts synchronous offers of complete saved item
stacks at a loaded cutting board. The provider checks active cutting recipes,
components and available capacity. Simulation returns the count that would
fit. Commit returns the count actually inserted after checking the current
block entity. The caller retains any remainder and owns the source inventory.
Declare a `farmersdelight` package dependency before requiring this service.

### Create mechanical arm deposit providers

`create:arm_deposit` v1 lets an add-on declare exact block states as
deposit-only Mechanical Arm interaction points. All declared states of one
block share its saved point identity. The synchronous handler receives a
borrowed world, target position, complete serialized input stack and simulation
flag. Simulation must be read-only. A successful commit returns the number of
items consumed and optionally a complete replacement stack for an emptied claw;
Create preserves the remaining input components when only part is consumed.
The handler owns the target-side transaction and must deliver any additional
container remainder itself. It must reject invalid state, stack or failed
commit and must not re-enter Create's locked world state. This v1 contract does
not promise crash-atomic transfer between the target and arm.

### Create mechanical arm bidirectional providers

`create:arm_io` v1 is a separate named service for exact state declarations
that support both insertion and extraction. Existing `create:arm_deposit`
declarations retain priority. Each add-on registers one pure callback pair;
Create lends the current state and complete saved entity NBT, plus the offered
stack for insertion. Insertion proposes a declared state of the same block and
complete replacement entity (sink key 0), optionally returning a single-item
container (key 1) only when the offer contains one item. A successful insertion
consumes exactly one item. Extraction returns the complete replacement entity
and the exact one-item output at the same sink keys. Neither callback may
mutate world or inventory during simulation or commit. Create validates the
proposal and entity identity, compares the expected extracted stack, and
commits against the captured entity snapshot before updating the arm. The
service does not guarantee crash atomicity between independently saved blocks.

### Create stationary direct output providers

`create:stationary_item_output` v1 accepts exact state selectors and pure
extraction callbacks with the same signature and sink keys as
`create:arm_io` extraction. No arm registration or kinetic RPM is required.
The owner calls the tracking function with the incarnation from its live
snapshot for output candidates, and removes candidates when no longer
eligible or unloaded. Create independently verifies the state and
incarnation before transferring.
Create validates the complete entity
replacement and one-item stack, simulates the route, reserves the source
snapshot and commits to the chosen destination. If the destination rejects
the transfer, Create attempts to restore the reserved snapshot. A pulling
belt funnel immediately above takes priority even when blocked; otherwise
the four horizontal direct-input neighbors are tried in north, east, south,
west order. No item is ejected into open air. Declared states support belt
funnels. Cross-block crash atomicity is not guaranteed.

### Create scroll value setting providers

`create:value_settings` v1 lets an owner register one scroll setting per block
ID, its released clipboard key (`Settings`, or `Speed` for signed RPM), a menu
label, and synchronous read/write callbacks. `Context` supplies the borrowed
world, position, exact state and live incarnation, hit face and coordinates,
and purpose (`EDIT` or `COPY`). `EDIT` is the provider's sided value-box hit
test; `COPY` reads the current setting for clipboard capture or paste without that hit
restriction. The reading contains the released row/value and integer range,
step and row count (one ordinary row or two signed motor rows).

Create opens a paginated value menu for wrench interactions accepted by the
provider and validates the player, reach, dimension, incarnation and original
reading again before dispatching a write. The owner must independently check
the supplied state/incarnation and expected reading and commit its own
released clamping, callbacks and state changes with the appropriate guarded
world operation. Callback pointers, contexts and output storage are borrowed
only for the synchronous call. Owners must not retain pointers or unwind.
Clipboard right-click capture writes the released `Row`/`Value` compound under
the registered key. Left-click paste uses the cancellable attack hook, reads
the target's live `COPY` preimage and dispatches the raw copied row/value to
the owning provider's write callback. Its `COPY` hit is the block center
(attack-start supplies a face only). The provider owns release clamping and
conversion; the editor's selection grid is not applied to copied values.
An attack on a registered setting with copied data is handled even if the key
is absent or the provider declines the write; unrelated or sneaking attacks
pass through. The clipboard stack is not consumed.

Version 2 of `create:value_settings` uses the same read/write callbacks and
publishes an independent table with a registration flags word and an
`open_empty` entry. `REQUIRE_WRENCH` (bit 0) restricts editor access to wrench
interactions; unknown flags are rejected. Version-1 external registrations
retain their wrench-only behavior. Owners that allow empty-hand editing
call the SDK's `open_empty` from their own block-use callback. It accepts
only non-sneaking main-hand empty-stack interactions, verifies the live
selected inventory slot, and uses the same sided provider read and guarded
editor session as wrench interaction. Clipboard operations do not depend
on the editor input policy.

moddedmc:archive_item_transfer v3 appends foreign_player_clear after the complete v2 prefix. The synchronous stack predicate returns true on conflict; false from the host means conflict or unavailable evidence. The scan covers live players in all dimensions and persisted offline player inventories and cursors, excluding the specified live entity ID (or -1 for none). Live images supersede disk snapshots. The predicate must not reenter the host. This is an admission check, not a global custody reservation or transaction fence.

### Sided fluid handlers (version 1)

`moddedmc:fluid_handlers` is a separate named C table with the usual size
header, followed by `query` and `transfer` (no existing ABI offsets change).
Require it with `services::fluid_handlers::require()`. The SDK exposes
`tanks(world, pos, face)`, `insert(world, pos, face, fluid, amount, simulate)`
and `extract` with the same arguments. The position is that of the endpoint,
and the face is its own face (0 down, 1 up, 2 north, 3 south, 4 west, 5 east).
Unloaded positions and invalid faces never load chunks or transfer fluid.

Query visits each accessible tank once with its fluid id, amount and capacity
in millibuckets. An empty id denotes an empty tank. False means no handler;
transfer returns the accepted amount, at most the requested amount, for the
specified fluid id. Simulation is read-only. No operation transfers between
two owners atomically; callers are responsible for their own source debit.

Vanilla water cauldrons use levels of 0, 333, 666 and 1000 mB; lava cauldrons
and water/lava source blocks transfer whole buckets. Flowing liquid blocks
accept a matching full bucket to form a source; they are not drainable.
An extracted source becomes air. Writes compare the loaded state before
changing it and notify neighbors. Air, powder snow and waterlogged blocks
are not fluid storage endpoints. Fluid components are outside this id-only
contract.

Mod providers publish a process-lifetime `services::fluid_handlers::Table`
via the existing `Services::publish` during registration under
`<package ID>:fluid_handlers` v1. The host uses the package that registered
the live target block. A provider must decline unsupported blocks and faces, respect simulation,
guard its storage writes and return only committed amounts. Callback arguments
and visitor contexts are borrowed synchronously; do not retain them, unwind,
or recursively call this service. Existing Create tank declarations describe
pipe-network storage only and are not automatically exposed through this
interface; a provider must publish the query/transfer callbacks.

The optional v1 ResourceTable appends query_resources after the ID-only Table prefix (offset 24, size 32 on 64-bit hosts). SDK FluidHandlers::resources returns exact accessible fluid IDs, component patches, amounts and capacities, using the item-fluid visitor encoding and validation. Vanilla sources report empty component patches; content providers opt in by publishing ResourceTable with the full size under their existing service name. A provider without the extension returns no exact resource query. The original query/transfer fields remain ID-only. Component-bearing changes require an exact saved-image provider plan and a journaled settlement, not the legacy live transfer callback.

`moddedmc:archive_item_transfer` v4 appends `compare_with_delay(world, player, edit, allow_finite_delay)` after the complete v3 prefix. Require it with `player_transactions::require_magnet_transfers()`. False preserves ordinary pickup-delay admission; true permits a finite positive delay for the dropped-item participant. The vanilla never-pickup sentinel (32767) is rejected in either case. The host checks the exact saved pickup delay under the entity checkpoint fence; UUID, stack preimage, conservation and journal semantics are unchanged. The caller decides when thrower-specific or mod-defined pickup restrictions prohibit collection.

`moddedmc:archive_item_transfer` v5 appends `compare_levels(world, player, edit, levels)`.
The archive edit supplies exact inventory preimages and may pin the selected hotbar slot.
The host journals the inventory update and native spendable XP change as one player record. The cost
is expressed in levels and preserves progress within the resulting level to the nearest
representable point. Survival requires the full cost. Creative can spend down to zero.
This variant accepts neither a staged use hand nor a cursor or dropped-item edit.


`moddedmc:effects` v1 appends `absorb_experience_orb(orb, expected_value)` after `ignite_at`. Require it with `Effects::require_orb_absorption()`. The expected value must be positive and match `experience_orb_value` (including its spawn grace period). True means the native removal claim succeeded and the orb was discarded without awarding player XP; false means the value was not consumed. A stale, unloaded, already removed or competing pickup fails closed. Only credit the mod-side counter after a true result; this operation is not a crash-durable transaction with mod storage.

The appended orb snapshot and debit fields expose a guarded XP debit independent of player pickup grace. `experience_orb_snapshot` returns the live orb's value per unit, count and total remaining XP; `debit_experience_orb` compares the complete snapshot and consumes exactly the requested positive amount, up to that total. Full debit discards the entity; partial debit retains the exact remaining XP, including the value of untouched stacked units. If a partial stacked debit leaves both whole units and a fractional unit, the original orb retains the whole units and a second orb at the same position retains the fractional remainder. The older value/absorb pair continues to operate on the whole entity's total XP (returns zero when the total cannot fit in its u32 return type). A stale snapshot, invalid amount or removed entity returns false without consuming XP. Credit mod storage only after success; this is not a crash-durable transaction with mod storage.

`moddedmc:effects` v1 appends `custom_explosion_with_fire(source, position, power, destroy, fire, immune_states, immune_count, protected, protected_count)` at byte 328 (table size 336) on 64-bit hosts. It has the same resistance, source and damage exclusions as `custom_explosion`, and independently enables native explosion fire after block interaction. Require `Effects::require_custom_explosion_fire()`; the SDK returns None when the field is absent. The old operation retains its original fire-disabled behavior.

### Durable capture from an entity click

`moddedmc:interaction` v1 appends `capture_mob` at byte 432. Require
`InteractionExtension::CaptureMob` at startup. `UseMob::capture_to_inventory`
works during a main-hand callback for the clicked mob. It rejects a dead,
sleeping, mounted, passenger-carrying or ambiguously indexed mob. The read-only
encoder receives the checkpointed named-root entity NBT and emits exactly one
complete saved stack with count one through sink key zero. An empty selected
slot takes precedence, followed by the first empty main-inventory slot.

The host compares the staged hand and persists exact player and entity preimages
under their save fences. A single transfer decision journals the player credit
and root entity removal. A rejection leaves both in place. After a durable
decision the host settles both participants before admitting players on restart.

The appended `capture_target_mob` operation at byte 448 uses the same journal for targeted
player actions. It verifies the live target's world, entity reach and line of
sight. It accepts an active player outside a staged hand callback. Require
`InteractionExtension::CaptureTargetMob` and pass a synchronous encoder to
`Interaction::capture_target_mob`.

### Journaled release from a held item

`moddedmc:interaction` v1 appends `restore_held_mob` at byte 456. During a live
item-on-block interaction, `UseOnBlock::restore_held_mob` checks the physical
main-hand or offhand stack and stages a root mob loaded from saved NBT.
The destination must be loaded and collision-free and its UUID must be absent
from live and dormant entity records. The player inventory debit and the
pending mob publication share one journal decision. Mods return Consume
after success. The host owns hand writeback and startup settlement.
Require `InteractionExtension::RestoreHeldMob`.

### Managed inventory activity

`Managed::is_open` reports whether a managed menu kind and inventory ID
currently have a live projection in the world. Call it before decoding saved
slots for `Managed::mutate` after an external update. The check does not
create a view or lock its slots. Older hosts report false.

### Journaled hopper transfers

`ItemInput::register_hopper_transfer` opts a registered block into a paired
native block transaction with a hopper or feeding dropper. The callback
receives the loaded native state, physical slot, exact slot preimage and one
item, plus the content position and direction. An output slot identifies a
pull into the hopper. Use `MixedItemTransfer::compare_at` with the matching
content snapshot and new NBT. False leaves both endpoints intact.

`ItemInput::register_hopper_entity_output` opts a content block into pulls
by a native hopper minecart. The pure planner gets the saved block image,
output slot, and exact stack. It returns the replacement block image.
The host journals the content debit and exact minecart slot credit while
holding both the loaded block and live entity checkpoints. It dispatches
a completion notification with `committed` set after releasing both locks.
The return value is ignored for that notification.

### Conditional non-player block placement

`moddedmc:block_world` v1 appends
`replace_for_entity(world, source, pos, expected, next, allow_same_block)`.
The source is a non-player entity in the supplied world. The loaded cell
must match the exact expected state, contain no block entity and be
replaceable or share the destination's block type when the same-block
option is enabled. The native entity placement policies are checked even
for air replacements. The expected state is rechecked under the native
mutation gate before writing. The operation applies normal block updates
and does not drop the displaced block. `World::replace_for_entity` returns
false on old hosts and rejection.

### Loaded surface map colors

`moddedmc:block_world` v1 appends
`surface_map_colors(world, columns, colors, count)`. Each input is an X/Z
pair of signed 32-bit block coordinates. The output preserves input order
and contains one signed 32-bit packed RGB value per input. The value -1
denotes transparent terrain, an out-of-range column or unavailable loaded
terrain. The host samples the top block with the native map palette and
honors registered map-color overrides. The call does not load or generate
chunks. At most 512 columns can be sampled per call.
`World::surface_map_colors` returns `None` on older hosts or on failure.

Standalone pack-screen plots may name an optional `terrain` state field.
The field carries integer `x` and `z` origins, a positive world-block
`step`, `width` and `height` from 1 through 32, and up to 512 row-major
`colors` values. Unavailable cells leave the grid visible. The raster and
the route share one world-coordinate projection.


### Transactional merchant screen (`moddedmc:merchant_screen` v1)

`MerchantScreen::open` presents native merchant quotes bound to a content block
incarnation and player. Quote NBT carries `Offers`, a list of NBT compounds with
saved stacks in `buy`, optional `buyB`, and `sell` plus `uses`, `maxUses` and
`xp`. The root carries `Level`, `Xp` and an opaque `Revision` byte array.
Shown stacks are projections. A result click dispatches the exact offer
index outside the screen lock. The action receives the original revision
and may return replacement quotes. The mod owns inventory settlement and
the backing cell's state. A cycle action carries no offer index.

### Dispenser mob publication (`moddedmc:dispense_mobs` v1)

`DispenseMobs::register` attaches a saved-mob planner to an item the caller
registered. The planner borrows the world, dispenser position, facing and
exact selected stack. It may emit one registered mob, its saved NBT and
placement coordinates. The host validates the destination and root UUID,
then journals one item debit from the native dispenser and the pending mob
publication together. Rejected plans leave the selected stack intact.

### Dispenser target interception (`moddedmc:dispense_target` v1)

`DispenseTarget::register` attaches a callback to a content block owned by the
registering mod. When an actual native dispenser selects a nonempty stack and
faces that registered block, its target callback takes priority over item-specific
and ordinary dispensing. The callback borrows the exact target state, position,
selected saved stack and a synchronous transaction. `TargetDispense::compare`
journals an exact target entity snapshot replacement and the selected native
slot replacement together. An empty replacement stack means the slot is cleared.
Only one successful comparison is accepted per callback. Publish gameplay
results after a successful comparison; a rejected or absent comparison retains
the selected stack and produces the native failure effect without fallback.
The host owns native dispenser effects. The callback and transaction handles
must not escape the synchronous call.

### Workstation profession lookup

`moddedmc:mobs` v1 appends `workstation_profession(state, out)`. It resolves the
native point of interest for a block state and emits the namespaced villager
profession through sink key zero. A POI without a job returns `minecraft:none`.
The operation returns false for a state without a POI. SDK:
`MobsExtension::WorkstationProfession` and `Mobs::workstation_profession`.

`moddedmc:mobs` v1 also appends `cycle_current_villager_offers(player)`. It
checks the player's live merchant screen and finds its native villager by
the trading player UUID and screen sync ID. The native check still requires
zero trade XP and no active payment. The companion key prefix
`moddedmc:merchant/` dispatches a normal press action within merchant screens.

### Structure cells (`moddedmc:structure_cells` v1)

`moddedmc:structure_cells` v1 starts with a byte size and provides two operations.
`capture` accepts inclusive corners in either order and returns one uncompressed
26.3 structure-template NBT compound, up to 65,536 cells. Relative positions
begin at the lower corner. Air is omitted from the block list. The palette uses
registry names and full state properties. The selection must fit entirely in the
dimension's build range and be loaded. Block-entity data and entities are outside
this snapshot contract. The mod owns player authorization, storage and placement.

`transform_state` applies vanilla horizontal mirror before clockwise rotation to
one exact runtime state. Mirror values are 0 for none, 1 for left/right (Z), and
2 for front/back (X). Rotation is 0 through 3 quarter turns. Invalid arguments
return `UNLOADED_STATE`. The mod transforms relative positions and checks the
destination before writing them.

### Active content entity ticks

The `moddedmc:content` v1 tick-end callback at byte 224 runs serially after native world
simulation. It receives the borrowed world, completed overworld game time,
position, exact state ID and process-local entity incarnation. The time is
the same value as `World::game_time()` in every dimension. Single steps and
sprints dispatch once per eligible entity for each completed simulation
tick. Eligibility uses the engine's active chunk set and requires loaded
terrain and a matching live content entity at dispatch. Frozen waits and
inactive intervals produce no callbacks. Order between entities is unspecified.

Callbacks may make synchronous world calls. Match any fresh entity snapshot
against the supplied state and incarnation before applying a compare-and-set
edit. The host releases its world locks before the call. The world borrow
ends when the callback returns. Register in the SDK with
`Content::on_active_entity_tick_end(reg, blocks, callback)`. This registration
is independent of the start-of-tick and external NBT callbacks.
### Native merchant offers (`moddedmc:merchant_offers` v1)

`MerchantOffers::count` reads the current offer count of a villager or wandering trader and initializes its native offers if necessary. `accept_use` passes the chosen offer's base cost and result as complete item stack NBT to a synchronous receiver. An accepting receiver increments the live offer's use count once. A declined receiver leaves the offer unchanged. Keep the receiver scoped to the consumer's own state because the merchant's offers remain locked during the call. Use the shared checkpoint APIs if the operation also needs recovery across independent saves.

### Native block loot transforms

The appended `moddedmc:content` v1 field `on_native_block_loot` registers one
callback per mod during content registration. Require the field in
`Mod::start` using `Content::require_native_block_loot()`. The Rust SDK
passes a `NativeBlockDrop` with a borrowed world, position, exact original
state ID, optional full named-root block entity NBT (captured before
destruction), and the complete named-root rolled item stack NBT including
its item ID, count and persistent components.

The callback runs after the native loot table and its tool, enchantment,
explosion and other conditions, and after native block entity item
components have been collected, but before spawning or explosion-stack
merging or delivery by a wrench. It transforms rolled loot for vanilla blocks
and for modded blocks with block entities. Creative player breaks and empty
loot skip the callback.

Return `NativeBlockLootResult::Keep`, `Replace(bytes)` or `Discard`.
Raw C callbacks return 0 (keep), 1 (replace by sending one complete stack
through the sink with key 0), or 2 (discard). The host keeps the original
on invalid or missing replacement, including invalid count, excess stack
size or oversized NBT; input snapshots over the existing NBT limits bypass
the transform. Callbacks compose in mod registration order and subsequent
callbacks see the current replacement stack, with the original block
preimage unchanged. A discarded stack stops the chain.

All inputs are borrowed for the synchronous call. Do not reenter loot
generation, change the breaking block or retain borrowed handles. SDK
panics fall back to keeping the current stack.

`Content::require_content_block_loot()` checks the appended
`on_content_block_loot` field at byte 216. Register one read-only callback for
the mod's own blocks. It receives the same saved pre-break block entity and
rolled stack. Return `None` to keep the stack or return the complete replacement
list, including an empty list to discard it. Raw callbacks return true and send
consecutive sink keys starting at zero. An invalid stack or a batch larger than
`MAX_BLOCK_BREAK_DROPS` rejects the entire replacement. A mod can use
`ItemStacks::portable_block_entity` to carry the snapshot into placement and
return loose contents when the packing operation exceeds the saved-stack limit.

## Block entity presentation (`moddedmc:block_entity_presentation` v1)

The standalone size-prefixed table exposes `publish(world, position,
max_distance, snapshot) -> bool` (offset 8, table size 16 on 64-bit hosts).
The mod supplies its viewing distance limit in blocks (1–128) and an UTF-8
JSON object of at most 4096 bytes containing only public visual fields. Empty
bytes clear the presentation. Unknown, unloaded or non-mod block entities and
invalid snapshots are rejected. The host copies the snapshot; no saved block
entity data is exposed automatically or modified.

The existing companion custom-payload transport sends version 1 JSON on
`moddedmc:block_entity_presentation`: `x`, `y`, `z`, `kind` (registered block
ID), and `snapshot` (object or null to clear). Only players holding the chunk
and within the supplied three-dimensional distance receive snapshot data.
Changes and newly eligible viewers receive the current snapshot; repeated
identical publishes do not resend it. A null snapshot clears presentation for
previous viewers still tracking the chunk when they leave range, the block
entity is removed or the mod clears it. Clients discard state on chunk or world
unload. Snapshots are transient; mods republish when their block entities load.
Client rendering is independent of this interface. The companion recognizes
the optional snapshot field `item_model`, a resource-pack item model ID
(for example `"example:station/tool"`). It displays that model centered
1.25 blocks above the block origin; omitting the field hides the item.

## Equipped block tooltips (`moddedmc:block_tooltips` v1)

The size-prefixed table exposes `register(reg, block, read) -> i32` and
`update(world, tick, head_item) -> bool` (offsets 8 and 16), and the appended
`update_worn(world, tick, head_item, wearers) -> bool` (offset 24, size 32 on
64-bit hosts). `wearers` holds concatenated 16-byte UUIDs of players wearing the
item outside the head slot, such as a Curios head slot; their frames carry
`"worn": true` so the companion skips its own head-slot check. The SDK falls
back to `update` on older hosts. Require it during mod startup with
`moddedmc_api::block_tooltips::require()`. Register each provider after
staging its block; an empty block ID registers the callback for all blocks
staged by that mod. Registrations are owner-scoped and committed only with
the mod's content. Duplicate or foreign registrations are rejected.

The callback receives a borrowed `Context` prefix (size 64 on 64-bit hosts):
world, block position, live state ID, block entity incarnation, viewer
sneaking state and canonical block entity NBT. Return false for no tooltip,
or emit one JSON object at sink key zero using `block_tooltips::emit`.
Do not mutate gameplay state, retain pointers or unwind across the callback.
Use `services::with_borrowed_world` for synchronous read-only queries;
copy data needed beyond the callback. The host rechecks the target's live
state and incarnation before sending.

Hosts supporting the hit extension append `abi::Vec3` at offset 64
(`HitContext`, size 88 on 64-bit hosts) and advertise the extended size.
`unsafe { block_tooltips::hit_location(context_ptr) }` reads the exact
world-space intersection of the already validated, loaded-only viewer ray,
or returns `None` on an original-size host. Pass the original raw callback
pointer; do not construct a pointer from a borrowed prefix or assume a
missing location is the block center. Existing callbacks and table offsets
are unchanged. The intersection is borrowed inspection data only; it does
not expose a player handle or grant permission to mutate the world.

The JSON schema is:

```json
{
  "icon": "example:inspection_item",
  "lines": [
    {"parts": [{"key": "example.tooltip.title", "fallback": "Machine", "color": 16777215}]},
    {"indent": 1, "parts": [{"number": 12.5, "color": 5636095}, {"text": " FE/t"}]}
  ]
}
```

The optional icon is an item model identifier (defaults to the equipped
item). Each of up to 32 rows has an optional indentation of 0–4 and up to
eight styled parts. A part selects exactly one of literal `text`,
translation `key` (optional `fallback` and up to eight string or numeric
`args`), or finite `number`. Optional RGB `color`, `bold`, and
`italic` apply to that part. Empty rows separate sections. The entire
provider JSON is limited to 8192 bytes. Client translations and number
formatting are applied at presentation time.

Create calls `update` once per world tick, outside machine locks, with
`create:goggles` as the required head item. Add-ons register their own
providers; they must not call the update themselves. Only the equipped,
live viewer receives the result for their actual loaded block outline
target, within interaction reach. The host samples every two ticks,
coalesces identical updates and refreshes the 16-tick client lease every
eight ticks. Invalid targets clear the previous frame. The client also
checks its local target, equipment, dimension and loaded chunk, and drops
leases on disconnect or expiry. This is ephemeral viewer-local
presentation, not a saved block entity or a broadcast.

## Text localization (`moddedmc:text_localization` v1)

The size-prefixed table exposes `resolve(component_json, sink) -> bool`
(offset 8, size 16 on 64-bit hosts). In Rust, require it during startup
with `text_localization::require()` and call `resolve(&str)` during
gameplay after mod resources have loaded. The return is owned UTF-8 plain
text; an empty valid component succeeds, while invalid input returns
`None`. The ABI emits exactly one value at sink key zero on success and
none on failure.

The resolver uses server English (`en_us`), including the vanilla language
table and shipped `assets/*/lang/en_us.json` from accepted native mods.
Mod keys take precedence over vanilla; among shipped files, the first
accepted asset root wins, with namespaces visited in sorted order.
Translations support sequential `%s`, one-based positional `%2$s`, repeated
arguments, `%%`, nested components, literal text and ordered `extra` children.
Missing keys use the explicit fallback or original key; malformed format
strings are displayed literally. Style and event metadata do not affect
the returned text and are never executed.

The input is limited to 16 KiB of JSON, 32 component levels, 1024 component
nodes, 64 KiB of UTF-8 output and 1 MiB of cumulative emitted text during
resolution. Oversized or malformed components and contextual content
(selectors, scores, NBT, keybinds and sprites) fail without partial output.
This interface performs no world reads, commands, network operations or
client-language negotiation. Consumer-specific display length constraints
remain with the mod.

## Train schedule conditions (`create:schedule_conditions` v1)

Add-ons depending on Create may require the size-prefixed service using
`services::create_schedule_conditions::require()` and register a unique
namespaced condition ID, display label, icon (vanilla item ID or custom item
model ID), default UTF-8 configuration, validator and evaluator during their
registration callback. The service rejects duplicate IDs and invalid defaults.
On 64-bit hosts the registration table is 16 bytes (callback at offset 8);
the borrowed evaluation context is 56 bytes (settings at 8, saved context at
24, energy pointer at 40, carriage count at 48).

Use `require_station()` for waits that depend on simulation at the docked
station. The 24-byte table advertises the context size at offset 16.
A 64-byte context appends station chunk activity at byte 56. Read it with
`station_ticking(context)`. A missing station, unavailable world or older
context returns `None`. Both active and inactive waits must keep waiting
in that case. The original energy callback can still read the 56-byte prefix.

The evaluator receives one stored-FE value per available carriage, sourced
from Create's authoritative captured storage controllers; member blocks,
interface aliases and render entities never contribute extra values. An
unavailable carriage is omitted. An invalid captured storage group fails
closed. Values are read synchronously from the current train, not an energy
transfer quote or an independent store. Callbacks must not mutate the train,
reenter Create, retain pointers or unwind across the C boundary.

Return `INVALID` (0), `WAITING` (1) or `READY` (2), optionally writing
replacement UTF-8 persistent context at sink key 0 and waiting status at
key 1. Strings are copied before the callback returns; duplicate/unknown
keys, invalid UTF-8 and oversized results reject the evaluation. Omitted
keys retain the previous values. Configuration and context are bounded to
1024 bytes each; status to 256 bytes. The stock companion schedule editor
supports a bounded text configuration (64 characters), or the registered
default when no text is supplied. The selected condition and configuration
survive reclaiming the schedule, and the running context/status and ready
latch survive restart. A completed condition is reset at the next scheduled
stop. A missing provider waits with an unavailable status.

The current station/mail schedule model supports one add-on wait condition
for its departures; the ordinary five-second delay remains unchanged when
no condition is configured. The add-on owns the comparison, units, status
format and any lazy evaluation semantics; Create owns the runner, UI and
carriage lifecycle.

## World points of interest (`moddedmc:world_points` v1)

`world_points::require()` provides two synchronous, read-only queries.
`points` accepts a vanilla POI identifier or `minecraft:beacon` and returns
matching positions in loaded terrain within a spherical radius up to 128 blocks.
All occupancies are included. Beacon positions come from the loaded block entity
index because vanilla does not give beacons a POI type.

`beacon_beam` returns sections from bottom to top, each with a packed 24-bit RGB
color and height in blocks. An inactive or obstructed beacon returns an empty
list. An unavailable cell or a different block returns no result. Both queries
borrow the world and their result sinks only for the call.

## Movement and riding extensions

`MobAiExtension::NavigationQueries` appends `navigation_score` and
`navigation_reaches` to `moddedmc:mob_ai` v1. The score contains the native
mob's walk-target preference and the navigator's path malus for a loaded cell.
Use a reachability probe before committing a destination with `walk_to`.
The probe uses the same navigator and living body as `walk_to`, including
a controlled native mount. It leaves the current destination and path intact.
An unavailable mob or cell returns no result; a failed search returns false.
`Entity::navigation_state` reports the active navigator, including that mount.

`MobAiExtension::NavigatorSelection` selects a registered mob type's ground,
flying, swimming, breaching-swimmer or amphibious navigator on spawn and
reload. The carrier still supplies movement control and travel.

`MobAiExtension::BoundedRoutes` previews a path without replacing active
navigation. `NavigationQuery` sets a node limit including the starting node
and can exclude water nodes from ground searches. A nonempty partial path
can qualify. Inspect its actual body-centered endpoint, then pass the same
query and approved endpoint to `follow_navigation_route`. The host searches
again, checks the node cap and endpoint, and stops the installed route if
nearby terrain changes require recomputation.

`mobs::require_physics()` checks the appended `moddedmc:mob_lifecycle` v1
extension. A registered travel override receives native input at the ordinary
travel stage. Returning true completes that stage with mod-owned movement.
Native block contacts, pushing and subsequent lifecycle work still run.
Returning false allows the existing input substitution and carrier travel.
Native pose, movement collision, yaw-relative acceleration and loaded block
slipperiness are available independently of the travel callback. The appended
`travel_state` query returns the native movement-control speed and jump flag
for registered mod mobs.

`Actors::require_seat_policies()` checks the appended
`moddedmc:native_entities` v1 extension. After configuring stable seats, pass
one `SeatPolicy` per seat or an empty slice to clear the rules. A policy can
limit rider classes even on forced mounts, rotate selected riders with the
vehicle, clamp their yaw, and search for a floor and a feasible rider pose at
the seat's horizontal position. If the floor search finds no position, the
host tries the configured exact seat dismount and then native dismount rules.
Both exact seat points and configured floor candidates try the rider's
allowed poses in order, using live dimensions and applying the first pose
that fits. Players can crouch or crawl beneath low ceilings.
Policy is restored by the mod's load callback, alongside the seat geometry.

The appended block-world random extension (bytes 688 and 696) exposes
bounded Java-compatible integers and doubles in [0, 1) from a shared
world-seeded gameplay stream. Require WorldExtension::Random. Invalid bounds
or worlds return -1 for integers and NaN for doubles.

### Passive boat movement (`moddedmc:boat_physics` v1)

`boat_physics::require()` provides a passive boat step for a world-space hull
and eye position. It samples loaded terrain to apply fluid buoyancy, land
friction and gravity, and returns the air-to-water entry displacement and
the water contact at the eye. The caller owns propulsion, collision clipping
and any extra lift.

### Native biome selection and surface rules

`moddedmc:worldgen_biomes` v1 provides `register_selector`, `register_surface`
and `sample_climate`. Use `worldgen_biomes::require()` from `Mod::start` so
registrations are staged and frozen before world creation.

A selector applies to noise generators with a preset or explicit multi-noise
biome source. The registered list names possible results from the final biome
registry, including biome JSON in the mod's bundled datapack. Each callback
receives the world seed, dimension ID, quart position, six quantized climate
values, and the original biome. It returns a zero-based index into its declared
candidate list or `NO_BIOME_CANDIDATE`. Unknown candidates and out-of-range
indices fall through. Selectors run in ascending registration-ID order until
one returns a valid candidate. An empty dimension list matches all dimensions.
Candidate biomes also participate in structure eligibility and feature ordering.

The callback's borrowed sampler exposes up to eight additional climate samples
from the same router. Quart coordinates must be within ±7,500,000 horizontally
and ±512 vertically. The sampler is valid on that generation thread only for the
duration of the callback. Callbacks must be deterministic and may run concurrently.
The wrapped biome source is used for generated palettes, structure checks and
biome lookups.

Surface rules run during the normal noise surface pass on default terrain.
They receive the selected terrain biome, current position, original surface
result, dimension height and sea level, stone depths, fluid height and
preliminary surface. Bedrock chosen by the base rule is preserved. A callback
returns a resolved runtime state ID or `UNLOADED_STATE` for no override.
Invalid state IDs fall through. Empty dimension and biome filters match all.
The first valid rule in ascending registration-ID order wins. Surface rules
apply to fresh generation and use the engine's native block placement and
block-entity initialization.


### Block outline with fluids

The appended `moddedmc:block_world` v1 field `outline_with_fluids` at byte 760
(table size 752) compares each block outline with the native liquid shape.
It includes sources, flowing fluid and waterlogged states. The closest hit wins
and the block wins a tie. An unobstructed trace returns its end position. Invalid
inputs or a crossed unloaded chunk return failure without loading terrain.
Require `WorldExtension::OutlineWithFluids` and call `World::outline_with_fluids`.

### Native configured features (`moddedmc:worldgen_configured_features` v1)

| Interface | Operation | Contract |
| --- | --- | --- |
| `moddedmc:worldgen_configured_features` v1 | `register(reg, id, radius, tag, place)` | Startup-only registration of a configured feature type in the owning mod's namespace. Reference the registered ID in `data/<namespace>/worldgen/feature/*.json`. The vanilla placed-feature pipeline selects placement positions, applies biome and height filters, and supplies its random stream. The callback receives the origin, minimum Y, registration tag, and borrowed JSON configuration (up to 64 KiB). |
| `moddedmc:worldgen_configured_features` v1 appended | `register_placement_filter(reg, id, allowed)` | Register a fixed filter in the owning mod namespace before world load. Datapacks reference its ID as the placement modifier type. At its position in the modifier list, it either passes the position through or rejects it without reading randomness. The setting is applied at startup. |
| | `read`, `replace`, `replaceable`, `has_water`, `face_sturdy`, `ocean_floor_height` | Synchronous decoration-region queries. The registered horizontal radius (0–128 blocks) and the engine's available generation neighborhood bound all access. Writes compare the exact state, affect only chunks still being decorated, preserve vanilla block entities, and create default native block entities where needed. Ocean floor returns the exclusive generation heightmap entry. |
| | `next_int`, `next_float` | Consume the live placement random stream. Integer bounds must be positive and are exclusive. Floats are in [0, 1). Callbacks may run concurrently, so mod-side content state must be thread safe. SDK: `worldgen_configured_features::require()`. |

### Native procedural structures (`moddedmc:worldgen_procedural_structures` v1)

Register a configured datapack structure ID before worlds load. The engine uses
the normal structure set, biome filter, generation step and locate pipeline.
The start callback receives the seed, candidate chunk coordinates, height
bounds, sea level and a registration tag. It can query quart-coordinate noise
biomes and the generation heightmap, consume the start's random stream, and
emit up to 2,048 pieces within eight chunks of the start.

Each piece has inclusive block bounds and up to 4 KiB of opaque payload copied
during discovery. The total payload limit is 256 KiB per start. The placement
callback can read and compare-and-replace states within the intersection of
the piece and the chunk under generation. It also receives the supplied
generation random stream. Callbacks are synchronous and may run concurrently.
The engine reconstructs procedural pieces from the seed and generator when
needed. SDK: `worldgen_procedural_structures::require()`.

Version 2 adds `replace_with_block_entity` and `next_i64` for the placement
callback. Call `Structures::require_block_entities()` at startup. Supply one
Java NBT compound with a named root (at most 64 KiB). The host checks the
expected state, rejects occupied or pending entities and derives the entity ID
and position from the replacement block and target cell. The signed 64-bit
draw uses the piece random stream, including for container loot seeds.

### Create ladders (`create:ladders` v1)

Tag add-on metal ladder blocks `create:metal_ladders`. Forward normal item use
on those blocks to `Ladders::use_block`. The add-on's placement callback reads
`assisted_state` for the target position and returns the selected state during
the synchronous placement call. Create handles the item debit, the saved
waterlogging state, and wrench use for all tagged ladders.

Registered ladder-shaped blocks in `moddedmc:floating_ladders` can be placed
and remain in the world without a backing block. They retain the standard
ladder collision plane and waterlogging.

### Create tracks (`create:tracks` v1)

The Create add-on service registers one standard-gauge track's block, item and
track states in the caller's registrar. The material ID identifies track
segments in the saved graph. The provider owns placement, graph reconciliation
and persisted curves. The caller forwards its content events from the world
tick and the held track's use callback. All registrar, world, event and item-use
borrows end at the return of the synchronous call.

`register_without_collision` extends the v1 table for standard-gauge tracks
with empty collision geometry. The original `register` callback still supplies
Create's flat-track collision. Call `Tracks::require_without_collision` before
registering a material that needs the extended table.

The optional register_mixed_crossing entry registers the add-on carrier for
standard-gauge tracks that cross without connecting. It takes the block ID,
display name, graph material and resource location prefix for the piece models.
The block entity saves PrimaryMaterial and SecondaryMaterial in the upstream
axis order. Model locations are <prefix>/<material-path>/<track-shape>.
Call Tracks::require_mixed_crossing before registering.

`register_gauged` appends narrow and wide track registration. The callback
borrows the same material and model identifiers as `register`, then takes the
gauge (1 for narrow, 2 for wide, 3 for monorail) and a collision flag. Create keeps the gauge with
the registered material, applies the release's gauge-specific outline and curve
radius, and retains the material identifier in saved curves. Call
`Tracks::require_gauges` before using the appended entry.

`Tracks::add_bogey_sizes` pairs two already-registered bogeys of the same gauge.
Station assembly places the small bogey by default and switches the existing
block between sizes without spending another casing. Narrow and wide gauges
each accept one default pair. Monorail registers one fixed-size bogey by passing
an empty large ID. Call `Tracks::require_bogey_sizes` before use.

### Mob containers (`moddedmc:mob_containers` v1)

Request `interaction::require_mob_containers()` during initialization.

- `capture` uses the physical hand from a live mob interaction. The encoder
  receives the checkpointed root without passengers. It must only inspect
  those bytes and return one filled item or decline. A single container
  becomes the filled item in place. A stack loses one container and the
  player receives the filled item in inventory or as an overflow drop.
  Creative players also spend one container. The mob removal and all outputs
  share a journal entry.
- `release` uses the physical hand from a block interaction. Supply a mob
  identifier, the saved root, a loaded destination and one serialized empty
  container. Empty root bytes request a fresh vanilla mob. Survival returns
  the empty container in place. Creative keeps the filled container and
  releases a copy with a fresh UUID. The host checks the carrier type,
  collisions, passengers and duplicate identities before publication.
  The SDK returns the physical hand for follow-up effects on success.
  The ABI result is 1 for main hand, 0 for offhand and -1 on failure.

Both operations require player saves. On success return `UseResult::Consume`
and leave the hand alone. On failure neither participant changes. The mod
chooses the eligible mobs and container items and handles feedback.

### Mob and hand transactions (`moddedmc:mob_hand_transaction` v1)

`interaction::require_mob_hand_transaction` accepts the original two-word
table. Call `MobHandTransaction::require_entity_edits` during startup to
require the appended `compare_entity` field at byte 16 (table size 24 on
64-bit hosts).

`compare` settles a registered mob's exact opaque state and the physical
player hand in its entity-use callback. The hand may be an unchanged guard.
If the held stack is consumed, a supplemental debit can draw the same item
from the remaining inventory. An optional returned stack fits into inventory
first and publishes any overflow as a durable drop. An optional registered
archive edit participates in the same journal decision.

`compare_entity` uses the same callback and journal. A registered mob may
also update one of its native hands (0 main hand, 1 offhand). Both the live
equipment and the saved entity record must match the expected stack,
including count and components. Empty bytes represent an empty hand. The
equipment, opaque state and player edit share one journal decision. Set
`suppress_drop` for a presentation copy whose authoritative inventory is
in the mod payload. It persists a native drop chance of zero for that slot.
Omitting equipment leaves both native hands alone.

For a native actor, `compare_entity` requires changed player and actor
images and accepts no equipment or returned stack. Both operations require
the original clicked target and borrowed hand. A successful commit mirrors
the result to the callback, suppressing normal hand writeback. Stale
preimages, mounted targets and invalid or ambiguous saved roots fail closed.

### Journaled mob replacement (`moddedmc:mob_replacement` v1)

The replacement operation compares the complete loaded root snapshot of a
vanilla villager or iron golem from MobStorage and reserves a fresh UUID
for a private registered mob.
Optional staged block-use payment and saved archive edits are committed with
retiring the old root and publishing the new one. The source must be awake
and unmounted. The inverse operation retires a registered root and publishes
its waking villager snapshot and optional equipment drops. Success means
publication is durable and may still be queued. The purchase operation also
compares a clicked registered merchant's stock while settling payment. Its
optional second root must match a complete villager snapshot.

### Native actor rider transactions (`moddedmc:actor_rider_transaction` v1)

`native_entity::require_rider_transaction` compares a native actor payload
and the opaque state of a directly mounted registered mob. Both state
changes share the journal entry for the actor's persisted root. The exact
passenger UUID, position, carrier and topology are preserved. Other occupants
remain in the same root. A stale payload, missing or duplicate passenger, an
edited passenger carrying its own passengers, or an unavailable checkpoint
rejects the transaction.

`native_entity::require_rider_data_transaction` additionally checks for the
appended `compare_with_data` entry. It takes an optional actor payload edit,
one required rider payload edit and up to 32 exact actor compound edits.
Namespaced compound keys use the same rules as actor transactions. The actor
must supply a payload edit or at least one compound edit. All participants
use the same root checkpoint and callers own resource accounting.

`moddedmc:atomic_give` v5 appends `give_mob_or_drop` after the full v4
prefix. It accepts the exact registered mob UUID and state preimage, an
optional complete stack and optional registered archive edit. The loaded mob
state, inventory credit, owned overflow and archive share one durable
decision. An empty stack supplies no inventory credit. Use this outside
staged hand interactions and recheck the mod's authorization immediately
before the call.

Small Ships publishes `smallships:supply` v1 on hosts with that operation.
It exposes the hull's damage, speed and cannonball storage status. An admitted
NPC helm can request a repair or deposit a component-preserving cannonball
stack in the first empty cargo slot. The provider settles the hull or cargo
image with the caller's exact rider debit. Invoke settlement outside an
entity tick so the checkpoint can acquire both mutation guards.

`WorldExtension::LocalRain` appends `World::raining_at(position)` at byte 768
(size 776). It uses the native heightmap, sky exposure and biome precipitation
checks for a loaded cell, including the distinction between rain and snow. The
SDK returns `None` for unavailable cells or hosts. The query never loads terrain.

`MobAi::require_native_panic_state` checks the 304-byte mob AI v1 prefix.
`remember_attacker` at byte 280 refreshes native last-hurt memory against a
living entity in the same world, or clears it when passed -1. `set_sprinting`
at byte 288 changes the native sprint flag and its movement attribute modifier.
Both operations mutate only registered custom mobs.
`sample_land_pos` at byte 296 returns a candidate using the native land
destination scorer and optional away direction. It samples without starting
navigation. Horizontal and vertical radii are bounded by 64 and 32 blocks.

`WorldExtension::BeehiveHarvest` appends `World::harvest_beehive` at byte 792
(size 800). On a matching loaded native hive state, the operation resets the
honey, releases the saved occupants and updates the comparator. The raider must
be in the world and mob griefing must be enabled. The caller supplies the
bounded nearby bee radius, anger duration and time to stay out of the hive.
A successful result is the prior honey level, which the caller can use for drops.

The size-checked `World::bottle_full_beehive` suffix handles no-player native
bottling separately. It matches an exact loaded full Beehive or Bee Nest and
admits one synchronous payment callback. A callback that declines does not
release bees and restores the original state if the same hive still owns the
cell. A paid harvest attempts the normal unblocked, weather-appropriate
release without delivering nectar or setting an anger target. The callback
owns one funded input and output and must not reenter or mutate the hive.

### Create package unpacking

Create publishes `create:package_unpack` v1. Add-ons can associate a custom
block with a pure planner and a post-commit callback. The planner receives the
complete target snapshot and a bounded NBT payload with the saved package stacks
and first crafting pattern. It returns replacement target NBT or refuses delivery.
Create settles the pending package and target in one durable multi-entity compare.
A registered planner owns the path for that block, including refusal.

Farmer's Delight publishes `farmersdelight:pot_unpack` v1 for the six cooking
ingredients. It reads exact saved slots, enumerates recipe ingredient matches over
sampled item IDs, composes an edit against the supplied snapshot and refreshes
menus, comparator output and cooking after settlement. Central Kitchen uses the
same cooking recipes and tags as the pot.

`moddedmc:archive_item_transfer` v6 appends `compare_levels` and `compare_points` to the v5 prefix.
The SDK exposes it as `player_transactions::require_archive_level_transfers`.
It compares and journals the archive, player slots, selection and cursor,
optional loaded cell and native experience-level debit together. Creative
players pay zero levels. The host scales progress as in a native level debit.
The point entry point compares absolute spendable point totals and also serves creative players. Both entry points reject dropped-item edits.


### Carried storage services

`api::services::carried_storage` defines the cross-mod
`<package>:carried_storage` v1 table. An endpoint is a borrowed world and
player, a physical inventory slot, and the complete expected saved stack.
Queries and simulations leave both endpoints unchanged. Amounts are item
counts, millibuckets, and FE. An applied transfer settles only the provider's
endpoint. Consumers own the other endpoint and must arrange conservation
across providers independently. A visitor must not reenter the service.

Sophisticated Backpacks publishes `sophisticated-backpacks:carried_storage`.
It checks the exact carrier and archive, respects linked and Inception routing
and the installed filters and rates, and journals real mutations against the
player inventory and cursor custody. The appended fluid resource calls preserve
an opaque component patch up to 4096 bytes and compare it exactly alongside
the ID. The plain-fluid prefix continues to address the empty patch.


The append-only `EnchantmentsV1::apply_tagged` operation applies the native
cost-based enchantment selector to a saved stack and a resolved enchantment
tag. It emits the proposed stack without mutating equipment or inventories.


`EquipmentV1::on_equipment_conversion` observes an owned stack retained by a
one-to-one mob conversion. The engine calls it after native conversion setup
and before the new mob is published. The two entity handles and saved stack
are borrowed synchronously. `inherit_max_health` copies one named permanent
modifier and preserves the health fraction if the outcome has no such modifier.


The appended `BlockOutputV1BreakContext::protect_with_context` registration
adds the acting player when present and the native item-drop policy. It runs
before a protected cell changes and outside the ordinary mutation gate. The
callback must complete the exact journaled replacement before returning true.
Older protection callbacks still receive their original arguments.

### Non-player secondary split (`moddedmc:non_player_break_split` v1)

Optional ordinary native destruction callback operation. Pass the current
`NonPlayerBreak` event and two to eight exact, loaded, face-connected cells of
the clicked registered block kind. Exactly the clicked cell is removed to its
native air/water replacement. Every survivor has its same block kind, exact
incarnation and full old/new content data; unchanged cells can be read guards.
An optional changed archive must already exist and belong to the same module.
No player, remote world, item input, replacement vanilla block or archive
creation is admitted. This does not change the old group-removal interface.

Call once, without first asking the old event for loot. The Host evaluates
the clicked cell's native loot, including the destruction context and block-drop
gamerule. It accepts zero or one same-kind singleton shell, preserves its actual
components, and refuses other results intact. Surviving cells, the optional
changed archive and any deferred shell share the existing guarded decision.
Failure after claiming this operation refuses the event; never retry or run
a second break/drop path.

### Grouped block removal (`moddedmc:block_break_output` v1)

The independent `moddedmc:block_break_output` v1 table provides
`BlockBreakOutputV1::break_cells` and `on_non_player_break`. SDK `BlockOutputs::require_multi_cell_break`
checks availability. The call takes 1–8 distinct loaded custom cells, exact
state/incarnation/NBT preimages, their air or water replacements, a member
index for the drop position, up to 64 complete saved item stacks, and an
optional registered archive CAS (including absent preimages). Entity-less
cells use incarnation zero and no NBT. Zero stacks honor no-drop destruction.
All preimages are validated and flushed under the same checkpoint; one
durable decision commits the replacements and archive and defers the item
batch through the existing publication journal. No player is synthesized.
Call outside native mutation locks, such as the protected-break or completed
player-break hook, and honor the supplied drop policy. Invalid, stale or
duplicate cells, invalid stacks or a stale archive reject the entire call.

`BlockBreakOutputV1::on_non_player_break` is an optional scoped
interception for explicit non-player destruction of registered custom cells
(native break, command destroy, and explosion). Use
`BlockOutputs::require_non_player_break` to require it. It does not reserve
ordinary state writes or placement as `protect_with_context` does. Existing
protected callbacks and player mining callbacks retain precedence. The
callback receives the original state and position, native drop policy,
whether the destruction is explosive, and an optional decay radius. Return
`Pass` without changing the world to let native destruction continue;
`Denied` leaves the cell intact, including for explicit destroy commands;
`Committed` means the mod has durably settled the removal and all drops.
The host suppresses ordinary destruction and loot after a committed decision.
`NonPlayerBreak::drops_at` rolls native loot for an exact loaded cell owned
by the same mod, using the original tool, explosion and loot context.
Call it once for the selected output member; it does not spawn stacks and
returns an empty list when drops are disabled. The context and its loot
function are borrowed for the callback only. Commit through `break_cells`
or another exact output operation, outside native mutation guards. As with
other journaled operations, unavailable checkpoints fail closed. If a live
tick holds the mutation fence, break output allows up to four retries before
settlement starts. Each attempt releases the entity gate before waiting.
The callback, loot roll and journal decision run at most once.

## Small Ships helm services

Small Ships publishes `smallships:operator` v1 for hull identity, heading,
sail state and sail requests from the current helm. The SDK also maps hull
identity to the Small Ships mount IDs used by Recruits.

## Equipped mob attacks

moddedmc:mob_ai v1 appends attack_equipped at byte 264 (table size 272
for the prefix on x64). It takes the same world, attacker, target and base amount as
attack, applies native main-hand weapon damage and post-hit enchantments,
and reports whether damage was accepted. The mod still owns weapon wear.
The SDK returns None when the host omits this operation. The next entry at byte
272 is `clear_retaliation(mob)`. It clears the living mob's native last-attacker
reference while leaving its current target for the caller to handle.

## Small Ships broadside service

Small Ships publishes the optional `smallships:broadside` v1 service for
NPC helms. Its C table has a leading byte size followed by
`fire(world, ship, rider, yaw, pitch)` at byte 8 on 64-bit hosts. Call it
outside an entity tick. The provider checks the live helm, ship and gun
stations, and commits ready charges with their exact hold debits. A false
return leaves the caller able to retry. The existing sail service and
player broadside controls keep their original contracts.
### Save-wide item custody (`moddedmc:item_custody_audit` v1)

`player_transactions::require_item_custody_audit` checks physical stacks in
live non-player entity and block-entity NBT, saved block and entity regions,
and live and offline Ender chests. Nested serialized stacks are visited as
well. The synchronous predicate must only inspect the supplied saved stack.
The call returns false on a match or unreadable storage. This scan is intended
for operator recovery and may conservatively find a previously saved copy
until the region is flushed. The owning mod still compares its archive and
player delivery when it retires the old identity.

Version 2 adds `clear_external(world, own_key, ctx, conflicts)`, inspecting
foreign save-global NBT and JSON archives, including embedded canonical stack
byte arrays and live custom block data. Unknown top-level archive encodings
fail closed; historical snapshots may cause conservative conflicts. The
caller audits the excluded registered archive. SDK:
`require_external_item_custody_audit`.

### Managed inventory experience (`moddedmc:inventory_menu_experience` v1)

`Change::commit_experience` commits the proposed managed click, the mod's
archive and native XP orb outputs as one journal decision. The host assigns
orb UUIDs from the player UUID and menu revision. Recovery publishes the
saved orbs only after the player's inventory acknowledges the click. A zero
amount uses the ordinary archive commit.

Version 2 also supports a physical managed result through
`require_managed_content_experience`. Supply one or two nearby owned content
cells and, for an archive-backed view, its exact existing owned archive
replacement. The registered managed trial supplies the actor, inventory and
cursor; a mod cannot substitute a different player or fabricate a result from
an idle screen. XP orb publication and the physical/archive change share the
same decision as the actual click. The portable archive-only v1 is unchanged.

### Managed hotbar controls (`moddedmc:inventory_menu_hotbar_actions` v1)

An open managed view may opt in specific read-only controls to the real Java
number-key SWAP action (hotbar indexes 0-8, empty cursor). The action includes the
server's exact physical hotbar stack at the click. This routes the gesture only;
the mod must recheck the view, stack and backing state and settle the edit together.
It is independent of ordinary pickup and shift-click actions, and is not a catalogue
sample or a result payout. Other screens, offhand and unsupported hosts are unchanged.

Managed content CAS v13 can independently opt a read-only control into the
actual SWAP offhand slot (40). The existing 1–9 callback never receives that
gesture, and virtual clicks cannot supply it. `Action::offhand` lends the exact
physical offer, including an empty hand for a legal withdrawal. For a linked
disposal with no changed stock, the v13 comparison requires the one-use
offhand action, the unchanged cursor/selected stack, owned member snapshots and
the unchanged persisted bank. It changes only the actual offhand stack count;
ordinary exchanges still use their existing content and player settlement.

### Managed catalogue controls (`moddedmc:inventory_menu_managed_catalogue` v1)

Bind a catalogue handler and require `inventory_menu::require_managed_catalogue()`
before world load. After each managed open, call `allow` on the exact view with
a nonempty bit mask of read-only controls, a mask for quick-moves from
return-on-close inputs and a flag for player quick-moves.
Real inputs, result controls and native screen presentations cannot be samples.
The table holds the size and one function pointer at byte 8 on 64-bit hosts.

The existing managed validity check guards these clicks. Left and right pickup,
shift-click and single-item selection use the catalogue callback with its
existing button values and the managed context. Input quick-moves carry the
menu slot and its exact stack. With player quick-moves enabled,
shift-clicks from the player inventory include the physical slot and its stack.
Ordinary clicks on player slots and real input slots keep their normal behavior.
A stale projection resynchronizes without dispatching a transfer.

The callback runs outside the screen lock. Its saved stacks are borrowed
for that call. It may use native container withdrawal and deposit on this
registered view. The callback must still compare current stock and any
relevant backing inventory before moving items.

### Searchable catalogue panels (`moddedmc:catalogue_panel` v1)

A panel displays a page of samples without adding inventory slots. Negotiate
`catalogue_panel::require()` before world load. Use `available(player)` to
choose the page size. Open the managed menu, allow catalogue controls and
attach search input before calling `show`. Keep the physical menu usable for
clients without this extension. The table holds a size and two function
pointers at bytes 8 and 16 on 64-bit hosts.

Supply the native layout, optional texture, grid origin and dimensions,
search field and two existing scroll controls. Keep this geometry fixed for
the life of the view. Supply row-major saved stacks with positive stock totals.
The grid uses 18-pixel cells, up to 1,024 within a 512 by 640 screen. A page
has an 8 MiB saved-stack budget and a 512 KiB wire limit. If a refresh is too
large or changes the layout, the host retires the old page and restores
the searchable chest. On failure, recompute the physical menu's pagination.

Each successful refresh issues a new page token. The client sends only a
cell index, click type and button with that token and a sequence number.
The host checks the active view, player, cursor, cancellation and page again
before dispatch on the world tick. Use `GhostClick::panel_cell()` to distinguish
a sample from a physical slot. Empty cells support cursor deposits. As with
other catalogue controls, compare against live stock and use the existing
transaction for delivery. The display total grants no right to withdraw.

On a physical control slot, an item may supply a `moddedmc:catalogue_button`
compound in `minecraft:custom_data`. The companion draws the background and
icon from one `texture` under `textures/gui/` in the layout's namespace.
Supply `atlas_width`, `atlas_height` (at most 4096), `u`, `v`, `background_u`,
`background_v`, `hover_u`, `width`, `height` and optional `offset_x` in pixels.
Both layers must fit the atlas and the button must fit its 16×16 slot.
The click still targets the same physical slot. Use a named fallback item
for clients without the sprite.

Set `kind` to `action`, `focus` (focus search on open when `selected`) or
`viewer` (link typed text to the installed recipe viewer when `selected`).
The companion hides the viewer control without a viewer. Reading a previous
viewer search also requires the player to enable sharing locally during the
current connection.

### Managed workstation returns (`moddedmc:inventory_menu_return` v1, v2)

`Managed::open_returning` opens an exclusive managed menu with ordinary
per-slot limits. Each set bit in the nonzero return mask selects a real,
takeable slot. Control slots, infinite samples and bits beyond the menu are
rejected. A second open of the same live inventory is rejected, including
through the ordinary managed API.

Use a stable, player-specific inventory ID and persist the contents after
each accepted change. On close the host settles the cursor, then returns
selected slots in ascending order through the normal managed callback.
Each slot commits separately so its overflow can use the existing single-drop
journal. Without a durable player save, overflow stays in the backing record.
A rejected change stops the returns. Reload any remaining inputs on the
player's next open, including after a crash. The callback must accept a
valid return even when the workstation has gone away.

Version 2 keeps the v1 prefix and adds `open_dropping` at offset two
machine words. Call `Managed::require_ground_returns` at startup. Pass
`CloseInputs::Ground(mask)` to `Managed::open_with_close` to release
each selected stack at the player's block position with no pickup delay.
This leaves the player inventory unchanged and does not record a player
throw. Every drop uses the same durable transaction as its source slot.
Closing the menu without a durable player save or with an unsupported
spawn listener leaves the unpaid items in the backing record.
`CloseInputs::Inventory(mask)` retains v1 behavior.

### Workstation return slot (`moddedmc:inventory_menu_return_slot` v1)

During a managed change, `inventory_menu::require_return_slot()?.slot(&change)`
identifies the real slot being returned on close. The ABI returns its zero-based
index or -1 for ordinary edits, including quick moves and recipe placement.
This lets a workstation release locked inputs without treating the return as
a player pickup. The query borrows the current transaction and never commits it.

### Managed wide capacity recovery (`moddedmc:inventory_menu_recovery` v1)

The independent opt-in v1 table (24 bytes on 64-bit hosts) opens exact saved
wide slots after a capacity reduction, permitting an over-limit stack only in
a takeable slot. The configured insertion limit is unchanged. Optional pure
candidate capacity and conversion callbacks follow the ordinary wide menu
contracts. Existing wide menu entrypoints keep strict capacity admission.

`Managed::mutate_wide_recovery` requires a full exact count-bearing slot
preimage alongside the replacement and new limits. A replacement exceeding its
capacity is admitted only if it retains the same item and components and does
not increase that slot's saved count. Any open view must match the preimage;
the synchronous persistence callback must compare the corresponding backing
record and commit atomically, including when no view is open. Only success
publishes the replacement. Use `Managed::require_recovery` before relying on
this interface. `Managed::refresh_wide_recovery` is the read-only projection
path: its callback must only verify the backing snapshot. With an open view
the host compares over-limit slots against the current logical contents;
without one it validates the saved descriptors. Regular player/cursor stacks
remain native-size.

### Linked native fluid transfer (`moddedmc:linked_fluid_transfer` v1-v2)

`fluid_world::require_linked_fluid_transfer()` gives an adjacent registered
machine one exact native cauldron exchange with owned digital cells in a
different, already loaded dimension of the same save. The caller must be
dispatching in the machine's own local world with exact unchanged witnesses,
including the machine at the selected cauldron face. Remote participants
include exact owned changed stock and any unchanged route witnesses.

The selected cauldron must represent the entire plain water/lava move.
The caller computes the exact opposite digital credit or debit. Both world
fences are nonblocking and the cauldron and digital edits use one durable
commit. Missing, stale, full or busy participants do not move any fluid.
V1 admits no player payment, native source placement, remote provider
callback, chunk load, or cross-save transfer.

V2 appends `fluid_world::require_linked_machine_source_placement()`. The
registered machine's own local serial scope must pass its exact unchanged
adjacent cell and route witnesses. The selected loaded native cell must be
air or replaceable flowing fluid with no entity, within the current world
border. The opposite world supplies an exact owned digital debit for a
complete 1,000 mB of plain water or lava and unchanged route witnesses. Both
loaded dimensions belong to the same save. The source, its native fluid
tick, and the debit settle together before the placed source is published.
An existing source, solid cell, stale or busy route, or partial payment
refuses without mutation. This does not admit linked waterlogging,
displacement drops, or a remote registered fluid callback.

V3 adds exact native source removal through an owned linked Destructor.
V4 admits one whole plain cauldron exchange with an opted-in opposite-world
provider instead of owned digital stock.

V5 appends `fluid_world::require_linked_local_fluid_provider()`. A registered
machine in its owned local tick may settle one adjacent opted-in typed fluid
provider against exact opposite owned digital changes in another loaded
dimension of the same save. Local machine and Receiver witnesses are unchanged;
remote Controller and Transmitter witnesses are unchanged alongside the digital
credit or debit. The provider must quote the exact amount and its complete
physical cohort for the touched face; both worlds' preimages are fenced and
the changes share the existing journal decision. No new tick ownership,
legacy provider callback, archive, partial proposal, receipt or chunk load
is granted. A refusal spends neither side.

V6 appends `fluid_world::require_linked_machine_source_cohort()`. One
authentic adjacent machine tick may place or remove an exact native water or
lava source when both its local owned banks and the linked world's owned banks
contribute. The physical native cell and both owned cohorts share the existing
journal. Each world includes two unchanged route witnesses and at least one
changed bank; the native cell counts toward the same eight-participant budget.
A placement uses the scoped Constructor rule and retains its native fluid tick;
a drain accepts only a matching literal source, not flowing or waterlogged
cells. The world's border, both loaded owner cohorts, and the native cell are
checked before commitment. No new tick ownership, foreign provider, archive,
partial measure, or fallback is granted.

### Exact loaded fluid stock (`moddedmc:fluid_stock_view` v1)

`fluid_world::require_stock_view()` reads the amount in one exact typed resource
from an already-loaded native cauldron or explicitly opted-in physical provider.
The world supplying the real serial content callback and the observed world
must belong to the same active save; a busy foreign checkpoint refuses
instead of blocking or borrowing its owner tick. Providers publish an immutable
`<package ID>:fluid_stock_view` v1 table for their own loaded state, incarnation
and NBT, returning the canonical physical bank position so two exposed faces
or two cells of one Tank column do not count the same measure twice.
There is no transfer, archive access, notice or legacy-provider fallback in
this interface. Exact loaded zero, unsupported owners and refused/stale views
are distinct. The caller still owns provider selection and filter policy.

V2 adds an optional typed enumeration for one base fluid. An explicitly
opted-in provider appends the callback to the size-negotiated owner table. It
emits bounded visible compartments and one canonical loaded bank position,
without receiving a foreign tick or access to mutate anything. Consumers apply
each exposed port's resource policy to the exact component-bearing row before
combining aliases; a refusal is not treated as empty stock or authority to call
an unregistered foreign provider.

### Retained fluid provider plans (`moddedmc:mixed_fluid_transfer` v7)

`fluid_world::require_live_retained_provider_transfer()` opts into same-world
insertion through the physical loaded port and provider-owned content cells
in an actual consumer world tick. The provider publishes the optional
`<package ID>:fluid_retained_plan` via
`fluid_handlers::register_retained_plan()`. A quote submits only the actual
retained prefix, not any amount accepted or discarded by a Void upgrade.
Compare replans that exact positive amount and commits only with the paying
mod's exact loaded content witnesses through the existing journal. A stale,
blocked or non-retaining opted-in provider refuses. Retained plans may not
submit archives or grant foreign ticks. Ordinary transfer and linked
provider callbacks do not use this service.

### Exact fluid provider plans (`moddedmc:mixed_fluid_transfer` v2)

The v2 `plan` suffix dispatches to the loaded block owner's pure
`fluid_transfer_plan` for the expected cell snapshot. The caller receives
complete replacement NBT and must compare the original state, incarnation,
and NBT in the same transaction as the archive or player-side edit.

Version 3 adds `fluid_world::require_player_transfer()`. It couples a whole
bucket of world fluid with a player's exact physical slot edits. The host checks
the target, build permission, world border, and the exact loaded preimage before
settling supported source, waterlogging and cauldron changes. The caller
selects the target and accounts for its carried fluid in the replacement stacks.

Version 4 adds `fluid_world::require_source_placement()` for machine output.
`place(world, (position, expected_state), fluid, participants)` couples one
whole plain water or lava source with one to seven exact content-entity changes
in the same world. Callers account for the fluid amount and choose the
participants; the host fences the live state, incarnation and NBT and rejects
without debit when any participant or the destination does not match. It
admits loaded air or a non-source cell of the same fluid family, but not
existing sources, opposite liquids, block entities or waterlogging. Water
keeps its evaporation check. It never loads a chunk. Native flow uses the
selected family and dimension, including after recovery. Callers publish any
machine sound or game event after success.

Version 5 adds `fluid_world::require_machine_source_placement()`. This explicit
machine route selects the target state itself: it makes a plain source or fills
a native water container with no block entity. Native eligibility rejects a wet
or double slab; the originating block and its unrelated properties must remain
intact. Waterlogging uses the container's five-tick schedule, including on
recovery. A lit candle is extinguished; its cue is emitted only on a live
successful fill. Machine placement does not perform ordinary bucket-use
vaporization. V4 callers retain V4 behavior. Never retry a refused V5 placement
through the old route.

Version 6 adds `fluid_world::require_live_provider_transfer()` for a real
sided group or archive-backed port. A provider grows its existing owner
`fluid_transfer_plan` table with `LivePlanTable`; ordinary V1–V5 callers
retain their exact single-cell policy. The consumer's serial world callback
must supply the complete live physical port snapshot, exact typed resource,
side and direction. A quote reports the amount actually retained/drained and
its physical participant count without changing either owner. Leave that many
slots in the existing eight-cell bound when composing the consumer-owned edits.

Compare re-plans the precise amount, checks the touched member and every
provider cell, and settles the consumer cells together with the provider's
bounded group and, if needed, its one existing archive. A quote is not a
reservation. Never retry a Refused quote or compare through the single-cell
route; only Unsupported selects legacy. The provider must never set a live
replacement or issue a separate refund. Cross-dimension and two-archive
exchanges are not admitted by this table.

### Funded vanilla bucket cells (`moddedmc:archive_bucket` v1)

`fluid_world::require_archive_bucket` is optional and separate from the digital
machine-fluid tables. The caller supplies its registered existing archive with
exact nonempty before/after images, the loaded destination position and state,
and one bucket action. The Host chooses the block postimage. Emptying water or
lava into native air or scooping their full source is supported; water may
also fill or drain a single native vanilla slab, preserving its other state.
Double slabs, other solids, flowing pickups, dimension evaporation, tagged
or stateful targets and unchanged cells are not handled by this operation.

A refused compare changes neither participant. There is no overflow, callback,
arbitrary block edit or additional publication. Any necessary flush of staged
motion must persist only the already-funded preimage before this compare.
The existing world journal owns both participants; native fluid ticks are
seeded with the state transition before a successful receipt retires.
An incompatible prior host must not be run against an outstanding receipt.

V2, `fluid_world::require_registered_archive_bucket`, also resolves a
registered source through the same native fluid-to-filled-bucket identity
used by normal pickup. Only a plain source is accepted: custom placement
callbacks, waterlogged block entities and arbitrary destination postimages
are not admitted. A pickup may publish the one native-derived filled
bucket with an exact ordinary outlet and velocity if the owner cannot
accept it in its inventory. This still retires the funded archive and cell
before publishing the item; the caller cannot supply an unrelated stack.
V1 hosts and mods remain compatible; an unavailable V2 compare makes no
world change and must not be replaced with a second independently paid action.

### Localized stack text (`moddedmc:stack_text` v1)

`text_localization::require_stack_text()` supplies `resolve(stack, details)`.
The stack is canonical ItemStack NBT. Without details the result is the
custom name, registered content name or translated item name in server
English. With details the host appends visible enchantments and lore on
separate lines. Hidden tooltips yield empty text. This excludes lines
generated by client mods, contextual information and advanced tooltips.

The size-prefixed table has one function at offset one machine word.
`resolve(Str, bool, Sink)` emits one UTF-8 value at key zero on success.
Invalid input and text beyond the localization bounds fail without output.

The optional V3 tree view attaches only to the current presentation token and menu.
After tree support is negotiated, the producer can send a rooted, ordered snapshot
of component-bearing display stacks with needed, available, crafting and missing
amounts. Parent indexes are one-based and precede their children (zero for the
root). An empty snapshot clears the tool. At most 2,048 nodes and 512 KiB of
projected network data are accepted; the ordinary menu remains usable when a
snapshot cannot be shown. Callers discarding a prior quote should send an empty
snapshot explicitly, including if the new input exceeds the node limit. Fullscreen navigation has no client-to-server action,
does not open another inventory, and cannot commit a crafting task.

### Managed inventory search (`moddedmc:native_screen_search` v1)

`native_screen::search_input(player, kind, inventory, limit, initial, submit)`
adds one live field to the viewer's current managed chest. It works alongside
catalogue actions and real slots. The original slot rules, cursor and click
handling remain in effect. A managed presentation and this field are mutually
exclusive. Without a negotiated companion, attaching fails and the menu
continues to work.

The size-prefixed table has one function at offset one machine word.
`attach(PlayerRef, u64, u64, u16, Str, NativeScreenSearchFn)` accepts a limit
of 1 to 256 UTF-16 units. The host checks the token, sequence, bound and
current view before delivering an edit outside the menu lock. The callback
borrows the world, viewer, inventory ID and UTF-8 text synchronously.
An empty string clears a search filter. A pack screen with a `numberField`
can use this same channel for a numeric setting. The mod owns validation,
including the empty value and range, and must refresh the existing managed
view in place to retain the player's cursor and keyboard focus.

The v2 table adds `enable_catalogue_wheel(player, kind, inventory)` after the
unchanged v1 prefix. The module must first declare the managed kind in its own
startup registration using `register_catalogue_wheel(reg, kind)`. Opt in a
particular open view only after registering its searchable item catalogue.
On a negotiated companion, the neutral search screen may send a wheel mode,
a slot number and its native menu revision, never an item, quantity or cost.
The Host binds the request to the current open menu, displayed sample or
physical inventory slot, cursor and sequence, then calls the existing
catalogue action on the world tick. The callback receives a pickup with
one of `MENU_CATALOGUE_WHEEL_FROM_INVENTORY`, `_TO_INVENTORY`, or
`_TO_CURSOR` in `button`. The mod still decides and settles the exact transfer.
A normal search, an older client/host, or a separate textured panel does not
receive these requests. Old native click and search behavior is unchanged.

V3 also supports Control/Command-click insertion on the registered catalogue's
declared native results. Declare the kind with `register_catalogue_insert`,
then select a nonempty subset of that current menu's ghost samples in
`enable_catalogue_insert`. The protocol is negotiated independently from V2
wheel input; a view can enroll in one of the two modes, not both. The Host
rejects unregistered rows, a physical player slot, an empty or changed cursor,
a stale revision, or a replaced screen. On the world tick the menu's existing
callback receives `MENU_CATALOGUE_INSERT_ENTIRE` (left) or
`MENU_CATALOGUE_INSERT_SINGLE` (right), and decides whether the real carried
item can deposit. An unsuccessful insertion never asks the Host to extract.

V5 adds `native_screen::physical_search_input::<T>` for filtering real cargo
slots without changing the native display class or the server slot map. Opt in
after opening the authorized managed menu and, if used, attaching its native
layout. Supply only the current physical cargo-slot bits, never player or
control slots. It has a separate companion handshake and cannot coexist with
another text field on that same view. On older clients, leave the regular menu
usable.

The companion filters by displayed item name, `@namespace`, and `#tooltip`
with every term required. It arranges the matching faces on the same page
but keeps each physical index and native operation. An empty phrase restores
unfiltered positions. `PhysicalSearch::submit` receives only the approved
view's copied native context and borrowed current viewer, world and checked
text; the callback may save preferences but must not interpret a search as a
paid transfer. Server-side catalogue searches and their result controls use
the earlier interface unchanged.

### Managed slot style (`moddedmc:native_screen_slot_style` v1)

`native_screen::projected_slot_style` gives the negotiated companion the
sample slots of the viewer's still-authorized native view. Only read-only
managed slots qualify. Supply all styleable samples, not just the ones
currently decorated: the native projected stack data and its style are sent
together when the editor changes, including for other viewers of that view.

A projected sample may contain a `moddedmc:managed_slot_style` custom-data
compound: vanilla dye index 0–15, `alpha` 1–255, optional `inset` 0–4 and
`sample_only`. The companion draws that tint over the projected item, or
renders only its swatch for an empty marker. These keys belong to temporary
view stacks, never inventory or save data. Older clients retain the item or
colored marker; no new client-to-server action is sent.

The optional gesture mask must already be covered by the view's managed
ghost route. A native layout carries that route only on read-only slots with
no player or input quick-transfer authority. The companion preserves the
ordinary native left/right packet and the existing Host guard supplies the
current player, sample, cursor and view. The style API neither creates a
callback nor accepts client-provided coordinates, contents or settings.

### Managed crafting transfers (`moddedmc:managed_recipe_transfer` v1)

A mod calls `managed_recipe_transfer::require()` at startup and
`Transfers::attach(player, kind, inventory, callback)` on each managed
crafting or pattern menu. This opt-in works alongside a search field. The
client's recipe viewer can request one crafting layout per click even if
the ingredients are in remote storage. A plain chest has no transfer binding.

The size-prefixed table places `attach(PlayerRef, u64, u64, ManagedRecipeTransferFn)`
at offset one machine word. The callback borrows the world, player, inventory
ID, live matcher identity and a fixed array of nine `ManagedRecipeCell`
records. Each record contains a pointer to `Str` item IDs followed by a
machine-word count. The row-major layout preserves empty cells and includes
the current alternatives for tags. Built-in recipes use their stable generated
matcher identity, as in `match_selected_placement`.

The client sends a recipe name, a per-menu token and an increasing sequence.
The host verifies the active menu and player, empty cursor, plugin permission
and unchanged recipe and datapack generations. Unknown, ambiguous and
special recipes have no fixed layout and are ignored. Closing the menu or
reloading data invalidates the binding. The mod rechecks its backing storage
and owns ingredient movement and persistence. The last accepted request
per viewer runs on the next serial content tick under the menu owner's
world and module guards. The callback runs outside the menu lock and
receives no authority to grant a result.

### Managed view text input (`moddedmc:native_screen_text` v1)

`native_screen::text_input` adds one optional, 50 UTF-16 unit input to an
open companion presentation. The server admits valid UTF-8 input against the
same viewer, opaque presentation token and increasing input sequence as the
view's slot controls. The submission receives the server's original view
context and runs outside the native menu lock.

V2 adds `preview_available` and `attach_preview`. A negotiated field may submit a live
draft to the current view; only the exact accepted draft is acknowledged to the client.
The separate confirm slot must already be a registered control. Editing grants no
confirmation, storage transfer or task creation. Old clients and hosts retain V1.

### Archived cell transitions (`moddedmc:archived_cell_transition` v1 and v2)

`multi_entity_cas::compare_archived_cell` commits one exact plain-cell
transition and archive while fencing an unchanged content block entity.
It admits a same-state plain cell as a guard. The caller chooses the
states and owns the resource and gameplay checks.


Version 2 adds `multi_entity_cas::require_archived_states()`. Its compare
operation commits 1 to 8 distinct loaded block state changes and one exact
archive edit together. All cells must belong to the archive's mod. Supply
each expected state, incarnation and complete saved NBT, or zero and no NBT
for an entityless cell. Supply a different state of the same block and leave
replacement NBT absent. The host preserves each cell's entity data. This
works for protected multi-block structures, including when no player is
present to own the transaction.

### Imported entity persistent data

When loading entity NBT, the engine migrates top-level NeoForgeData and ForgeData compounds into native entity data under neoforge:persistent_data and forge:persistent_data respectively. Existing native data takes precedence. Entity::data exposes the full compound and subsequent native saves preserve it. Native item ports may declare item types that cannot be nested in containers using the live moddedmc:non_nestable_container_items item tag; consumers can check it with ItemStacks::in_tag.

### Paid player secondary split (`moddedmc:player_break_split` v1)

Only the original registered player-break callback may propose this change.
The clicked block is removed; its exact, face-connected same-kind siblings
survive. One already-present same-owner archive may change in the same decision.
The Host checks the actual Survival player, selected slot, full held tool and
all cell preimages. Native harvesting and loot rules own the clicked payout:
zero or one ordinary transformed shell, never caller-supplied stacks. Extra
rolls, tool capture hooks, XP-bearing blocks and unsupported edits refuse
without publishing loot or charging the dig. On success the normal player
mining path still owns tool wear and statistics. This does not put player
statistics or post-break tool wear in the structural receipt.

### Paid machine fireworks (`moddedmc:machine_fireworks` v1)

The caller authorizes and accounts for one exact vanilla Firework Rocket. A stationary output borrows the unchanged tick-owned machine site and its same-world owned cell payment. Its physical face picks the launch cell; the rocket rises normally, including the original lower spawn offset above an upward outlet. A mounted output instead pays the exact registered disk archive in its owner's tick and uses the moved activation point and unit outlet vector for a native angled shot. It leaves attached container selection and the post-payment movement cue to the caller. Both paths stage the original item and native lifetime inside the same durable publication decision; there is no uncharged or generic projectile entry point.

### Mounted native dispenser outputs (`moddedmc:mounted_native_dispensing` v1)

The matching host can settle exactly one Splash Potion, Lingering Potion, Fire Charge, or TNT from an existing archive in its owner's tick. The caller supplies the actual activation cell, transformed unit face, local carrier motion and native count-one stack; it still decides whether the addressed container can accept the original item. The Host stages only the corresponding ownerless native class and publishes it with the archive debit before emitting the released cue. This neither launches arbitrary entities nor consumes a stack when the guarded archive or outlet is unavailable.

### Reloadable package recipes (`moddedmc:pack_recipe_reload` v1)

A registered module can withdraw or restore its own packaged recipes at the next
built-in datapack load. It declares the exact local recipe IDs it may filter;
registration never changes another module's namespace, the item registry, tags,
or stored stacks. Callbacks read an isolated configuration snapshot. Multiple
adopters of one shared configuration must declare the same namespaced memo key
and read the same configuration document; a single load captures it once before
datapack parsing. The last valid filtered view survives invalid input. If no
valid view exists yet, only the declared recipes are withheld. Static disabled
resources still apply, and extracted legacy mods use startup-only filtering.

Snapshot and disabled-ID outputs are synchronous. The host borrows their bytes
only for the call, validates bounded length, valid local recipe IDs and exact
subset membership, and retains owned immutable views so an older datapack
generation can continue using its own resources during the next reload.
