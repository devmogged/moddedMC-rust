<h1 align="center"><a href="https://devmogged.github.io/moddedMC-rust/"><img src="site/assets/banner.png" width="100%" alt="moddedMC-rust — two friends watch a train cross the valley to a windmill workshop"></a></h1>

<p align="center">
  <a href="#join-a-server"><img src="site/assets/pack.png" alt="" width="24" align="absmiddle"> Join a server</a> &nbsp; &nbsp;
  <a href="#host-on-windows"><img src="site/assets/server.png" alt="" width="24" align="absmiddle"> Host on Windows</a> &nbsp; &nbsp;
  <a href="#progress"><img src="site/assets/ports.png" alt="" width="24" align="absmiddle"> Mod progress</a> &nbsp; &nbsp;
  <a href="#performance"><img src="site/assets/watch.png" alt="" width="24" align="absmiddle"> Performance</a> &nbsp; &nbsp;
  <a href="#build-from-source"><img src="site/assets/rail.png" alt="" width="24" align="absmiddle"> Build from source</a>
</p>

**Modded Minecraft Java 26.3 with friends, running on a Rust server.** The host picks the mods. Everyone else installs one Fabric companion. When you switch servers, the companion gets the new pack’s models, sounds, screens and controls as you join.

Ports are in development. Before building a world around a particular machine or mob, [check what works and what’s missing](https://devmogged.github.io/moddedMC-rust/#progress).

<a id="play"></a>

## Join a server

1. Install [Fabric Loader](https://fabricmc.net/use/installer/) **0.20.1 or newer** for **Minecraft 26.3** using Java 25 or newer.
2. Put [moddedmc-companion.jar](https://github.com/devmogged/moddedMC-rust/releases/latest/download/moddedmc-companion.jar) in that profile's `mods/` folder. Leave the server's individual mods off your client.
3. Launch the Fabric profile, open **Multiplayer** and join the address your host gives you.

A vanilla client can join only when the server has no mods loaded. See the [companion guide](docs/COMPANION.md) for details.

<a id="host-a-server"></a>

## Host on Windows

1. Run the **setup .exe** from [Releases](https://github.com/devmogged/moddedMC-rust/releases/latest) on an x86-64 PC. The app downloads the server on first launch.
2. Choose **New server**. With the server stopped, open **Mods → Add mod** and select a trusted `.mmc` built for Windows x86-64. Repeat for the other mods in your pack.
3. Start the server and check the console for the loaded mods. On the same PC, join using the **This PC** address. Click **LAN** for friends on your network, or copy your configured tunnel address for remote players. **Players need the companion** copies the download link.

Mods run as native code. The app accepts `.mmc` files. The [Fabric converter](recompiler/README.md) supports only a subset of JARs, and most mods that use Mixins cannot be converted. Forge and NeoForge mods need ports. Check [world and mod removal rules](docs/MOD-ABI.md#for-server-owners) before changing an existing pack.

## Performance

[![Paired CI measurements for the base and tested candidate, with the date and source PR](https://devmogged.github.io/moddedMC-rust/perf-latest.svg)](https://devmogged.github.io/moddedMC-rust/#performance)

The [CI workload](tests/bench/ci-perf-gate.txt) joins a server and drops 10,000 items and 1,000 XP orbs. Each row compares the same test on two builds. The chart refreshes with Pages and labels historical data when the CI feed has no usable run. [Open the run, check the commits or choose another workload](https://devmogged.github.io/moddedMC-rust/#performance).

For a modded world, see the [32-archive exploration, idle and factory runs](docs/perf/BASELINE.md#post-join-network-and-ram-32-buja-archives-companion-flags-4095). The [vanilla Java reference](docs/perf/BASELINE.md#wave-5-measurements-intel-core-i9-13900hx-32-logical-cpus) used no mods. These are separate measurements.

[Historical benchmark table](https://github.com/devmogged/moddedMC-rust/blob/fb563a6df17a8c00ed0b7c313e16ecfa3951f61f/README.md#performance) · [Workloads and hardware](docs/perf/STATUS.md) · [Benchmark archive](docs/perf.json)

## Progress

[Search the ports](https://devmogged.github.io/moddedMC-rust/#progress) by mod name or missing ID. **Content** counts registered blocks, items and mobs, or recipes for recipe-only add-ons. **Mechanics** counts checked items in the [gameplay checklist](docs/MECHANICS.md). A machine can have a registered block while its recipes still need work.

[![Content and mechanics coverage by mod, generated from the release files and project checklists](https://devmogged.github.io/moddedMC-rust/progress.svg)](https://devmogged.github.io/moddedMC-rust/#progress)

[Known gaps](docs/BACKLOG.md) · [Recent work and open PRs](https://devmogged.github.io/moddedMC-rust/#activity)

## How it works

[mmc-engine](https://github.com/devmogged/mmc-engine), our fork of [Pumpkin](https://github.com/Pumpkin-MC/Pumpkin), runs the world. Each `.mmc` packages a native library with its mod's mechanics. The host loads it through a stable C ABI. A port can keep its existing binary across upgrades while the server provides the interface versions it requests.

[Architecture](docs/ARCHITECTURE.md) · [Mod ABI](docs/MOD-ABI.md) · [Porting guide](docs/PORTS.md) · [Roadmap](docs/ROADMAP.md)

### Engine interfaces mods can use

<details>
<summary>Show all interfaces</summary>

<!-- interface-index:start -->
Generated from `api/src/abi.rs` by `python scripts/abi-index.py`; do not edit by hand.
Calls are the functions in the newest version's table.

| Interface | Versions | Calls |
| --- | --- | --- |
| `moddedmc:actor_controls` | v1 | `submit`, `input` |
| [moddedmc:actor_hopper](docs/MOD-ABI.md#actor-hopper-automation-moddedmcactor_hopper-v1-and-v2) | v1, v2 | `slots`, `stack`, `accepts` |
| `moddedmc:actor_leashes` | v1 | `holder`, `attach`, `attach_fence`, `detach`, `fence_actors`, `bind_fence_mobs`, `attach_fence_exact`, `on_shear` |
| [moddedmc:actor_projectile_contact](docs/MOD-ABI.md#actor-projectile-contacts-moddedmcactor_projectile_contact-v1) | v1 | `block`, `entity`, `sweep` |
| [moddedmc:actor_rider_transaction](docs/MOD-ABI.md#native-actor-rider-transactions-moddedmcactor_rider_transaction-v1) | v1 | `compare` |
| `moddedmc:actor_transaction` | v1, v2, v3 | `compare_publish` |
| [moddedmc:admitted_cell_placement](docs/MOD-ABI.md#explicit-admitted-cell-placement-moddedmcadmitted_cell_placement) | v1 | `place_player` |
| [moddedmc:anvil_rules](docs/MOD-ABI.md#anvil-rules-moddedmcanvil_rules) | v1 | `repair_material`, `prevent_wear` |
| [moddedmc:archive_drops](docs/MOD-ABI.md#moddedmcarchive_drops) | v1, v2, v3 | `spawn_with_held` |
| `moddedmc:archive_item_transfer` | v1, v2, v3, v4, v5, v6 | `compare_levels`, `compare_points` |
| [moddedmc:archived_cell_transition](docs/MOD-ABI.md#archived-plain-cell-transition-moddedmcarchived_cell_transition-v1) | v1 | `compare` |
| [moddedmc:arrow_ammo](docs/MOD-ABI.md#arrow-ammunition-moddedmcarrow_ammo-v1) | v1 | `bind`, `bind_post_hit` |
| [moddedmc:arrow_recovery](docs/MOD-ABI.md#controlled-arrow-recovery-moddedmcarrow_recovery-v1) | v1 | `step_recoverable_arrow` |
| `moddedmc:atomic_give` | v1, v2, v3, v4, v5 | `give_mob_or_drop` |
| [moddedmc:attribute_modifiers](docs/MOD-ABI.md#named-attributes-moddedmcattribute_modifiers-v1) | v1 | `set`, `remove` |
| [moddedmc:block_break_output](docs/MOD-ABI.md#grouped-block-removal-moddedmcblock_break_output-v1) | v1 | `break_cells`, `on_non_player_break` |
| [moddedmc:block_break_progress](docs/MOD-ABI.md#block-break-progress-moddedmcblock_break_progress) | v1 | `allocate`, `set_stage` |
| `moddedmc:block_displays` | v1 | `spawn`, `update`, `set_state`, `remove` |
| [moddedmc:block_entity_presentation](docs/MOD-ABI.md#block-entity-presentation-moddedmcblock_entity_presentation-v1) | v1 | `publish` |
| `moddedmc:block_fire` | v1 | `set` |
| `moddedmc:block_light` | v1 | `set_emission` |
| `moddedmc:block_output` | v1 | `item` |
| `moddedmc:block_physics` | v1 | `set`, `set_landing_damage_multiplier`, `set_state_predicates`, `set_connection_overrides`, `set_sound_profile`, `set_falling`, `on_step`, `set_mining_experience`, `set_landing_bounce`, `on_piston_block_entity_policy`, `on_piston_connection_policy`, `set_falling_with_entity`, `on_land` |
| `moddedmc:block_placement` | v1, v2 | `set_double_height` |
| [moddedmc:block_replacement_selection](docs/MOD-ABI.md#block-replacement-selection-moddedmcblock_replacement_selection) | v1 | `select` |
| [moddedmc:block_ticks](docs/MOD-ABI.md#scheduled-native-block-ticks-moddedmcblock_ticks-v1) | v1 | `register`, `schedule`, `register_neighbor`, `schedule_with_priority` |
| `moddedmc:block_world` | v1 | `read`, `write`, `command_world`, `read_entity`, `write_entity`, `rotate`, `has_neighbor_signal`, `destroy`, `face_sturdy`, `collision_shape`, `describe_state`, `fluid_id`, `read_block_entity`, `restore_block_entity`, `block_drops`, `day_time`, `destroy_speed`, `can_survive`, `block_item`, `dimension_id`, `is_thundering`, `best_neighbor_signal`, `raw_brightness`, `apply_block_transformer`, `redstone_conductor`, `block_drops_with_player_actor`, `write_with_neighbor_shapes`, `chest_blocked`, `content_entity_snapshot`, `compare_content_entity`, `game_time`, `compare_replace_content_entity`, `in_biome`, `surface_height`, `can_see_sky`, `set_weather`, `raycast`, `weather_state`, `set_weather_state`, `signal`, `update_neighbors`, `compare_state`, `lightning_interact`, `block_solid`, `monster_spawn_dark`, `playing_jukebox_nearby`, `set_door_open`, `block_movement_properties`, `sky_light`, `sky_darken`, `blast_resistance`, `tnt_explosion`, `fall_block`, `filtered_outline`, `biome_water_color`, `mob_explosion_from`, `bonemeal`, `has_structure_piece_at`, `set_biome_section`, `safe_landing_y`, `block_solid_render`, `break_block_as_entity`, `compare_content_entity_archive`, `compare_replace_content_entity_archive`, `write_entity_archive`, `has_named_structure_piece_at`, `difficulty`, `sea_level`, `block_can_occlude`, `safe_landing_y_loaded`, `lectern_book_snapshot`, `compare_lectern_book`, `structure_bounds_at`, `compare_transition`, `update_comparator_output`, `outline`, `native_block_metadata_snapshot`, `compare_native_block_metadata`, `native_sign_line_snapshot`, `compare_native_sign_line`, `place_block_item`, `place_block_item_journaled`, `place_block_item_plan_journaled`, `min_y`, `safe_landing_near_loaded`, `random_int`, `random_double`, `can_transform_block`, `support_face_shape`, `center_support`, `can_support_center`, `harvest_replant`, `random_float`, `random_gaussian`, `outline_with_fluids`, `raining_at`, `fall_block_upward`, `clip_colliders`, `harvest_beehive`, `noise_column_top`, `generation_seed`, `surface_map_colors`, `replace_for_entity`, `snowing_at`, `ring_bell` |
| [moddedmc:boat_physics](docs/MOD-ABI.md#passive-boat-movement-moddedmcboat_physics-v1) | v1 | `step` |
| [moddedmc:brewing](docs/MOD-ABI.md#native-brewing-moddedmcbrewing-v1) | v1 | `add_recipe`, `add_named_effect` |
| [moddedmc:carried_item_ticks](docs/MOD-ABI.md#carried-item-ticks-moddedmccarried_item_ticks-v1) | v1 | `register` |
| `moddedmc:chunk_tickets` | v1 | `acquire`, `release`, `count` |
| `moddedmc:chunks` | v1 | `is_generated`, `ensure_generated`, `saved_regions`, `region_status`, `generate_full`, `trim_saved` |
| [moddedmc:client_presentation](docs/MOD-ABI.md#companion-presentation-moddedmcclient_presentation-v1) | v1 | `set_fov`, `set_mob_overlay`, `update_moving_audio`, `set_mount_hint`, `set_mount_choices` |
| `moddedmc:commands` | v1 | `add`, `integer`, `feedback`, `string`, `select`, `online_player`, `failure`, `add_branches`, `float`, `add_tree`, `uuid`, `cached_player_uuid`, `origin`, `cached_player_name` |
| `moddedmc:compostability` | v1 | `register` |
| [moddedmc:connectionless_player](docs/MOD-ABI.md#connectionless-player-moddedmcconnectionless_player-v1) | v1 | `create`, `release`, `perform` |
| `moddedmc:container_archive_insert` | v1, v2, v3 | `checkpointable`, `extract` |
| `moddedmc:container_archive_stacked_insert` | v1 | `insert_stacked` |
| `moddedmc:container_conversion` | v1 | `register`, `extended_families`, `register_ignoring_world_border`, `queue_loaded`, `convert_populated`, `queue_populated` |
| [moddedmc:container_item_plans](docs/MOD-ABI.md#pure-container-item-plans-moddedmccontainer_item_plans-v1) | v1 | `insert`, `extract` |
| `moddedmc:container_loot` | v1 | `generate`, `register_pools`, `register_context_pools`, `item_block_state`, `integer_state`, `roll_block`, `roll_entity`, `register_tables`, `register_weighted_entry`, `table_exists`, `table_ids`, `unlocks`, `first_stack`, `register_result_transform`, `roll_with_luck`, `register_entity_pools` |
| `moddedmc:container_mob_extract` | v1 | `extract` |
| `moddedmc:container_transfer` | v1, v2 | `transfer` |
| `moddedmc:containers` | v1 | `slots`, `stack`, `slot_limit`, `insert`, `insert_stacked`, `extract`, `furnace_heat`, `page`, `open_chest_for`, `player_may_access` |
| `moddedmc:content` | v1 | `add_block`, `state`, `on_tick`, `on_replaced`, `set_comparator_output`, `on_random_tick`, `set_block_material`, `trigger_bred_animals`, `set_beacon_color`, `on_native_block_loot`, `on_neighbor_shape`, `set_model_tint`, `set_glass_render`, `on_can_survive`, `set_state_shapes`, `set_block_itemless`, `allow_sneak_use`, `on_comparator_output`, `set_model_position_noise_tint`, `on_tick_with_external_nbt`, `on_clone_item`, `set_block_entityless`, `set_potted_plant`, `set_state_map_color`, `set_axe_stripped`, `set_sign_pair`, `on_content_block_loot`, `on_active_entity_tick_end`, `set_multipart_model`, `trigger_bred_entities`, `set_collision_envelope`, `set_sign_text_color` |
| `moddedmc:crafting` | v1 | `match_recipe`, `remainder`, `enumerate_recipes`, `current_choices`, `select_recipe`, `enable_result_cycle`, `current_machine_choices`, `select_machine_recipe`, `finish_recipe`, `stonecutting_results`, `smithing_result`, `cooking_recipe`, `cooking_fuel`, `anvil`, `match_placement`, `smithing_ingredient`, `match_selected_placement`, `discover_recipe`, `finish_packaged_recipe`, `smithing_menu_ingredient`, `register_native_serializer`, `recipe_catalog`, `register_native_serializer_exact`, `menu_context`, `select_recipe_id`, `register_fallback_serializer` |
| [moddedmc:cross_world_player_pair_slots](docs/MOD-ABI.md#cross-world-paired-player-slots-moddedmccross_world_player_pair_slots-v1) | v1 | `compare` |
| [moddedmc:dimension_destinations](docs/MOD-ABI.md#dimension-destinations-moddedmcdimension_destinations-v1) | v1 | `destination`, `personal_respawn` |
| `moddedmc:dimension_travel` | v1, v2, v3, v4, v5, v6, v7, v8, v9, v10 | `journaled_dimension_followers` |
| [moddedmc:dispense_mobs](docs/MOD-ABI.md#dispenser-mob-publication-moddedmcdispense_mobs-v1) | v1 | `register` |
| [moddedmc:dispense_target](docs/MOD-ABI.md#dispenser-target-interception-moddedmcdispense_target-v1) | v1 | `register` |
| `moddedmc:displays` | v1 | `spawn_item`, `update`, `set_item`, `remove` |
| `moddedmc:effects` | v1 | `play_sound`, `particles`, `play_entity_sound`, `particles_with_options`, `on_effect`, `boss_bar`, `remove_boss_bar`, `loop_music`, `stop_music`, `block_animation`, `start_entity_audio`, `stop_entity_audio`, `set_entity_silent`, `active_effects`, `fall_distance`, `entity_chatter`, `add_effect_with_flags`, `has_effect`, `camera_impulse`, `screen_shake`, `debug_overlay`, `debug_allowed`, `debug_ground_path`, `debug_goals`, `mob_experience_reward`, `experience_orb_value`, `arrow_lifecycle`, `player_afterimage`, `custom_explosion`, `register_custom_effect`, `effect_instance`, `emit_game_event`, `mob_sounds`, `play_player_sound`, `mob_explosion`, `teams_allow_damage`, `projectile_left_owner`, `projectile_can_hit`, `ignite_at`, `absorb_experience_orb`, `custom_explosion_with_fire`, `spawn_visual_lightning`, `custom_particles`, `pvp_allowed`, `can_harm_player`, `experience_orb_snapshot`, `debit_experience_orb`, `item_stack_particles`, `block_explosion`, `enable_full_hunger_food_use`, `natural_regeneration`, `set_food_exhaustion`, `boat_acceleration`, `mounted_view`, `play_block_break_sound`, `status_effect_in_tag`, `private_custom_particle`, `offer_mounted_use`, `teams_allow_collision`, `queue_mob_explosion`, `mob_sound_profile`, `tracked_boss_bar`, `alternate_mob_sounds`, `entity_explosion_keep`, `play_block_hit_sound`, `held_item_animation`, `custom_effect_policy`, `set_living_health` |
| `moddedmc:enchantments` | v1 | `snapshot`, `item_enchantability`, `add_enchantment_support`, `add_enchantment_tag_rule`, `apply_tagged` |
| [moddedmc:energy_world](docs/MOD-ABI.md#world-energy-plans-moddedmcenergy_world-v1) | v1 | `plan` |
| `moddedmc:entities` | v1 | `on_entity_inside`, `view`, `type_id`, `change`, `id`, `with_entity`, `flags`, `move_by`, `set_position`, `body`, `reset_fall_distance`, `add_effect`, `step_height`, `set_step_height`, `entities_in`, `has_indirect_passenger`, `data`, `set_data`, `may_build`, `spawn_carrier`, `discard`, `start_riding`, `stop_riding`, `vehicle`, `entities_matching`, `as_player`, `with_player_context`, `hurt`, `has_scoreboard_tag`, `players`, `age`, `hurt_by`, `remove_effect`, `attribute_value`, `ticks_frozen`, `set_ticks_frozen`, `spawn_projectile`, `projectile_owner`, `can_freeze`, `shulker_bullet_target`, `player_inventory_item`, `player_inventory_stack`, `player_fall_flying`, `set_player_fall_flying`, `player_flight_boost`, `player_selected_slot`, `can_move_by`, `player_item_cooldown`, `player_damage_held_item`, `player_reset_attack`, `is_attackable`, `broadcast_event`, `remove_all_effects`, `set_custom_name`, `player_fall_state`, `game_events`, `on_item_destroyed`, `mob_geometry`, `mob_spawn_clear`, `eye_height`, `with_entity_uuid`, `set_incoming_damage`, `collision_box_clear`, `set_pitch`, `air_supply`, `set_air_supply`, `navigation_state`, `is_projectile`, `on_damage_accepted`, `drop_damage_loot`, `previous_position`, `on_damage_observed`, `on_damage_rejected`, `perception_state`, `water_contact`, `on_item_loss`, `player_activity`, `on_item_explosion_immunity`, `entity_horizontal_collision`, `entity_in_wall`, `teleport_with_passengers`, `discard_journaled`, `compare_data_archive`, `is_arthropod`, `display_name`, `on_ground_spawn_position`, `clean_grounded_arrows`, `on_hurt_cooldown`, `discard_villager`, `burning_raid_banner`, `is_pickable`, `player_permission_level`, `player_is_listed_operator`, `player_has_named_permission`, `entity_vertical_collision`, `trace_motion`, `seat_occupant`, `controlling_passenger`, `is_animal`, `is_enemy`, `is_crouching`, `world_random_int`, `combat_random_int`, `combat_random_float`, `combat_random_gaussian`, `dominant_arm`, `is_equine`, `equine_control`, `notify_arrow_hit`, `is_simulated_player`, `launch_from_vehicle`, `item_frame`, `damage_blocking_item`, `registry_id`, `opaque_data`, `set_opaque_data`, `set_mob_dimensions`, `fluid_depths`, `previous_yaw`, `projectile_owner_uuid`, `set_mob_collision_disabled`, `reset_player_floating_ticks` |
| `moddedmc:entity_container_mob_extract` | v1 | `slots`, `stack`, `extract` |
| [moddedmc:equipment](docs/MOD-ABI.md#worn-and-held-equipment-moddedmcequipment-v1) | v1 | `on_worn_hurt`, `on_weapon_hit`, `worn_armor`, `on_successful_weapon_hit`, `living_armor`, `stack_slot`, `stack_prevents_armor_change`, `living_held_item`, `living_held_stack`, `set_living_equipment`, `start_living_use`, `stop_living_use`, `swing_living_arm`, `living_use_state`, `on_spawn_equipment`, `roll_spawn_equipment`, `on_vanilla_spawn`, `living_use_details`, `on_blocking_hit`, `attack_strength`, `damage_after_absorb`, `on_blocking_hurt`, `on_causing_weapon_hurt`, `blocking_use_duration`, `player_attack_aimed`, `player_stack_cooldown`, `damage_active_shield`, `on_death_drop`, `regional_difficulty`, `on_blocking_hit_with_damage`, `on_equipment_drop`, `on_equipment_conversion`, `inherit_max_health`, `disable_active_shield`, `record_held_item_use`, `powder_snow_boot_marker`, `on_player_equipment_admission` |
| `moddedmc:equipped_archive_transaction` | v1 | `compare`, `compare_item_use` |
| [moddedmc:fish_buckets](docs/MOD-ABI.md#fish-buckets-moddedmcfish_buckets-v1) | v1 | `bind`, `bind_lava`, `preserve_data` |
| `moddedmc:fluid_world` | v1 | `inspect`, `schedule_tick`, `would_regenerate_source`, `water_evaporates` |
| `moddedmc:ground_archive_spawn` | v1 | `spawn` |
| `moddedmc:ground_container_insert` | v1 | `native`, `custom` |
| `moddedmc:ground_entities` | v1 | `query`, `pickup_delay`, `take_items`, `on_void`, `on_tick_below`, `on_item_tick` |
| [moddedmc:ground_item_cells](docs/MOD-ABI.md#ground-item-pickup-across-cells-moddedmcground_item_cells-v1) | v1, v2 | `compare_contact` |
| `moddedmc:ground_item_outputs` | v1 | `replace` |
| [moddedmc:guarded_item_debit](docs/MOD-ABI.md#guarded-native-item-consumption-moddedmcguarded_item_debit-v1) | v1 | `compare` |
| [moddedmc:hotbar_placement](docs/MOD-ABI.md#hotbar-placement-moddedmchotbar_placement) | v1 | `is_block_item`, `place` |
| `moddedmc:interaction` | v1 | `on_use_on_block`, `stack_count`, `stack_shrink`, `stack_data`, `set_stack_data`, `cooldown`, `on_use_block`, `stack_read`, `stack_write`, `give`, `on_player_will_destroy`, `on_redstone`, `on_vanilla_use_on_block`, `place_held_block`, `on_item_use`, `item_use_animation`, `action_bar`, `on_use_mob`, `on_melee_damage`, `on_use_item`, `on_player_placed`, `add_exhaustion`, `player_sneaking`, `stack_set_lodestone`, `on_brewed_potion`, `on_pre_use_on_block`, `on_player_destroyed`, `on_use_actor`, `on_player_block_permission`, `on_bonemeal`, `on_pre_mine`, `on_pre_attack`, `compare_hand_block`, `stack_write_journaled`, `compare_hand_entity`, `on_use_living`, `on_block_item_placed`, `on_item_use_stages`, `on_block_attack_start`, `on_pre_use_living`, `on_pre_use_ray`, `on_global_block_permission`, `on_explosion_blocks`, `on_item_use_control`, `compare_hand_block_state`, `on_recipe_taken`, `on_explosion_resistance`, `on_recipe_permission`, `on_recipe_dropped`, `start_held_block_use`, `held_block_use_ticks`, `on_entity_block_placement`, `on_player_mined_loot`, `capture_mob`, `exchange_at_use_ray`, `capture_target_mob`, `restore_held_mob`, `block_use_hand_side`, `block_use_allowed` |
| [moddedmc:inventory_menu](docs/MOD-ABI.md#inventory-menus-moddedmcinventory_menu-v1) | v1 | `register`, `open`, `restore_matching` |
| [moddedmc:inventory_menu_experience](docs/MOD-ABI.md#managed-inventory-experience-moddedmcinventory_menu_experience-v1) | v1 | `commit` |
| [moddedmc:inventory_menu_recovery](docs/MOD-ABI.md#managed-wide-capacity-recovery-moddedmcinventory_menu_recovery-v1) | v1 | `open`, `mutate` |
| [moddedmc:inventory_menu_return](docs/MOD-ABI.md#managed-workstation-returns-moddedmcinventory_menu_return-v1) | v1 | `open` |
| [moddedmc:inventory_menu_return_slot](docs/MOD-ABI.md#workstation-return-slot-moddedmcinventory_menu_return_slot-v1) | v1 | `slot` |
| [moddedmc:item_custody_audit](docs/MOD-ABI.md#save-wide-item-custody-moddedmcitem_custody_audit-v1) | v1, v2 | `clear_external` |
| [moddedmc:item_defaults](docs/MOD-ABI.md#item-defaults-moddedmcitem_defaults-v1) | v1 | `add_item` |
| [moddedmc:item_display_alternatives](docs/MOD-ABI.md#item-display-alternatives-moddedmcitem_display_alternatives-v1) | v1 | `decorate` |
| `moddedmc:item_input` | v1 | `add`, `add_output`, `add_output_candidates`, `add_output_view`, `add_hopper_transfer`, `add_hopper_entity_output`, `add_stack_access` |
| `moddedmc:item_inspection` | v1 | `food`, `hunger`, `tool`, `potion_effects` |
| `moddedmc:item_stacks` | v1 | `entity_stack`, `set_entity_stack`, `spawn`, `info`, `component` |
| `moddedmc:item_transfer_hooks` | v1 | `on_pickup`, `on_block_pick` |
| `moddedmc:items` | v1 | `add_item`, `item_durability`, `crafting_remainder`, `ranged_profile`, `item_gauge`, `item_wear_gauge` |
| `moddedmc:journaled_container_extract` | v1 | `register`, `extract` |
| `moddedmc:journaled_container_insert` | v1 | `register`, `insert` |
| `moddedmc:journaled_ground_take` | v1 | `take_one` |
| [moddedmc:journaled_projectile_launch](docs/MOD-ABI.md#moddedmcjournaled_projectile_launch) | v1, v2 | `consume_hand` |
| `moddedmc:lifecycle` | v1 | `on_stopping`, `on_player_join`, `send_component`, `on_config_reload`, `on_started` |
| `moddedmc:lightning` | v1 | `dimension_flags`, `rods`, `spawn`, `on_first_strike` |
| [moddedmc:living_death](docs/MOD-ABI.md#living-death-observers-moddedmcliving_death-v1) | v1 | `subscribe` |
| [moddedmc:living_knockback](docs/MOD-ABI.md#living-knockback-moddedmcliving_knockback-v1) | v1 | `on_strength` |
| `moddedmc:loaded_cell_replace` | v1 | `replace` |
| `moddedmc:loaded_volume` | v1, v2, v3 | `inspect`, `inspect_rotated`, `block_collisions` |
| `moddedmc:loaded_worlds` | v1 | `with_world` |
| [moddedmc:managed_mob_transactions](docs/MOD-ABI.md#moddedmcmanaged_mob_transactions) | v1 | `commit` |
| [moddedmc:managed_recipe_book](docs/MOD-ABI.md#managed-recipe-book-moddedmcmanaged_recipe_book-v1) | v1 | `attach` |
| [moddedmc:menu_layout](docs/MOD-ABI.md#menu-layout-moddedmcmenu_layout-v1) | v1 | `show` |
| [moddedmc:merchant_offers](docs/MOD-ABI.md#native-merchant-offers-moddedmcmerchant_offers-v1) | v1 | `count`, `accept_use` |
| [moddedmc:merchant_screen](docs/MOD-ABI.md#transactional-merchant-screen-moddedmcmerchant_screen-v1) | v1 | `open` |
| [moddedmc:mining_overflow](docs/MOD-ABI.md#mining-overflow-moddedmcmining_overflow-v1) | v1 | `register` |
| [moddedmc:mixed_fluid_transfer](docs/MOD-ABI.md#exact-fluid-provider-plans-moddedmcmixed_fluid_transfer-v2) | v1, v2, v3 | `compare_player` |
| `moddedmc:mixed_item_transfer` | v1, v2 | `compare` |
| `moddedmc:mob_ai` | v1 | `add_goal`, `replace_goals`, `walk_to`, `stop`, `navigating`, `look_at`, `set_target`, `target`, `on_hurt`, `last_hurt_by`, `attack`, `damage_source`, `on_hurt_final`, `on_heal`, `on_armor_wear`, `add_vanilla_tempt`, `add_navigation_goal`, `add_random_swimming`, `add_vanilla_goal`, `strafe`, `set_aggressive`, `can_see`, `add_spawn_goal`, `prepare_horse`, `navigation_score`, `navigation_reaches`, `add_vanilla_avoid`, `start_target_goal`, `configure_navigator`, `navigation_route`, `follow_navigation_route`, `random_ground_position`, `attack_equipped`, `clear_retaliation`, `remember_attacker`, `set_sprinting`, `sample_land_pos`, `land_teleport_clear`, `walk_target_value`, `move_control_target`, `add_vanilla_target`, `idle_ticks`, `set_navigator`, `navigation_waypoint`, `set_aquatic_control`, `request_jump`, `prepare_pack_animal`, `set_flight_control`, `move_control_has_wanted`, `set_climbing` |
| [moddedmc:mob_hand_transaction](docs/MOD-ABI.md#mob-and-hand-transactions-moddedmcmob_hand_transaction-v1) | v1 | `compare`, `compare_entity` |
| [moddedmc:mob_health](docs/MOD-ABI.md#direct-mob-health-moddedmcmob_health-v1) | v1 | `set_health`, `set_attribute_base`, `set_death_animation_ticks` |
| [moddedmc:mob_lifecycle](docs/MOD-ABI.md#mob-lifecycle-moddedmcmob_lifecycle-v1) | v1 | `configure`, `age`, `name`, `attribute_base` |
| [moddedmc:mob_loot](docs/MOD-ABI.md#mob-loot-moddedmcmob_loot-v1) | v1 | `suppress`, `select_default`, `killer_looting_bonus`, `append_death`, `defer_death_drops`, `prepare_delayed_items`, `on_kill`, `set_immediate_death_drop_flags`, `finish_barter` |
| [moddedmc:mob_presentation](docs/MOD-ABI.md#mob-presentation-moddedmcmob_presentation-v1) | v1 | `set`, `set_parts`, `set_scatter` |
| [moddedmc:mob_replacement](docs/MOD-ABI.md#journaled-mob-replacement-moddedmcmob_replacement-v1) | v1 | `replace`, `restore`, `purchase` |
| [moddedmc:mob_storage](docs/MOD-ABI.md#mob-storage-moddedmcmob_storage-v1) | v1, v2 | `storable_mob`, `restore_archive` |
| `moddedmc:mob_target_veto` | v1 | `register`, `register_active_filter` |
| `moddedmc:mobs` | v1 | `add_mob`, `spawn`, `kind`, `state`, `set_state`, `on_death`, `uuid`, `by_uuid`, `health`, `heal`, `passengers`, `tame_effect`, `set_no_gravity`, `set_on_fire`, `reset_hurt_cooldown`, `player_input`, `game_mode`, `message`, `make_persistent`, `add_spawn`, `open_trades`, `award_advancement`, `kill_credit`, `player_sleeping`, `award_experience`, `award_stat`, `boolean_gamerule`, `last_hurt_mob`, `last_hurt_by_mob`, `on_merchant_close`, `pet_owner`, `team`, `allied`, `set_seat_offset`, `set_dismount_offsets`, `rig_bone_position`, `active_raid`, `raid_member`, `spawn_controlled_projectile`, `step_controlled_projectile`, `hurt_from`, `on_projectile_impact`, `step_effect_projectile`, `power_beam_wires`, `set_multipart_regions`, `on_spawned`, `replace_trade_offers`, `movement_collided`, `step_controlled_projectile_hit`, `age`, `set_age`, `love_ticks`, `set_love_ticks`, `is_breeding_food`, `villager_workstation`, `villager_ensure_offers`, `villager_advance_career`, `villager_cycle_offers`, `villager_saved_update`, `add_breeding_goal`, `feed_breeding`, `set_egg_lay_table`, `on_bred`, `step_controlled_projectile_contact`, `on_death_tick`, `take_riding_jump`, `set_ground_side_dismount`, `compare_state_archive`, `on_death_drops_journaled`, `start_bed_sleep`, `stop_bed_sleep`, `mob_sleeping`, `on_villager_work`, `register_criterion_trigger`, `fire_criterion_trigger`, `death_source`, `register_custom_stat`, `custom_stat`, `increment_custom_stat`, `on_advancement_completed`, `spawn_conversion`, `add_carrier_breeding_goal`, `configure_stable_seats`, `mount_stable_seat`, `stable_passenger_seat`, `mob_clicked_hit`, `step_effect_projectile_contact`, `projectile_knockback`, `try_random_teleport`, `try_cure_zombie_villager`, `apply_instant_effect`, `spawn_falling_block`, `ready_for_shearing`, `tame_status`, `on_spawn_context`, `spawn_with_reason`, `configure_raider_patrol`, `raid_wave_leader`, `close_to_village`, `villager_poi`, `set_villager_alarm`, `raid_environment_allows_start`, `configure_raider_patrol_state`, `step_controlled_projectile_with_margin`, `controlled_projectile_block_callback`, `controlled_projectile_may_interact`, `previous_projectile_hit`, `workstation_profession`, `cycle_current_villager_offers`, `spawn_pool_weight`, `native_angry`, `update_native_pet`, `remember_attacker`, `set_rider_offset`, `leash_holder`, `ordered_to_sit`, `controlling_passenger` |
| `moddedmc:multi_entity_cas` | v1, v2, v3, v4 | `compare_player_cells` |
| [moddedmc:named_projectiles](docs/MOD-ABI.md#named-projectiles-moddedmcnamed_projectiles-v1) | v1, v2, v3 | `register_physical`, `assign` |
| [moddedmc:native_actor_identity](docs/MOD-ABI.md#native-actor-identity-moddedmcnative_actor_identity-v1) | v1 | `bind` |
| [moddedmc:native_block_rules](docs/MOD-ABI.md#native-block-rules-moddedmcnative_block_rules) | v1 | `support`, `sponge_limits` |
| [moddedmc:native_container_withdraw](docs/MOD-ABI.md#native-container-withdrawal-moddedmcnative_container_withdraw-v1) | v1, v2, v3, v4 | `withdraw_to_remote_inventory`, `place_from_container` |
| [moddedmc:native_entities](docs/MOD-ABI.md#persistent-nonliving-actors-moddedmcnative_entities-v1) | v1 | `register`, `spawn`, `data`, `set_data` |
| [moddedmc:native_item_use](docs/MOD-ABI.md#ordinary-native-item-use-moddedmcnative_item_use-v1) | v1 | `on_use`, `exchange` |
| [moddedmc:native_minecarts](docs/MOD-ABI.md#native-minecart-variants-moddedmcnative_minecarts-v1) | v1 | `register`, `place`, `enable_block_use` |
| [moddedmc:native_screen](docs/MOD-ABI.md#textured-managed-screens-moddedmcnative_screen-v2) | v1, v2 | `show_textured` |
| [moddedmc:native_screen_text](docs/MOD-ABI.md#managed-view-text-input-moddedmcnative_screen_text-v1) | v1 | `attach` |
| [moddedmc:placed_consumable](docs/MOD-ABI.md#placed-consumables-moddedmcplaced_consumable) | v1 | `finish` |
| [moddedmc:placement_presentation](docs/MOD-ABI.md#placement-presentation-moddedmcplacement_presentation-v1) | v1 | `show` |
| [moddedmc:player_actions](docs/MOD-ABI.md#player-actions-moddedmcplayer_actions-v1) | v1, v2 | `add_hover` |
| [moddedmc:player_block_placements](docs/MOD-ABI.md#committed-player-block-placements-moddedmcplayer_block_placements-v1) | v1 | `observe` |
| [moddedmc:player_damage](docs/MOD-ABI.md#player-damage-moddedmcplayer_damage-v1) | v1 | `on_pre_damage`, `last_damage_type`, `on_pre_damage_with_source` |
| [moddedmc:player_death](docs/MOD-ABI.md#player-death-drops-moddedmcplayer_death-v1) | v1 | `on_drops` |
| [moddedmc:player_death_with_kept_inventory](docs/MOD-ABI.md#player-death-with-retained-inventory-moddedmcplayer_death_with_kept_inventory-v1) | v1 | `observe` |
| `moddedmc:player_experience` | v1, v2, v3, v4 | `award` |
| `moddedmc:player_food` | v1, v2, v3, v4, v5 | `describe_consumable`, `finish_consumable_archive` |
| `moddedmc:player_item_transaction` | v1 | `compare`, `compare_equipped`, `compare_archive`, `compare_item_use`, `compare_block_drop` |
| [moddedmc:player_pair_slots](docs/MOD-ABI.md#paired-player-slots-moddedmcplayer_pair_slots-v1) | v1 | `compare` |
| `moddedmc:player_stack_data` | v1, v2 | `compare_lodestone_debit` |
| [moddedmc:player_swing](docs/MOD-ABI.md#player-hand-swings-moddedmcplayer_swing-v1) | v1 | `swing` |
| [moddedmc:portal_travel](docs/MOD-ABI.md#portal-travel-moddedmcportal_travel-v1) | v1 | `enter` |
| [moddedmc:private_containers](docs/MOD-ABI.md#moddedmcprivate_containers) | v1 | `register`, `inspect`, `claim_drops` |
| [moddedmc:private_mesh](docs/MOD-ABI.md#private-mesh-moddedmcprivate_mesh) | v1, v2, v3 | `show` |
| [moddedmc:projectile_state](docs/MOD-ABI.md#controlled-projectile-persistence-moddedmcprojectile_state-v1) | v1 | `register_resume`, `spawn`, `set_state`, `compare_hand` |
| `moddedmc:projectile_world` | v1, v2 | `spawn_controlled_arrow`, `arrow_stacks`, `arrow_post_hurt`, `block_impact`, `firework_payload`, `clear_piercing` |
| [moddedmc:recipe_selection](docs/MOD-ABI.md#recipe-selection-moddedmcrecipe_selection-v1) | v1 | `selected_recipe` |
| [moddedmc:remote_view](docs/MOD-ABI.md#remote-entity-view-moddedmcremote_view-v1) | v1 | `begin`, `input`, `end` |
| `moddedmc:resources` | v1 | `list`, `read`, `generation`, `disable_structure_set`, `read_stack`, `disable_pack_item`, `disable_pack_resource`, `packaged_mod_present` |
| `moddedmc:saved_chunk_snapshots` | v1 | `request` |
| [moddedmc:saved_data](docs/MOD-ABI.md#save-global-data-moddedmcsaved_data-v1) | v1 | `register_key`, `read`, `write` |
| [moddedmc:scoreboard](docs/MOD-ABI.md#native-scoreboard-moddedmcscoreboard-v1) | v1 | `rows`, `ensure_dummy`, `set_dummy_score`, `online_statistics`, `set_friendly_invisibles`, `team_exists`, `sync_team`, `set_team_member`, `remove_team`, `set_friendly_fire`, `flush` |
| [moddedmc:services](docs/MOD-ABI.md#inter-mod-services-moddedmcservices-v1) | v1 | `publish` |
| [moddedmc:spawn_eggs](docs/MOD-ABI.md#spawn-eggs-moddedmcspawn_eggs-v1) | v1 | `bind`, `spawn` |
| [moddedmc:spawner_ticks](docs/MOD-ABI.md#ordinary-spawner-ticks-moddedmcspawner_ticks-v1) | v1 | `subscribe` |
| [moddedmc:stack_data_capacity](docs/MOD-ABI.md#stack-data-capacity-moddedmcstack_data_capacity-v1) | v1 |  |
| [moddedmc:staged_actor_spawn](docs/MOD-ABI.md#moddedmcstaged_actor_spawn) | v1, v2 | `compare_spawn_pair` |
| [moddedmc:structure_cells](docs/MOD-ABI.md#structure-cells-moddedmcstructure_cells-v1) | v1 | `capture`, `transform_state` |
| [moddedmc:structure_mobs](docs/MOD-ABI.md#structure-mobs-moddedmcstructure_mobs-v1) | v1 | `on_load`, `add_spawn` |
| `moddedmc:stuck_movement` | v1 | `apply` |
| `moddedmc:tags` | v1 | `values`, `contains` |
| [moddedmc:text_localization](docs/MOD-ABI.md#text-localization-moddedmctext_localization-v1) | v1 | `resolve` |
| `moddedmc:vanilla_item_overrides` | v1 | `compost`, `fuel`, `remainder` |
| `moddedmc:villager_reputation` | v1 | `reputation` |
| `moddedmc:villager_trades` | v1 | `register` |
| `moddedmc:volume_contacts` | v1 | `blocks`, `entities` |
| `moddedmc:wandering_trades` | v1 | `register` |
| [moddedmc:weathering_copper](docs/MOD-ABI.md#copper-weathering-moddedmcweathering_copper-v1) | v1 | `register` |
| `moddedmc:world` | v1 | `dimension`, `command_dimension`, `selection_bounds`, `has_online_players` |
| [moddedmc:world_explosion](docs/MOD-ABI.md#moddedmcworld_explosion-v1) | v1 | `explode_keep` |
| [moddedmc:world_lifecycle](docs/MOD-ABI.md#world-lifecycle-moddedmcworld_lifecycle-v1) | v1 | `subscribe` |
| [moddedmc:world_mesh](docs/MOD-ABI.md#tracked-world-mesh-moddedmcworld_mesh-v1) | v1, v2 | `publish`, `clear` |
| [moddedmc:world_points](docs/MOD-ABI.md#world-points-of-interest-moddedmcworld_points-v1) | v1 | `points`, `beacon_beam` |
| `moddedmc:worldgen_biomes` | v1 | `register_selector`, `register_surface`, `sample_climate` |
| [moddedmc:worldgen_block_entities](docs/MOD-ABI.md#generation-block-entities-moddedmcworldgen_block_entities-v1) | v1 | `replace_generated`, `spawner_target`, `replace_spawner_target` |
| [moddedmc:worldgen_configured_features](docs/MOD-ABI.md#native-configured-features-moddedmcworldgen_configured_features-v1) | v1 | `register`, `read`, `replace`, `replaceable`, `has_water`, `face_sturdy`, `ocean_floor_height`, `next_int`, `next_float` |
| `moddedmc:worldgen_features` | v1 | `register`, `read`, `replace`, `surface_height` |
| `moddedmc:worldgen_lookup` | v1 | `biomes`, `noise_biomes`, `height_bounds` |
| [moddedmc:worldgen_piece_chests](docs/MOD-ABI.md#piece-loot-chests-moddedmcworldgen_piece_chests-v1) | v1 | `register` |
| [moddedmc:worldgen_procedural_structures](docs/MOD-ABI.md#native-procedural-structures-moddedmcworldgen_procedural_structures-v1) | v1, v2 | `replace_with_block_entity`, `next_i64` |
| [moddedmc:worldgen_spring_filters](docs/MOD-ABI.md#spring-filters-moddedmcworldgen_spring_filters-v1) | v1 | `exclude` |
| `moddedmc:worldgen_structure_groups` | v1 | `groups` |
| `moddedmc:worldgen_structure_replacements` | v1 | `register` |
| [moddedmc:worldgen_structure_terrain](docs/MOD-ABI.md#structure-terrain-moddedmcworldgen_structure_terrain-v1) | v1 | `sample`, `ocean_floor`, `floor`, `align_floor` |
| `moddedmc:worldgen_structures` | v1 | `structures`, `placements`, `spread_candidate`, `ring_chunks`, `structure_start` |
<!-- interface-index:end -->

</details>

## Build from source

Start with the [Windows prerequisites](CONTRIBUTING.md#setup). From the repository root in PowerShell, build the server and run the counter mod's smoke test.

```powershell
git submodule update --init
$env:PUMPKIN_MINECRAFT_SERVER_JAR = "<path to the 26.3 server.jar>"
scripts\engine.ps1 build
scripts\pack-mod.ps1 -Crate counter
scripts\scenario.ps1 -Scenario tests\scenarios\m1-counter.txt -RunDir run\m1 -Fresh
```

The server is `engine\target\pack\pack-dev.exe`. The example mod is `target\mods\counter.mmc`. For a deployment build, use `scripts\engine.ps1 build -Profile release`.

<details>
<summary>Command-line hosting and desktop development</summary>

```powershell
cargo build -p moddedmc --release
target\release\moddedmc.exe run --dir myserver --server engine\target\pack\pack-dev.exe --tunnel playit
# [moddedmc] players join <name>.tun.ply.gg (or <ip>:<port>)
```

Mods go in `myserver\mods`. `--tunnel playit` uses a linked playit agent (run `playit` once to link it); `--tunnel tailscale` prints this machine's tailnet address. A new server folder has telemetry off.

The desktop app in `app/` manages devices, servers, mods and backups, and each hosting machine runs an [agent](docs/DEVICES.md).

```powershell
cargo build -p moddedmc-agent --release
target\release\moddedmc-agent.exe
cd app; npm install; npm run tauri dev   # npm run dev previews the UI in a browser with sample data
```

</details>

## Contributing

Check [CONTRIBUTING.md](CONTRIBUTING.md) before opening an issue or proposing a change. Engine changes go to [devmogged/mmc-engine](https://github.com/devmogged/mmc-engine).

Before porting, run `python scripts/port-progress.py --check-releases alexscaves` to compare the release used by the progress chart with the newest stable Modrinth release across all loaders and Minecraft versions. Omit the crate to scan the roster or add `--json` for release IDs, links and file hashes. This reads metadata only. Check ambiguous pins by version ID and non-Modrinth projects at their source. Run `python scripts/port-progress.py` to draw the progress chart locally.

## Acknowledgements

- [Pumpkin](https://pumpkinmc.org/), the Rust Minecraft server mmc-engine is built on.
- The authors of every mod we port. Each port's crate description names the original release it follows.

This is an independent community project, not affiliated with or endorsed by Mojang Studios, Microsoft, or the Pumpkin project. Minecraft is a trademark of Mojang Studios.
