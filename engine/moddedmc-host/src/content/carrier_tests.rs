use super::*;

#[test]
fn retained_dry_state_resolves_after_boot_consumes_staging_properties() -> io::Result<()> {
    let name = "testmod:source_container";
    let mut blocks = [test_registration(
        name,
        Block::STONE.default_state,
        3,
        false,
    )];
    let states = &mut blocks[0].1.states;
    states[2].retained_source = Some(RetainedSourceDefinition {
        dry: Arc::clone(&states[1].properties),
        source: "minecraft:water".into(),
    });
    let defs = block_definitions(&mut blocks, &mut BTreeMap::new())?;
    assert!(blocks[0].1.states[1].properties.is_empty());

    let dir = tempfile::tempdir()?;
    let mut registry = content::Registry::open(&dir.path().join("registry.dat"), &defs, &[])?;
    let installed = registry
        .block(name)
        .ok_or_else(|| io::Error::other("test block missing"))?
        .states;
    install_retained_sources(&mut registry, &blocks[0].1.states, installed)?;
    Ok(())
}

#[test]
fn overlay_registration_wakes_after_idle_and_after_last_unload() {
    use std::sync::atomic::Ordering::{AcqRel, Acquire};

    let mut world = WorldState::default();
    let pos = BlockPos(Vector3::new(0, 64, 0));
    let state = Block::STONE.default_state.id;
    let _ = HAS_OVERLAY_WORK.swap(false, AcqRel);
    world.track_block(pos, state, false, false);
    assert!(!HAS_OVERLAY_WORK.load(Acquire));

    world.track_block(pos, state, true, false);
    assert!(HAS_OVERLAY_WORK.swap(false, AcqRel));
    assert_eq!(world.overlay_blocks.get(&pos), Some(&state));
    world.track_block(pos, state, true, false);
    assert!(!HAS_OVERLAY_WORK.load(Acquire));

    world.unload_block(pos, state);
    assert!(world.overlay_blocks.is_empty());
    assert!(world.overlays_dirty);
    world.track_block(pos, state, true, false);
    assert!(HAS_OVERLAY_WORK.swap(false, AcqRel));
}

#[allow(clippy::too_many_lines)]
fn test_registration(
    id: &str,
    physical: &'static BlockState,
    state_count: usize,
    default_entity: bool,
) -> (usize, Registration) {
    let states = (0..state_count)
        .map(|i| {
            let mut props = BTreeMap::new();
            if state_count > 1 {
                props.insert("variant".to_owned(), i.to_string());
            }
            RegisteredState {
                map_color: None,
                properties: Arc::new(props),
                comparator_output: None,
                luminance: None,
                face_support: None,
                connections: None,
                predicates: None,
                water_fill: None,
                retained_source: None,
                physical,
                shape: Vec::new(),
                outline_shape: None,
                collision_callback: None,
                landing: None,
                collision_envelope: None,
                visual: content_pack::StateAssets {
                    model: format!("{id}_{i}"),
                    rotating_model: String::new(),
                    overflow_body: String::new(),
                    x: 0,
                    y: 0,
                    orientation: [0.0, 0.0, 0.0, 1.0],
                    bounded: false,
                    logical_model: false,
                    uvlock: false,
                    straight_stair_display: false,
                    block_display_carrier: None,
                    scaffolding: None,
                    trapdoor: false,
                    wall: None,
                    pane: false,
                    multipart: false,
                    beacon_color: None,
                    glass_render: None,
                    player_collision: None,
                },
            }
        })
        .collect();
    (
        0,
        Registration {
            id: id.to_owned(),
            name: id.to_owned(),
            entity: if default_entity {
                id.to_owned()
            } else {
                String::new()
            },
            default_entity,
            item_model: format!("{id}_item"),
            item_alias: None,
            potted_plant: false,
            stripped_to: None,
            item_components: None,
            dispense: None,
            item_tick: None,
            carried_item_tick: None,
            nested_wearer: NestedWearerHooks::default(),
            states,
            material: None,
            placement: None,
            native_placement: None,
            sign_wall: None,
            sign_text_colors: [None; 2],
            falling: false,
            falling_landing: None,
            stateless_falling: None,
            native_rail_pass: None,
            mining_experience: None,
            random_tick: None,
            active_entity_tick_end: None,
            scheduled_tick: None,
            comparator_output: None,
            tooltip: None,
            item_input: None,
            hopper_transfer: None,
            hopper_entity_output: None,
            item_insert_plan: None,
            item_extract_plan: None,
            item_snapshot_view: None,
            item_snapshot_capacity: None,
            item_output: None,
            item_output_candidates: None,
            item_output_view: None,
            item_stack_access: None,
            dispense_target: None,
            physics: None,
            sound_profile: None,
            landing_damage_multiplier: None,
            step: None,
            land: None,
            landing_bounce: None,
            allows_sneak_use: false,
            skip_tick_events: false,
            fire: None,
            copper_stage: None,
            copper_ids: None,
            model_tints: BTreeMap::new(),
        },
    )
}

