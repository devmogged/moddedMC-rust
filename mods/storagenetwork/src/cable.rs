//! Cable state and collision from 1.13.2 BlockCable/ShapeBuilder.
//! All seven cable blocks share the connection geometry, but keep distinct
//! inventory roles and models.

use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, CellEdit},
    content::{
        self, Block, BlockMaterial, BlockUpdate, Content, ContentEvent, NeighborShape, Placement,
        ShapeBox, State, World,
    },
    interaction::BlockAttackStart,
};
use std::{collections::HashMap, sync::OnceLock};

use crate::{Runtime, blocks, topology};

pub const ID: &str = "storagenetwork:kabel";
const STONE_FACADE: &str = "minecraft:stone";
type Compound = HashMap<String, Value>;

#[cfg(test)]
const _: () =
    assert!(crate::release_block_strengths::CABLE_HARDNESS.to_bits() == 0.2_f32.to_bits());

pub fn texture_kind(id: &str) -> Option<&'static str> {
    Some(match id {
        ID => "item",
        "storagenetwork:storage_kabel" => "storage",
        "storagenetwork:filter_kabel" => "filter",
        "storagenetwork:import_kabel" => "import",
        "storagenetwork:import_filter_kabel" => "importfilter",
        "storagenetwork:export_kabel" => "export",
        "storagenetwork:process_kabel" => "process",
        _ => return None,
    })
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct CableState {
    cables: u8,
    inventory: Option<u8>,
    wet: bool,
    facade: bool,
}

impl CableState {
    fn all() -> impl Iterator<Item = Self> {
        (0..64).flat_map(|cables| {
            std::iter::once(None)
                .chain(
                    (0..6)
                        .filter(move |face| cables & (1 << face) == 0)
                        .map(Some),
                )
                .flat_map(move |inventory| {
                    [false, true].map(move |wet| Self {
                        cables,
                        inventory,
                        wet,
                        facade: false,
                    })
                })
        })
    }

    // Keep every previous raw state map and its registration order. The owner
    // resolves saved custom properties exactly, so adding a false key to an
    // old unadorned state would change its persisted identity.
    fn all_for(id: &str) -> impl Iterator<Item = Self> {
        let ordinary = id == ID;
        Self::all().chain(
            Self::all()
                .filter(move |state| ordinary && !state.wet)
                .map(|state| Self {
                    facade: true,
                    ..state
                }),
        )
    }

    fn properties(self) -> String {
        let mut parts: Vec<_> = blocks::FACING
            .iter()
            .enumerate()
            .map(|(face, name)| {
                let connection = if self.inventory == Some(face as u8) {
                    "inventory"
                } else if self.cables & (1 << face) != 0 {
                    "cable"
                } else {
                    "none"
                };
                format!("{name}={connection}")
            })
            .collect();
        parts.push(format!("waterlogged={}", self.wet));
        if self.facade {
            parts.push("has_facade=true".into());
        }
        parts.join(",")
    }

    fn arms(self) -> u8 {
        self.cables | self.inventory.map_or(0, |face| 1 << face)
    }

    fn state(self, content: Content, id: &str) -> Option<u32> {
        content.state(&format!("{id}[{}]", self.properties()))
    }
}

fn shape(arms: u8) -> Vec<ShapeBox> {
    let mut boxes = vec![ShapeBox {
        min: [6; 3],
        max: [10; 3],
    }];
    for (face, &(x, y, z)) in topology::FACES.iter().enumerate() {
        if arms & (1 << face) == 0 {
            continue;
        }
        let mut arm = ShapeBox {
            min: [6; 3],
            max: [10; 3],
        };
        for (axis, direction) in [x, y, z].into_iter().enumerate() {
            if direction < 0 {
                arm.min[axis] = 0;
                arm.max[axis] = 6;
            } else if direction > 0 {
                arm.min[axis] = 10;
                arm.max[axis] = 16;
            }
        }
        boxes.push(arm);
    }
    boxes
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    def: blocks::Definition,
) -> Result<(), RegistrationError> {
    let texture = texture_kind(def.id).ok_or(RegistrationError::InvalidDefinition)?;
    let model_kind = if texture == "item" { "cable" } else { texture };
    let rows: Vec<_> = CableState::all_for(def.id)
        .map(|state| {
            let visible_facade = state.facade && crate::settings::facades_enabled();
            let (physical, model, shape) = if visible_facade {
                (
                    STONE_FACADE.into(),
                    "minecraft:block/stone".into(),
                    vec![ShapeBox {
                        min: [0; 3],
                        max: [16; 3],
                    }],
                )
            } else {
                (
                    format!("minecraft:iron_chain[axis=y,waterlogged={}]", state.wet),
                    format!("storagenetwork:block/native_{model_kind}_{}", state.arms()),
                    shape(state.arms()),
                )
            };
            (state.properties(), physical, model, shape)
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(properties, physical, model, shape)| State {
            properties,
            physical,
            model,
            shape,
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
        })
        .collect();
    let item_model = format!(
        "storagenetwork:item/{}",
        def.id.strip_prefix("storagenetwork:").unwrap()
    );
    content.add_block(
        registry,
        &Block {
            id: def.id,
            display_name: def.label,
            entity: def.id,
            item_model: &item_model,
            states: &states,
        },
        Some(blocks::placed),
    )?;
    content.set_block_material(
        registry,
        def.id,
        &BlockMaterial {
            template: "minecraft:iron_chain",
            hardness: Some(crate::release_block_strengths::CABLE_HARDNESS),
            map_color: None,
        },
    )
}

fn decode(content: Content, state: u32) -> Option<(blocks::Definition, CableState)> {
    static STATES: OnceLock<HashMap<u32, (blocks::Definition, CableState)>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            blocks::BLOCKS
                .iter()
                .copied()
                .filter(|def| texture_kind(def.id).is_some())
                .flat_map(|def| {
                    CableState::all_for(def.id)
                        .filter_map(move |s| Some((s.state(content, def.id)?, (def, s))))
                })
                .collect()
        })
        .get(&state)
        .copied()
}

