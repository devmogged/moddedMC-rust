//! Cable state and collision from 1.13.2 BlockCable/ShapeBuilder.
//! All seven cable blocks share the connection geometry, but keep distinct
//! inventory roles and models.

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::{self, BreakDecision, CellEdit},
    content::{
        self, Block, BlockMaterial, CollisionBox, Content, ContentEvent, NeighborShape, Placement,
        ShapeBox, State, World,
    },
    interaction::BlockAttackStart,
};
use fastnbt::Value;
use std::{collections::HashMap, sync::OnceLock};

use crate::{Runtime, blocks, topology};

pub const ID: &str = "storagenetwork:kabel";
const FACADE_DATA: &str = "facadeData";
type Compound = HashMap<String, Value>;

/// These two canonical full vanilla blocks have one placement state each.
/// Other block properties, wet facades and endpoint variants are not admitted.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Facade {
    Stone,
    OakPlanks,
}

impl Facade {
    const ALL: [Self; 2] = [Self::Stone, Self::OakPlanks];

    fn from_item(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|facade| facade.item() == id)
    }

    fn item(self) -> &'static str {
        match self {
            Self::Stone => "minecraft:stone",
            Self::OakPlanks => "minecraft:oak_planks",
        }
    }

    fn selector(self) -> &'static str {
        match self {
            Self::Stone => "stone",
            Self::OakPlanks => "oak_planks",
        }
    }

    fn model(self) -> &'static str {
        match self {
            Self::Stone => "minecraft:block/stone",
            Self::OakPlanks => "minecraft:block/oak_planks",
        }
    }

    fn canonical(self, content: Content) -> bool {
        content.state(self.item()).is_some_and(|state| {
            content.describe_state(state).as_deref() == Some(self.item())
                && content.block_item(state).as_deref() == Some(self.item())
        })
    }
}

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
    facade: Option<Facade>,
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
                        facade: None,
                    })
                })
        })
    }

    /// Keep every historical selector and its original ordering intact.
    /// Append new dry base-cable variants only, never reinterpret old saves.
    fn all_for(id: &str) -> impl Iterator<Item = Self> {
        let facades = (id == ID).then_some(Facade::ALL);
        Self::all().chain(facades.into_iter().flatten().flat_map(|facade| {
            Self::all()
                .filter(|state| !state.wet)
                .map(move |state| Self { facade: Some(facade), ..state })
        }))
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
        if let Some(facade) = self.facade {
            parts.push("has_facade=true".to_owned());
            parts.push(format!("facade={}", facade.selector()));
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
            (
                state,
                state.properties(),
                format!("minecraft:iron_chain[axis=y,waterlogged={}]", state.wet),
                state.facade.map_or_else(
                    || format!("storagenetwork:block/native_{model_kind}_{}", state.arms()),
                    |facade| facade.model().to_owned(),
                ),
                shape(state.arms()),
            )
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(_, properties, physical, model, shape)| State {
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
    // The facade is selected on the original cable, not a replacement item.
    // Give its actual full-cube appearance the matching selection outline.
    // The locked FLib collision behavior is unqualified; retain native cable
    // movement geometry rather than silently introducing a collision wall.
    let outline = [CollisionBox { min: [0.; 3], max: [1.; 3] }];
    for (state, properties, _, _, shape) in &rows {
        if state.facade.is_none() {
            continue;
        }
        let collision: Vec<_> = shape.iter().map(|bounds| CollisionBox {
            min: bounds.min.map(|coord| f64::from(coord) / 16.),
            max: bounds.max.map(|coord| f64::from(coord) / 16.),
        }).collect();
        content.set_state_shapes(
            registry,
            &format!("{}[{properties}]", def.id),
            &collision,
            &outline,
            None,
        )?;
    }
    content.set_block_material(
        registry,
        def.id,
        &BlockMaterial {
            template: "minecraft:iron_chain",
            hardness: Some(0.2),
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

/// The released facade data is a saved block-state Name. Reject malformed or
/// unsupported selections without deleting them or rebuilding a different cable.
fn read_facade(root: &Compound) -> Option<Option<Facade>> {
    match root.get(FACADE_DATA) {
        None => Some(None),
        Some(Value::Compound(data)) if data.len() == 1 => {
            let Value::Compound(state) = data.get("facade")? else {
                return None;
            };
            let Value::String(name) = state.get("Name")? else {
                return None;
            };
            if state.len() != 1 {
                return None;
            }
            Facade::from_item(name).map(Some)
        }
        Some(_) => None,
    }
}

fn set_facade(root: &mut Compound, facade: Option<Facade>) {
    if let Some(facade) = facade {
        root.insert(
            FACADE_DATA.into(),
            Value::Compound(Compound::from([(
                "facade".into(),
                Value::Compound(Compound::from([("Name".into(), Value::String(facade.item().into()))])),
            )])),
        );
    } else {
        root.remove(FACADE_DATA);
    }
}

fn held_current(ctx: &BlockAttackStart<'_>, sample: Option<Facade>) -> bool {
    let Some(slot) = ctx.player.player_selected_slot().filter(|&slot| slot < 9) else {
        return false;
    };
    let item = ctx.player.player_inventory_item(slot);
    let stack = ctx.player.player_inventory_stack(slot);
    let same = match sample {
        Some(facade) => item.as_deref() == Some(facade.item())
            && stack.as_deref() == Some(ctx.stack_nbt),
        None => ctx.stack_nbt.is_empty() && item.is_none() && stack.is_none(),
    };
    same && ctx.player.player_selected_slot() == Some(slot)
}

/// The server's real crouched attack-start callback owns this cosmetic sample.
/// No client-supplied state selector, item consumption or native block swap.
pub(crate) fn attack(ctx: &BlockAttackStart<'_>) -> bool {
    use crate::settings::FacadePolicy;
    let Some(api) = crate::RUNTIME.get().copied() else {
        return false;
    };
    if !ctx.sneaking
        || !ctx.player.may_build()
        || moddedmc_api::mobs::require().ok().and_then(|mobs| mobs.game_mode(ctx.player)) != Some(0)
    {
        return false;
    }
    let Some((def, previous)) = decode(api.content, ctx.state) else {
        return false;
    };
    let policy = crate::settings::active().facades;
    if def.id != ID || previous.wet || policy == FacadePolicy::Disabled {
        return false;
    }
    let sample = if ctx.stack_nbt.is_empty() {
        if previous.facade.is_none() {
            return false;
        }
        None
    } else {
        if policy != FacadePolicy::Samples {
            return false;
        }
        let Some(facade) = crate::stack::Stack::parse(ctx.stack_nbt)
            .and_then(|stack| Facade::from_item(&stack.id))
            .filter(|facade| facade.canonical(api.content))
        else {
            return false;
        };
        Some(facade)
    };
    // A recognized cosmetic attack must not fall through into an ordinary
    // cable break even if the exact hand or cell changed before publication.
    if !held_current(ctx, sample) {
        return true;
    }
    let _ = apply_facade(api, ctx, previous, sample);
    true
}

fn apply_facade(
    api: Runtime,
    ctx: &BlockAttackStart<'_>,
    previous: CableState,
    sample: Option<Facade>,
) -> Option<()> {
    let before = ctx.world.entity_snapshot(ctx.position).filter(|cell| cell.state == ctx.state)?;
    let mut root: Compound = fastnbt::from_bytes(&before.nbt).ok()?;
    if read_facade(&root)? != previous.facade {
        return None;
    }
    if previous.facade == sample {
        return Some(());
    }
    let next = CableState { facade: sample, ..previous }.state(api.content, ID)?;
    set_facade(&mut root, sample);
    let replacement = fastnbt::to_bytes(&root).ok()?;
    (held_current(ctx, sample)
        && ctx.world.compare_replace_entity(ctx.position, &before, next, Some(&replacement)))
        .then_some(())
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
            // A concurrent attack can publish a different appearance. An
            // old topology refresh must never overwrite that new selector.
            world.compare_state(position, raw[0], state);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn facade_variants_append_only_dry_original_base_geometry() {
        let old: Vec<_> = CableState::all().collect();
        let states: Vec<_> = CableState::all_for(ID).collect();
        assert_eq!(old.len(), 512);
        assert_eq!(&states[..old.len()], old.as_slice());
        assert_eq!(states.len(), 1024);
        assert_eq!(CableState::all_for("storagenetwork:storage_kabel").count(), old.len());
        for state in states.iter().skip(old.len()) {
            assert!(!state.wet);
            let plain = CableState { facade: None, ..*state };
            assert!(old.contains(&plain));
            assert_eq!(plain.arms(), state.arms());
            assert!(state.properties().contains("has_facade=true"));
        }
        let selectors = states.iter().map(|state| state.properties())
            .collect::<std::collections::HashSet<_>>();
        assert_eq!(selectors.len(), states.len());
        assert!(old.iter().all(|state| !state.properties().contains("facade")));
    }

    #[test]
    fn exact_facade_name_roundtrip_preserves_other_saved_fields() -> Result<(), &'static str> {
        let mut root = Compound::from([("marker".into(), Value::Int(1705))]);
        let original = root.clone();
        assert_eq!(read_facade(&root), Some(None));
        for facade in Facade::ALL {
            set_facade(&mut root, Some(facade));
            assert_eq!(read_facade(&root), Some(Some(facade)));
            assert_eq!(root.get("marker"), original.get("marker"));
            let bytes = fastnbt::to_bytes(&root).map_err(|_| "serialize")?;
            let loaded: Compound = fastnbt::from_bytes(&bytes).map_err(|_| "deserialize")?;
            assert_eq!(read_facade(&loaded), Some(Some(facade)));
        }
        set_facade(&mut root, None);
        assert_eq!(root, original);
        root.insert(FACADE_DATA.into(), Value::Int(1));
        assert_eq!(read_facade(&root), None);
        let unknown = Value::Compound(Compound::from([(
            "facade".into(),
            Value::Compound(Compound::from([("Name".into(), Value::String("minecraft:oak_stairs".into()))])),
        )]));
        root.insert(FACADE_DATA.into(), unknown);
        assert_eq!(read_facade(&root), None);
        Ok(())
    }
}