#[test]
fn ordinary_carriers_preserve_fluid_even_for_identical_models_and_saved_slots() -> io::Result<()> {
    let wet = Block::SCULK_SENSOR
        .states
        .iter()
        .find(|s| s.id.is_waterlogged())
        .ok_or_else(|| io::Error::other("missing waterlogged sculk sensor"))?;
    let dry = Block::SCULK_SENSOR
        .states
        .iter()
        .find(|s| !s.id.is_waterlogged())
        .ok_or_else(|| io::Error::other("missing dry sculk sensor"))?;
    let mut blocks = vec![test_registration("test:partial", dry, 2, false)];
    let states = &mut blocks[0].1.states;
    states[1].physical = wet;
    states[1].visual.model = states[0].visual.model.clone();
    let mut saved = BTreeMap::new();
    let defs = block_definitions(&mut blocks, &mut saved)?;
    let assigned = &defs[0].states;
    assert!(!assigned[0].carrier.is_waterlogged());
    assert!(assigned[1].carrier.is_waterlogged());
    assert_eq!(saved.len(), 2);
    // An old world can have a wet carrier persisted for a dry look.
    for id in saved.values_mut() {
        *id = assigned[1].carrier.as_u16();
    }
    let reloaded = block_definitions(&mut blocks, &mut saved)?;
    assert!(!reloaded[0].states[0].carrier.is_waterlogged());
    assert_eq!(reloaded[0].states[1].carrier, assigned[1].carrier);
    Ok(())
}

#[test]
fn flower_pot_states_must_share_the_native_template_and_implicit_entity() {
    let (_, single) = test_registration("test:pot", Block::POTTED_POPPY.default_state, 1, true);
    let (_, mut multi) = test_registration("test:pot", Block::POTTED_POPPY.default_state, 2, true);
    let (_, mut empty) = test_registration("test:pot", Block::POTTED_POPPY.default_state, 1, true);
    empty.states.clear();
    let (_, explicit) = test_registration("test:pot", Block::POTTED_POPPY.default_state, 2, false);
    assert!(flower_pot_eligible(&single));
    assert!(flower_pot_eligible(&multi));
    assert!(!flower_pot_eligible(&empty));
    assert!(!flower_pot_eligible(&explicit));
    multi.states[1].physical = Block::STONE.default_state;
    assert!(!flower_pot_eligible(&multi));
}

#[test]
fn carrier_pools_are_disjoint_and_never_reserve_replacements() -> io::Result<()> {
    let full: Vec<_> = full_cube_carriers().collect();
    let (non_cube, overflow_dry, overflow_wet) = non_cube_ordinary_carriers()?;
    let dry_leaves: Vec<_> = reserve_dry_leaves().collect();
    assert!(full.len() > 1300);
    assert!(non_cube.len() > 500);

    let mut reserved = HashSet::new();
    let mut replacements = HashSet::new();
    for (carrier, replacement) in full
        .into_iter()
        .chain(non_cube)
        .chain(dry_leaves)
        .chain([overflow_dry, overflow_wet])
    {
        assert_ne!(carrier, replacement);
        assert!(reserved.insert(carrier), "duplicate carrier {carrier:?}");
        replacements.insert(replacement);
    }
    assert!(
        replacements.iter().all(|rep| !reserved.contains(rep)),
        "a carrier replacement is itself reserved"
    );
    Ok(())
}

