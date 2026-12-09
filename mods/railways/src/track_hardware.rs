use std::panic::catch_unwind;

use moddedmc_api::{
    RegistrationError, Registry, abi,
    block_physics::BlockPhysics,
    block_tooltips::{self, Context},
    content::{self, Block, BlockMaterial, CollisionBox, Content, Placement, State},
    interaction::{BlockUseResult, UseBlock},
    mobs::{self, ProjectileImpact},
    services::{
        self,
        create_tracks::{SwitchAction, Tracks},
    },
};
use serde::Deserialize;
use serde_json::{Value, json};

const COUPLER: &str = "railways:track_coupler";
const ANDESITE_SWITCH: &str = "railways:track_switch_andesite";
const BRASS_SWITCH: &str = "railways:track_switch_brass";
const NETHERITE: &str = "minecraft:netherite_block";
const MODES: [&str; 3] = ["both", "coupling", "decoupling"];
const FACINGS: [(&str, i16); 4] = [("south", 90), ("west", 180), ("north", 270), ("east", 0)];

pub(super) fn register(
    registry: &mut Registry<'_>,
    content: Content,
    physics: BlockPhysics,
    tracks: Tracks,
) -> Result<(), RegistrationError> {
    let tooltips = block_tooltips::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for (id, label, palette) in [
        (COUPLER, "Train Coupler", "podzol"),
        (ANDESITE_SWITCH, "Andesite Track Switch", "podzol"),
        (BRASS_SWITCH, "Brass Track Switch", "terracotta_brown"),
    ] {
        let key = id
            .strip_prefix("railways:")
            .ok_or(RegistrationError::InvalidDefinition)?;
        let mut rows = Vec::new();
        if id == COUPLER {
            for mode in MODES {
                for powered in [false, true] {
                    rows.push((
                        format!("mode={mode},powered={powered}"),
                        format!("railways:block/{key}/block_{mode}"),
                        0,
                        None,
                    ));
                }
            }
        } else {
            for (index, (facing, rotation)) in FACINGS.into_iter().enumerate() {
                for locked in [false, true] {
                    rows.push((
                        format!("facing={facing},locked={locked}"),
                        format!("railways:block/{key}/block"),
                        rotation,
                        Some(switch_shape(id == ANDESITE_SWITCH, (index + 2) % 4)),
                    ));
                }
            }
        }
        let states = rows
            .iter()
            .map(|(properties, model, y, _)| State {
                properties,
                physical: NETHERITE,
                model,
                rotating_model: "",
                x: 0,
                y: *y,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            })
            .collect::<Vec<_>>();
        content.add_block(
            registry,
            &Block {
                id,
                display_name: label,
                entity: id,
                item_model: &format!("railways:item/{key}"),
                states: &states,
            },
            Some(super::palettes::place),
        )?;
        for (properties, _, _, shape) in &rows {
            if let Some(shape) = shape {
                content.set_state_shapes(
                    registry,
                    &format!("{id}[{properties}]"),
                    shape,
                    shape,
                    None,
                )?;
            }
        }
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:gold_block",
                hardness: None,
                map_color: Some(palette),
            },
        )?;
        physics.set(registry, id, 3.0, 6.0, true, NETHERITE)?;
        tooltips.register(registry, id, inspect)?;
    }
    let range = super::server_config::CONFIG
        .switch_placement_range
        .clamp(16, 128);
    let switches = [ANDESITE_SWITCH, BRASS_SWITCH];
    for id in switches {
        if tracks.declare_switch(id, range) != Some(true) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    if tracks.enable_automatic_switch(BRASS_SWITCH) != Some(true) {
        return Err(RegistrationError::InvalidDefinition);
    }
    if tracks.declare_coupler(COUPLER, super::server_config::CONFIG.strict_coupler) != Some(true) {
        return Err(RegistrationError::InvalidDefinition);
    }
    content.on_comparator_output(
        registry,
        &[ANDESITE_SWITCH, BRASS_SWITCH, COUPLER],
        |world, position, state| {
            let Some(tracks) = super::TRACKS.get() else {
                return 0;
            };
            if content::require()
                .ok()
                .and_then(|content| content.describe_state(state))
                .is_some_and(|selector| selector.split('[').next() == Some(COUPLER))
            {
                tracks.coupler_output(world, position)
            } else {
                tracks.switch_output(world, position)
            }
        },
    )?;
    mobs::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_projectile_impact(registry, projectile_impact)
}