pub fn kind(content: Content, state: u32) -> Option<(blocks::Definition, u8)> {
    let (def, state) = decode(content, state)?;
    // Six is deliberately not a direction. A detached endpoint has no
    // selected inventory, and callers must not treat it as a down-facing one.
    Some((def, state.inventory.unwrap_or(6)))
}

// The released TileCable saves the selected BlockState under facadeData.facade.
// This first ordinary dry route admits only its exact vanilla Stone default.
// Unrecognized saved shapes are left alone, never reinterpreted or discarded.
fn facade_data(data: &Compound) -> Option<bool> {
    let Some(value) = data.get("facadeData") else {
        return Some(false);
    };
    let Value::Compound(outer) = value else {
        return None;
    };
    let Some(Value::Compound(inner)) = outer.get("facade") else {
        return None;
    };
    if outer.len() != 1 {
        return None;
    }
    if inner.is_empty() {
        Some(false)
    } else if inner.len() == 1 && inner.get("Name") == Some(&Value::String(STONE_FACADE.into())) {
        Some(true)
    } else {
        None
    }
}

fn facade_value(stone: bool) -> Value {
    let inner = if stone {
        Compound::from([("Name".into(), Value::String(STONE_FACADE.into()))])
    } else {
        Compound::new()
    };
    Value::Compound(Compound::from([("facade".into(), Value::Compound(inner))]))
}

fn plain_stone(stack: &[u8]) -> bool {
    crate::stack::Stack::parse(stack).is_some_and(|held| {
        held.id == STONE_FACADE
            && held.count <= 64
            && held.key.len() == 2
            && matches!(held.key.get("components"), Some(Value::Compound(patch)) if patch.is_empty())
    })
}

/// Released Survival crouch-left-click gesture. The server supplies its live
/// main-hand image and has already admitted the native block attack. There is
/// no player debit, no synthetic placement and no client-selected state payload.
pub(crate) fn facade_attack(ctx: &BlockAttackStart<'_>) -> bool {
    let Some(api) = crate::RUNTIME.get() else {
        return false;
    };
    if !ctx.sneaking
        || !crate::settings::facades_enabled()
        || api
            .content
            .require_extension(content::WorldExtension::ContentEntityReplacement)
            .is_err()
        || moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.game_mode(ctx.player))
            != Some(0)
    {
        return false;
    }
    let Some((def, previous)) = decode(api.content, ctx.state) else {
        return false;
    };
    if def.id != ID || previous.wet {
        return false;
    }
    let desired = if ctx.stack_nbt.is_empty() {
        if !previous.facade {
            return false;
        }
        false
    } else if plain_stone(ctx.stack_nbt) && crate::settings::allows_stone_facade() {
        true
    } else {
        return false;
    };

    // Once the narrow gesture is recognized, do not start a destructive dig
    // on a stale/corrupt cell. State and the full saved entity change together.
    let Some(snapshot) = ctx
        .world
        .entity_snapshot(ctx.position)
        .filter(|snapshot| snapshot.state == ctx.state)
    else {
        return true;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return true;
    };
    if data.get("id") != Some(&Value::String(ID.into()))
        || facade_data(&data) != Some(previous.facade)
        || desired == previous.facade
    {
        return true;
    }
    let Some(destination) = (CableState {
        facade: desired,
        ..previous
    })
    .state(api.content, ID) else {
        return true;
    };
    data.insert("facadeData".into(), facade_value(desired));
    if let Ok(replacement) = fastnbt::to_bytes(&data) {
        let _ = ctx.world.compare_replace_entity(
            ctx.position,
            &snapshot,
            destination,
            Some(&replacement),
        );
    }
    true
}