#[test]
fn terrain_cubes_beat_earlier_multi_state_blocks_and_overflow_uses_logical_models() -> io::Result<()>
{
    let mut blocks = Vec::new();
    // Alphabetically early mod with 200 multi-state blocks (2,000 looks -> exceeds stock pool).
    for i in 0..200 {
        blocks.push(test_registration(
            &format!("aaaa:machine_{i:03}"),
            Block::STONE.default_state,
            10,
            false,
        ));
    }
    // Alphabetically late terrain cube (like quark:limestone, even with default_entity=true).
    blocks.push(test_registration(
        "zzzz:limestone",
        Block::STONE.default_state,
        1,
        true,
    ));
    let mut saved = BTreeMap::new();
    let defs = block_definitions(&mut blocks, &mut saved)?;
    let limestone_idx = blocks
        .iter()
        .position(|(_, b)| b.id == "zzzz:limestone")
        .ok_or_else(|| io::Error::other("missing limestone"))?;
    let limestone = &blocks[limestone_idx].1.states[0];
    assert!(
        !limestone.visual.logical_model,
        "single-state terrain cube should receive a dedicated stock carrier"
    );
    assert!(!limestone.visual.bounded);
    assert!(limestone.visual.rotating_model.is_empty());

    let logical_count = blocks
        .iter()
        .flat_map(|(_, b)| b.states.iter())
        .filter(|s| s.visual.logical_model)
        .count();
    let bounded_count = blocks
        .iter()
        .flat_map(|(_, b)| b.states.iter())
        .filter(|s| s.visual.bounded)
        .count();
    assert!(logical_count > 0, "excess looks should use logical models");
    assert_eq!(
        bounded_count, 0,
        "static overflow must never spawn displays"
    );
    assert_eq!(defs.len(), blocks.len());
    Ok(())
}

#[test]
fn saved_carriers_stay_stable_when_earlier_mods_are_added() -> io::Result<()> {
    // First boot: only mod `zzzz` installed.
    let mut first_blocks = vec![
        test_registration("zzzz:limestone", Block::STONE.default_state, 1, false),
        test_registration("zzzz:jasper", Block::STONE.default_state, 1, false),
    ];
    let mut saved = BTreeMap::new();
    let first_defs = block_definitions(&mut first_blocks, &mut saved)?;
    let first_carriers: HashMap<_, _> = first_defs
        .iter()
        .map(|d| (d.name.clone(), d.states[0].carrier))
        .collect();

    // Second boot: alphabetically earlier mod `aaaa` is added alongside `zzzz`.
    let mut second_blocks = vec![
        test_registration("aaaa:cave_stone", Block::STONE.default_state, 1, false),
        test_registration("aaaa:radrock", Block::STONE.default_state, 1, false),
        test_registration("zzzz:limestone", Block::STONE.default_state, 1, false),
        test_registration("zzzz:jasper", Block::STONE.default_state, 1, false),
    ];
    let second_defs = block_definitions(&mut second_blocks, &mut saved)?;
    for name in ["zzzz:limestone", "zzzz:jasper"] {
        let second = second_defs
            .iter()
            .find(|d| d.name == name)
            .ok_or_else(|| io::Error::other("missing block"))?
            .states[0]
            .carrier;
        assert_eq!(
            second, first_carriers[name],
            "carrier shifted for {name} after adding an earlier mod"
        );
    }
    Ok(())
}

#[test]
fn stale_pending_block_entities_are_pruned_and_chunk_marked_dirty() {
    use pumpkin_world::chunk::io::Dirtiable;

    let chunk = pumpkin_world::chunk::ChunkData::empty(0, 0);
    chunk.mark_dirty(false);
    let vanilla_pos = BlockPos(Vector3::new(1, 64, 1));
    let stale_pos = BlockPos(Vector3::new(2, 64, 2));
    chunk
        .section
        .set_block_absolute_y(1, 64, 1, Block::CHEST.default_state.id);
    chunk
        .section
        .set_block_absolute_y(2, 64, 2, Block::STONE.default_state.id);

    let mut vanilla_nbt = NbtCompound::new();
    vanilla_nbt.put_string("id", "minecraft:chest".into());
    let mut stale_nbt = NbtCompound::new();
    stale_nbt.put_string("id", "quark:limestone".into());
    let mut pending = chunk
        .pending_block_entities
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    pending.insert(vanilla_pos, vanilla_nbt);
    pending.insert(stale_pos, stale_nbt);
    drop(pending);

    assert_eq!(super::prune_stale_pending_block_entities(&chunk), 1);
    assert!(
        chunk.is_dirty(),
        "pruning stale entries must mark chunk dirty"
    );
    let pending = chunk
        .pending_block_entities
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert!(pending.contains_key(&vanilla_pos));
    assert!(!pending.contains_key(&stale_pos));
    drop(pending);

    chunk.mark_dirty(false);
    assert_eq!(super::prune_stale_pending_block_entities(&chunk), 0);
    assert!(!chunk.is_dirty());
}