fn projectile_impact(impact: ProjectileImpact<'_>) -> bool {
    let Some(position) = impact.block.filter(|_| !impact.world_border) else {
        return false;
    };
    let selector = super::hardware::state_at(impact.world, position)
        .and_then(|state| content::require().ok()?.describe_state(state));
    if !matches!(
        selector
            .as_deref()
            .and_then(|state| state.split('[').next()),
        Some(ANDESITE_SWITCH | BRASS_SWITCH)
    ) {
        return false;
    }
    if let Some(tracks) = super::TRACKS.get() {
        tracks.cycle_switch(impact.world, position, SwitchAction::Cycle);
    }
    // The Java handler discards only Arrow. SpectralArrow and Trident are sibling types.
    impact.projectile.registry_id() == "minecraft:arrow" && impact.projectile.discard()
}

unsafe extern "C" fn inspect(context: *const Context, sink: abi::Sink) -> bool {
    catch_unwind(|| {
        // SAFETY: the host borrows this context and sink for the current callback.
        let Some(context) = (unsafe { context.as_ref() }) else {
            return false;
        };
        // SAFETY: the world reference is valid for the host's inspection callback.
        let rows = unsafe {
            services::with_borrowed_world(context.world, |world| {
                let tracks = *super::TRACKS.get()?;
                let state = content::require().ok()?.describe_state(context.state)?;
                let (id, props) = state.strip_suffix(']')?.split_once('[')?;
                if id == COUPLER {
                    let mode = props
                        .split(',')
                        .find_map(|prop| prop.strip_prefix("mode="))?;
                    let (status, names) = tracks.inspect_coupler(world, context.position)?;
                    let [first, second] =
                        names.map(|name| if name.is_empty() { "None".into() } else { name });
                    let mode = match mode {
                        "coupling" => "Coupling",
                        "decoupling" => "Decoupling",
                        _ => "Both",
                    };
                    let action = match status.output & 12 {
                        8 => "Couple",
                        4 => "Decouple",
                        _ => "None",
                    };
                    let mut rows = vec![
                        tooltip("Train Coupler", 0xffffff),
                        tooltip("Allowed mode", 0xffff55),
                        tooltip(mode, 0xffff55),
                        tooltip(&format!("Train 1: {first}"), 0xffaa00),
                        tooltip(&format!("Train 2: {second}"), 0xffaa00),
                        tooltip(&format!("Action: {action}"), 0x55ff55),
                    ];
                    let error = if !status.valid_targets {
                        Some("Invalid track targets")
                    } else if status.mode_blocked {
                        Some("Operation mode does not permit this action")
                    } else if status.output & 3 != 3 {
                        Some("Missing train")
                    } else if status.output == 3 {
                        Some("Carriages are misaligned or facing the wrong way")
                    } else {
                        None
                    };
                    if let Some(error) = error {
                        rows.push(tooltip(error, 0xaa0000));
                    }
                    Some(rows)
                } else {
                    let route = match tracks.switch_output(world, context.position) {
                        1 => "Left",
                        2 => "Right",
                        _ => "Straight",
                    };
                    Some(vec![
                        tooltip("Track Switch", 0xffffff),
                        tooltip("Selected route", 0xffff55),
                        tooltip(route, 0xffff55),
                    ])
                }
            })
        }
        .flatten();
        let Some(rows) = rows else { return false };
        let Ok(json) = serde_json::to_vec(&json!({"lines": rows})) else {
            return false;
        };
        // SAFETY: the host supplies a live sink that immediately copies the JSON.
        unsafe { block_tooltips::emit(sink, &json) }
    })
    .unwrap_or(false)
}