pub fn register_breaks(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let output = block_output::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    output.on_player_break(registry, |event| {
        if !event.allowed {
            return BreakDecision::Pass;
        }
        let block = crate::RUNTIME
            .get()
            .and_then(|api| blocks::kind(api.content, event.state))
            .map(|(def, _)| def.id);
        if matches!(
            block,
            Some(crate::cradle::ID | crate::receiver::ID | crate::drawer_carry::ID)
        ) && moddedmc_api::mobs::require()
            .ok()
            .and_then(|mobs| mobs.game_mode(event.player))
            == Some(1)
        {
            return BreakDecision::Pass;
        }
        if block == Some(crate::drawer_carry::ID) {
            return crate::drawer_carry::silk_break(&event);
        }
        let silk = block == Some(crate::receiver::ID) && crate::receiver::silk_touch(event.player);
        break_loaded_cable(event.world, event.position, event.state, silk, |id| {
            if event.drop_block {
                Some(vec![crate::indicator(id)?])
            } else {
                Some(Vec::new())
            }
        })
    })?;
    output.on_non_player_break(registry, |event| {
        if !event.drop_items
            || crate::RUNTIME.get().is_some_and(|api| {
                blocks::kind(api.content, event.state)
                    .is_some_and(|(def, _)| def.id == crate::receiver::ID)
            })
        {
            return BreakDecision::Pass;
        }
        break_loaded_cable(event.world, event.position, event.state, false, |_| {
            event.drops_at(event.position, event.state)
        })
    })
}

/// Mirror TileCable.preRemoveSideEffects. Commit the original cell and all its
/// real contents together, including a stack between two processing decisions.
fn break_loaded_cable(
    world: World<'_>,
    position: Pos,
    state: u32,
    silk: bool,
    drops: impl FnOnce(&str) -> Option<Vec<Vec<u8>>>,
) -> BreakDecision {
    let Some(api) = crate::RUNTIME.get() else {
        return BreakDecision::Pass;
    };
    let Some((def, _)) = blocks::kind(api.content, state) else {
        return BreakDecision::Pass;
    };
    let wet = if matches!(def.id, crate::cradle::ID | crate::receiver::ID) {
        false
    } else if let Some((_, cable)) = decode(api.content, state) {
        cable.wet
    } else {
        return BreakDecision::Pass;
    };
    let Some(snapshot) = world.entity_snapshot(position).filter(|s| s.state == state) else {
        return BreakDecision::Denied;
    };
    let contents = match def.id {
        crate::cradle::ID => crate::cradle::contents(&snapshot.nbt),
        crate::receiver::ID => {
            crate::receiver::upgrade(&snapshot.nbt).map(|item| item.into_iter().collect())
        }
        _ => crate::filter::Filter::contents(def.id, &snapshot.nbt),
    };
    let Some(mut contents) = contents else {
        return BreakDecision::Denied;
    };
    if silk
        && let Some(master) = crate::receiver::master(&snapshot.nbt)
        && moddedmc_api::content::loaded_worlds::require()
            .is_ok_and(|worlds| worlds.with_world(&master.dimension, |_| ()).is_some())
    {
        let Some(drop) = crate::receiver::stamped_drop(&master) else {
            return BreakDecision::Denied;
        };
        contents.push(drop);
    } else {
        if contents.is_empty() {
            return BreakDecision::Pass;
        }
        let Some(block_drops) = drops(def.id) else {
            return BreakDecision::Denied;
        };
        contents.extend(block_drops);
    }
    let Some(replacement_state) = api.content.state(if wet {
        "minecraft:water[level=0]"
    } else {
        "minecraft:air"
    }) else {
        return BreakDecision::Denied;
    };
    let cell = CellEdit {
        position,
        state,
        incarnation: snapshot.incarnation,
        expected: Some(&snapshot.nbt),
        replacement_state,
        replacement: None,
    };
    let stacks = contents.iter().map(Vec::as_slice).collect::<Vec<_>>();
    if block_output::require()
        .is_ok_and(|output| output.break_cells(world, &[cell], 0, &stacks, None))
    {
        BreakDecision::Committed
    } else {
        BreakDecision::Denied
    }
}