fn base_block_entity_nbt(id: &str, pos: BlockPos) -> NbtCompound {
    let mut nbt = NbtCompound::new();
    nbt.put_string("id", id.into());
    nbt.put_int("x", pos.0.x);
    nbt.put_int("y", pos.0.y);
    nbt.put_int("z", pos.0.z);
    nbt
}

fn install_lazy_entity_test_blocks()
-> Result<(BlockStateId, BlockStateId, BlockStateId), Box<dyn std::error::Error>> {
    let mut blocks = vec![
        test_registration("testmod:lazy_stone", Block::STONE.default_state, 1, true),
        test_registration(
            "testmod:eager_machine",
            Block::STONE.default_state,
            1,
            false,
        ),
        test_registration(
            "testmod:entityless_stone",
            Block::STONE.default_state,
            1,
            false,
        ),
    ];
    blocks[1].1.entity = "testmod:eager_machine".into();

    let mut saved_carriers = BTreeMap::new();
    let defs = block_definitions(&mut blocks, &mut saved_carriers)?;
    assert!(defs[0].lazy_entity && !defs[1].lazy_entity && !defs[2].lazy_entity);

    let dir = tempfile::tempdir()?;
    content::Registry::open(&dir.path().join("registry.json"), &defs, &[])?.install()?;
    let state_of = |name: &str| -> Result<BlockStateId, io::Error> {
        content::block(name)
            .map(|b| b.default_state.id)
            .ok_or_else(|| io::Error::other(format!("missing {name}")))
    };
    Ok((
        state_of("testmod:lazy_stone")?,
        state_of("testmod:eager_machine")?,
        state_of("testmod:entityless_stone")?,
    ))
}