fn tooltip(text: &str, color: u32) -> Value {
    json!({"parts": [{"text": text, "color": color}]})
}

fn switch_shape(manual: bool, turns: usize) -> Vec<CollisionBox> {
    let mut parts = vec![[0, 0, 0, 16, 5, 16]];
    if manual {
        parts.extend([[3, 0, 7, 13, 15, 9], [6, 13, 6, 10, 15, 10]]);
    }
    parts
        .into_iter()
        .map(|mut part| {
            for _ in 0..turns {
                let [x, y, z, x2, y2, z2] = part;
                part = [16 - z2, y, x, 16 - z, y2, x2];
            }
            let [x, y, z, x2, y2, z2] = part;
            CollisionBox {
                min: [x, y, z].map(|value| f64::from(value) / 16.0),
                max: [x2, y2, z2].map(|value| f64::from(value) / 16.0),
            }
        })
        .collect()
}

pub(super) fn owns(id: &str) -> bool {
    matches!(id, COUPLER | ANDESITE_SWITCH | BRASS_SWITCH)
}

pub(super) fn placed(args: Placement<'_>, content: Content, id: &str) -> Option<u32> {
    if id == COUPLER {
        let powered = args.world.has_neighbor_signal(args.position);
        return content.state(&format!("{id}[mode=both,powered={powered}]"));
    }
    let direction = ((args.yaw / 90.0 + 0.5).floor() as i32).rem_euclid(4) as usize;
    let (facing, _) = FACINGS[direction];
    let mut below = args.position;
    below.y -= 1;
    let locked = args.world.signal(below, 0) != 0;
    content.state(&format!("{id}[facing={facing},locked={locked}]"))
}

#[derive(Deserialize)]
struct ItemId {
    id: String,
}

pub(super) fn use_switch(context: &UseBlock<'_>) -> Option<BlockUseResult> {
    let selector = content::require().ok()?.describe_state(context.state)?;
    if !matches!(selector.split('[').next()?, ANDESITE_SWITCH | BRASS_SWITCH) {
        return None;
    }
    if context.with_item
        && context
            .stack
            .read()
            .and_then(|stack| fastnbt::from_bytes::<ItemId>(&stack).ok())
            .is_some_and(|stack| stack.id == "create:wrench")
    {
        return None;
    }
    let action = if context.sneaking {
        SwitchAction::Left
    } else {
        SwitchAction::Right
    };
    super::TRACKS
        .get()?
        .cycle_switch(context.world, context.position, action);
    Some(BlockUseResult::Success)
}

pub(super) fn wrench(context: &UseBlock<'_>) -> BlockUseResult {
    let Some(content) = content::require().ok() else {
        return BlockUseResult::Pass;
    };
    let Some(current) = content.describe_state(context.state) else {
        return BlockUseResult::Pass;
    };
    let Some(properties) = current.strip_prefix("railways:track_coupler[mode=") else {
        return BlockUseResult::Pass;
    };
    if !context.with_item
        || context.sneaking
        || !context
            .stack
            .read()
            .and_then(|stack| fastnbt::from_bytes::<ItemId>(&stack).ok())
            .is_some_and(|stack| stack.id == "create:wrench")
    {
        return BlockUseResult::Pass;
    }
    let Some((mode, suffix)) = properties.split_once(',') else {
        return BlockUseResult::Fail;
    };
    let Some(index) = MODES.iter().position(|candidate| *candidate == mode) else {
        return BlockUseResult::Fail;
    };
    let next = MODES[(index + 1) % MODES.len()];
    if content
        .state(&format!("{COUPLER}[mode={next},{suffix}"))
        .is_some_and(|next| {
            context
                .world
                .compare_state(context.position, context.state, next)
        })
    {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}