fn connections(api: Runtime, world: World<'_>, position: Pos, previous: CableState) -> CableState {
    let mut cable_mask = 0;
    let mut inventory_mask = 0;
    for face in 0..6 {
        let Some(at) = topology::neighbor(position, face) else {
            continue;
        };
        let mut state = [content::UNLOADED_STATE];
        if !world.read(&[at], &mut state) || state[0] == content::UNLOADED_STATE {
            // Unloaded neighbors are unknown, not air. Retain the persisted arm.
            cable_mask |= previous.cables & (1 << face);
            if previous.inventory == Some(face) {
                inventory_mask |= 1 << face;
            }
            continue;
        }
        if blocks::kind(api.content, state[0]).is_some() {
            cable_mask |= 1 << face;
        } else if api.containers.at(world, at, face ^ 1).is_some()
            && crate::settings::allows_target(api.content, state[0])
        {
            inventory_mask |= 1 << face;
        }
    }
    CableState {
        cables: cable_mask,
        inventory: previous
            .inventory
            .filter(|face| inventory_mask & (1 << face) != 0)
            .or_else(|| (0..6).find(|face| inventory_mask & (1 << face) != 0)),
        wet: previous.wet,
        facade: previous.facade,
    }
}

pub(crate) fn place(ctx: Placement<'_>) -> Option<u32> {
    let api = *crate::RUNTIME.get()?;
    let (def, _) = decode(api.content, ctx.state)?;
    let state = CableState {
        wet: ctx.world.fluid_id(ctx.position).as_deref() == Some("minecraft:water"),
        ..CableState::default()
    };
    connections(api, ctx.world, ctx.position, state).state(api.content, def.id)
}

pub fn neighbor_shape(query: NeighborShape<'_>) -> Option<u32> {
    let api = *crate::RUNTIME.get()?;
    let (def, previous) = decode(api.content, query.state)?;
    let next = connections(api, query.world, query.position, previous);
    (next != previous)
        .then(|| next.state(api.content, def.id))
        .flatten()
}

/// Chunk loading and command placement can bypass player placement. Refresh each
/// affected cable once, preserving its water and selected inventory arm.
pub fn refresh(api: Runtime, world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() {
        return;
    }
    let mut positions = std::collections::HashSet::new();
    for event in events {
        if event.reason == content::UNLOADED {
            continue;
        }
        positions.insert(event.position);
        for face in 0..6 {
            positions.extend(topology::neighbor(event.position, face));
        }
    }
    for position in positions {
        let mut raw = [content::UNLOADED_STATE];
        if !world.read(&[position], &mut raw) {
            continue;
        }
        let Some((def, previous)) = decode(api.content, raw[0]) else {
            continue;
        };
        let next = connections(api, world, position, previous);
        if next != previous
            && let Some(state) = next.state(api.content, def.id)
        {
            world.write(&[BlockUpdate {
                position,
                state,
                flags: content::UPDATE_ALL,
            }]);
        }
    }
}

#[cfg(test)]
mod facade_tests {
    use super::*;

    #[test]
    fn ordinary_facade_preserves_all_old_raw_state_maps() {
        let old: Vec<_> = CableState::all().collect();
        let ordinary: Vec<_> = CableState::all_for(ID).collect();
        assert_eq!(old.len(), 512);
        assert_eq!(ordinary.len(), 768);
        assert_eq!(&ordinary[..old.len()], &old[..]);
        assert!(old.iter().all(|state| !state.properties().contains("has_facade")));
        for state in &ordinary[old.len()..] {
            assert!(!state.wet && state.facade);
            assert_eq!(
                state.properties(),
                format!(
                    "{},has_facade=true",
                    CableState {
                        facade: false,
                        ..*state
                    }
                    .properties()
                )
            );
        }
        assert_eq!(
            CableState::all_for("storagenetwork:storage_kabel").collect::<Vec<_>>(),
            old
        );
    }

    #[test]
    fn facade_data_is_exact_and_plain_stone_never_reinterprets_components() {
        let mut data = Compound::new();
        assert_eq!(facade_data(&data), Some(false));
        data.insert("facadeData".into(), facade_value(true));
        assert_eq!(facade_data(&data), Some(true));
        data.insert("facadeData".into(), facade_value(false));
        assert_eq!(facade_data(&data), Some(false));
        data.insert("facadeData".into(), Value::Int(1));
        assert_eq!(facade_data(&data), None);

        let mut stack = Compound::from([
            ("id".into(), Value::String(STONE_FACADE.into())),
            ("count".into(), Value::Int(32)),
        ]);
        assert!(plain_stone(&fastnbt::to_bytes(&stack).unwrap()));
        stack.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("paid".into(), Value::Int(1))])),
            )])),
        );
        assert!(!plain_stone(&fastnbt::to_bytes(&stack).unwrap()));
        assert!(!plain_stone(&[]));
    }
}