#[test]
fn lazy_entity_with_custom_data_survives_save_reload_and_pruner()
-> Result<(), Box<dyn std::error::Error>> {
    use pumpkin_world::chunk::{ChunkData, io::Dirtiable};

    let (lazy_state, eager_state, entityless_state) = install_lazy_entity_test_blocks()?;

    let chunk = ChunkData::empty(0, 0);
    let [
        pos_lazy_custom,
        pos_lazy_field,
        pos_lazy_empty,
        pos_eager_empty,
        pos_entityless_stale,
        pos_vanilla,
    ] = [1, 2, 3, 4, 5, 6].map(|x| BlockPos(Vector3::new(x, 64, 1)));
    for (pos, state) in [
        (pos_lazy_custom, lazy_state),
        (pos_lazy_field, lazy_state),
        (pos_lazy_empty, lazy_state),
        (pos_eager_empty, eager_state),
        (pos_entityless_stale, entityless_state),
        (pos_vanilla, Block::CHEST.default_state.id),
    ] {
        chunk
            .section
            .set_block_absolute_y(pos.0.x as usize, 64, 1, state);
    }

    let mut lazy_custom = base_block_entity_nbt("testmod:lazy_stone", pos_lazy_custom);
    let mut custom_ns = NbtCompound::new();
    custom_ns.put_int("energy", 99);
    let mut custom_root = NbtCompound::new();
    custom_root.put_compound("testmod", custom_ns);
    lazy_custom.put_compound("PumpkinCustomData", custom_root);

    let mut lazy_field = base_block_entity_nbt("testmod:lazy_stone", pos_lazy_field);
    lazy_field.put_int("charge", 42);

    let mut pending = chunk
        .pending_block_entities
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    pending.insert(pos_lazy_custom, lazy_custom);
    pending.insert(pos_lazy_field, lazy_field);
    pending.insert(
        pos_lazy_empty,
        base_block_entity_nbt("testmod:lazy_stone", pos_lazy_empty),
    );
    pending.insert(
        pos_eager_empty,
        base_block_entity_nbt("testmod:eager_machine", pos_eager_empty),
    );
    pending.insert(
        pos_entityless_stale,
        base_block_entity_nbt("testmod:entityless_stone", pos_entityless_stale),
    );
    pending.insert(
        pos_vanilla,
        base_block_entity_nbt("minecraft:chest", pos_vanilla),
    );
    drop(pending);

    let reloaded = ChunkData::internal_from_bytes(&chunk.internal_to_bytes(), Vector2::new(0, 0))?;
    reloaded.mark_dirty(false);
    assert_eq!(super::prune_stale_pending_block_entities(&reloaded), 2);
    assert!(reloaded.is_dirty());

    let pending = reloaded
        .pending_block_entities
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    assert_eq!(
        pending
            .get(&pos_lazy_custom)
            .and_then(|c| c.get_compound("PumpkinCustomData"))
            .and_then(|c| c.get_compound("testmod"))
            .and_then(|c| c.get_int("energy")),
        Some(99)
    );
    assert_eq!(
        pending
            .get(&pos_lazy_field)
            .and_then(|c| c.get_int("charge")),
        Some(42)
    );
    assert!(pending.contains_key(&pos_eager_empty) && pending.contains_key(&pos_vanilla));
    assert!(!pending.contains_key(&pos_lazy_empty) && !pending.contains_key(&pos_entityless_stale));
    drop(pending);

    let reloaded_again =
        ChunkData::internal_from_bytes(&reloaded.internal_to_bytes(), Vector2::new(0, 0))?;
    reloaded_again.mark_dirty(false);
    assert_eq!(
        super::prune_stale_pending_block_entities(&reloaded_again),
        0
    );
    assert!(!reloaded_again.is_dirty());
    Ok(())
}

#[test]
fn observable_states_bitset_handles_sparse_and_empty_ranges() {
    let empty = ObservableStates::from_states([]);
    assert!(empty.is_empty());
    assert!(!empty.contains_id(0));
    assert!(!empty.contains_id(30_000));
    let set = ObservableStates::from_states([30_000, 30_063, 30_064, 31_200]);
    assert!(!set.is_empty());
    assert!(!set.contains_id(29_999));
    assert!(set.contains_id(30_000));
    assert!(!set.contains_id(30_001));
    assert!(set.contains_id(30_063));
    assert!(set.contains_id(30_064));
    assert!(set.contains_id(31_200));
    assert!(!set.contains_id(31_201));
}

#[test]
fn lazy_default_entity_blocks_respect_skip_tick_events() {
    unsafe extern "C" fn noop_tick(
        _: abi::WorldRef,
        _: u64,
        _: *const abi::ContentEvent,
        _: usize,
    ) {
    }
    let ticks = BTreeMap::from([(0usize, noop_tick as abi::ContentTick)]);
    let mut skipped =
        test_registration("create:zinc_ore", Block::GOLD_ORE.default_state, 1, true).1;
    skipped.skip_tick_events = true;
    let skipped_rt = RuntimeBlock::from_registration(0, &mut skipped);
    let mut normal =
        test_registration("create:brass_casing", Block::STONE.default_state, 1, true).1;
    let normal_rt = RuntimeBlock::from_registration(0, &mut normal);

    // Passive lazy default-entity block with skip_tick_events must not be observed.
    assert!(!super::should_observe_state(
        true,
        true,
        false,
        Some(&skipped_rt),
        &ticks
    ));
    // Still observed if it has an overlay.
    assert!(super::should_observe_state(
        true,
        true,
        true,
        Some(&skipped_rt),
        &ticks
    ));
    // Lazy default-entity block without skip_tick_events is still observed when mod ticks.
    assert!(super::should_observe_state(
        true,
        true,
        false,
        Some(&normal_rt),
        &ticks
    ));
    // Non-lazy custom block entities are tracked via block-entity load, never chunk scan.
    assert!(!super::should_observe_state(
        true,
        false,
        true,
        Some(&normal_rt),
        &ticks
    ));
}

fn trapdoor_registration(id: &str) -> (usize, Registration) {
    use pumpkin_data::block_properties::{BlockProperties, OakTrapdoorLikeProperties};

    let all = Block::IRON_TRAPDOOR.states;
    let mut registration =
        test_registration(id, Block::IRON_TRAPDOOR.default_state, all.len(), false);
    for (state, physical) in registration.1.states.iter_mut().zip(all.iter()) {
        state.physical = physical;
        state.properties = Arc::new(
            OakTrapdoorLikeProperties::from_state_id(physical.id)
                .to_props()
                .iter()
                .map(|prop| (prop.key_str().to_owned(), prop.value_str().to_owned()))
                .collect(),
        );
    }
    registration
}

#[test]
fn dedicated_trapdoor_wire_power_is_family_identity_not_logical_power() -> io::Result<()> {
    use pumpkin_data::block_properties::{BlockProperties, OakTrapdoorLikeProperties};

    let mut blocks = [
        trapdoor_registration("create:framed_glass_trapdoor"),
        trapdoor_registration("create:train_trapdoor"),
    ];
    for (_, block) in &blocks {
        assert!(crate::content_trapdoors::has_trapdoor_shape(&block.states));
    }
    let defs = block_definitions(&mut blocks, &mut BTreeMap::new())?;
    assert_eq!(defs.len(), 2);
    assert_eq!(defs[0].name, "create:framed_glass_trapdoor");
    assert_eq!(defs[1].name, "create:train_trapdoor");
    for (definition, family) in defs.iter().zip([false, true]) {
        assert_eq!(definition.states.len(), 64);
        for state in &definition.states {
            let mut logical = OakTrapdoorLikeProperties::from_state_id(state.physical.id);
            logical.powered = !logical.powered;
            let opposite_power = logical.to_state_id(&Block::IRON_TRAPDOOR);
            let opposite = definition
                .states
                .iter()
                .find(|other| other.physical.id == opposite_power)
                .ok_or_else(|| io::Error::other("missing opposite logical power selector"))?;
            assert_eq!(state.carrier, opposite.carrier);
            logical.powered = family;
            assert_eq!(
                state.carrier,
                logical.to_state_id(crate::content_trapdoors::CARRIER)
            );
        }
    }
    for (first, second) in defs[0].states.iter().zip(&defs[1].states) {
        assert_ne!(first.carrier, second.carrier);
    }
    for (_, block) in &blocks {
        for state in &block.states {
            assert!(state.visual.trapdoor);
            assert!(!state.visual.model.is_empty());
            assert!(state.visual.rotating_model.is_empty());
        }
    }
    Ok(())
}

#[test]
fn framed_trapdoor_retains_terrain_model_among_three_families() -> io::Result<()> {
    // Synthetic registration shapes and model names only. This reproduces the
    // lexical order of enabled Alex's Caves and Create trapdoor registrations;
    // no package, asset, connected atlas, or game is opened.
    let mut blocks = [
        trapdoor_registration("alexscaves:pewen_trapdoor"),
        trapdoor_registration("create:framed_glass_trapdoor"),
        trapdoor_registration("create:train_trapdoor"),
    ];
    for (_, block) in &blocks {
        assert!(crate::content_trapdoors::has_trapdoor_shape(&block.states));
    }
    let defs = block_definitions(&mut blocks, &mut BTreeMap::new())?;
    assert_eq!(defs.len(), 3);
    assert_eq!(defs[1].name, "create:framed_glass_trapdoor");
    let framed = &blocks[1].1.states;
    assert_eq!(framed.len(), 64);
    assert!(framed.iter().all(|state| state.visual.trapdoor));
    // The current connected texture catalog collects only state.visual.model.
    // A bounded display-only fallback discards that terrain selection and
    // cannot satisfy the original family's connected face contract.
    let model = &framed[0].visual;
    assert!(
        framed.iter().all(|state| {
            !state.visual.model.is_empty() && state.visual.rotating_model.is_empty()
        }),
        "framed trapdoor lost its terrain model: model={:?}, rotating_model={:?}, bounded={}",
        model.model,
        model.rotating_model,
        model.bounded
    );
    Ok(())
}
