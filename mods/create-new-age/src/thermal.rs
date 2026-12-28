//! Default-rate heat transport and thermal machines from the published 1.2.0 release.
use crate::machines::{FACES, face_axis, look_face, orientation, preferred, relative};
use crate::release_layouts::{FUEL_ITEM_TAG, FUEL_OUTPUT, FUEL_SAVED_CONTENTS_FIXED, FUEL_SLOTS};
use crate::release_models::Blaze;
use crate::stirling_visual::Flywheel;
use crate::thermal_model::{self, PumpState};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::CollisionBox,
    block_light::{self, BlockLight},
    block_physics::{self, BlockPhysics},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Place, Placement,
        ShapeBox, State, World, WorldExtension,
    },
    interaction::{self, Interaction, InteractionExtension, PlayerDestroyed},
    item_input::{self, ItemInput, Offer, Take},
    multi_entity_cas::{self, MultiEntityCas, Participant},
    services::create_heat::{self, BoilerHeatSources, Heat, HeatSources},
    services::create_kinetics::{self, Drive, Kinetics},
    services::create_wrench::{self, Wrench},
    stacks::{self, ItemStacks},
    tags::{self, Tags},
};
use rand::Rng;
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const ROD: &str = "create_new_age:reactor_rod";
const VENT: &str = "create_new_age:reactor_heat_vent";
const FUEL: &str = "create_new_age:reactor_fuel_acceptor";
const CORIUM: &str = "create_new_age:corium";
const SOLID_CORIUM: &str = "create_new_age:solid_corium";
// The release binary uses 345600; the public source branch reduced it.
const MAX_FUEL: i32 = 345600;
static AUTOMATION: OnceLock<ItemInput> = OnceLock::new();
static FUEL_DELIVERY: OnceLock<MultiEntityCas> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static WRENCH: OnceLock<Wrench> = OnceLock::new();
static LIGHT: OnceLock<BlockLight> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
static INTERACTION: OnceLock<Interaction> = OnceLock::new();
const PIPE: &str = crate::release_machine_owners::HEAT_PIPE[0];
const HEATER: &str = "create_new_age:heater";
const STIRLING: &str = "create_new_age:stirling_engine";
const PUMP: &str = "create_new_age:heat_pump";
const BASIC_SOLAR: &str = crate::release_machine_owners::BASIC_SOLAR_HEATING_PLATE[0];
const ADVANCED_SOLAR: &str = "create_new_age:advanced_solar_heating_plate";
const AXES: [&str; 3] = ["x", "y", "z"];
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static HEAT_SOURCES: OnceLock<HeatSources> = OnceLock::new();
static BOILER_HEAT: OnceLock<BoilerHeatSources> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
type Tag = HashMap<String, Value>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Pipe(u8),
    Heater(Blaze),
    Stirling(u8),
    Rod(u8, bool),
    Vent(u8),
    Fuel(u8),
    Pump(PumpState),
    Solar(bool),
}

impl Kind {
    fn selector(self) -> String {
        match self {
            Self::Pipe(mask) => {
                let properties = FACES
                    .iter()
                    .enumerate()
                    .map(|(i, f)| format!("{f}={}", mask & (1 << i) != 0))
                    .collect::<Vec<_>>()
                    .join(",");
                format!("{PIPE}[{properties}]")
            }
            Self::Heater(level) => format!("{HEATER}[{}]", level.property()),
            Self::Stirling(axis) => format!("{STIRLING}[axis={}]", AXES[usize::from(axis)]),
            Self::Rod(axis, lit) => format!("{ROD}[axis={},lit={lit}]", AXES[usize::from(axis)]),
            Self::Vent(face) => format!("{VENT}[facing={}]", FACES[usize::from(face)]),
            Self::Fuel(face) => format!("{FUEL}[facing={}]", FACES[usize::from(face)]),
            Self::Pump(pump) => pump.selector(),
            Self::Solar(advanced) => if advanced {
                ADVANCED_SOLAR
            } else {
                BASIC_SOLAR
            }
            .into(),
        }
    }
    // Source uses the direction from the accessing block to this block.
    fn connects(self, from: u8) -> bool {
        if from >= 6 {
            return false;
        }
        match self {
            Self::Pipe(_) => true,
            Self::Heater(_) => from != 0,
            Self::Stirling(_) => from == 1,
            Self::Rod(_, _) => true,
            Self::Vent(face) => from != face,
            Self::Fuel(_) => false,
            Self::Pump(pump) => pump.connects(from),
            Self::Solar(_) => thermal_model::solar_accepts(from),
        }
    }
    // HeatBlockEntity.canAdd defaults to canConnect for these registered kinds.
    fn accepts(self, from: u8) -> bool {
        match self {
            Self::Pump(pump) => pump.accepts(from),
            _ => self.connects(from),
        }
    }
    fn phased(self) -> bool {
        matches!(self, Self::Pipe(_) | Self::Pump(_) | Self::Solar(_))
    }
    fn max_heat(self) -> f32 {
        if matches!(self, Self::Rod(_, _)) {
            26000.
        } else {
            10000.
        }
    }
    fn drive(self, rpm: f32) -> Option<Drive> {
        let Self::Stirling(axis) = self else {
            return None;
        };
        let (axis, mask) = crate::release_stress::STIRLING_ENGINE_SHAFT[usize::from(axis)];
        Some(Drive::generator(
            axis,
            mask,
            rpm,
            crate::release_stress::STIRLING_ENGINE_CAPACITY,
        ))
    }
    fn same_type(self, other: Self) -> bool {
        std::mem::discriminant(&self) == std::mem::discriminant(&other)
    }
    fn same_loaded_kind(self, other: Self) -> bool {
        if matches!(self, Self::Stirling(_)) {
            self == other
        } else {
            self.same_type(other)
        }
    }
}
fn kinds() -> impl Iterator<Item = Kind> {
    (0..64)
        .map(Kind::Pipe)
        .chain(Blaze::ALL.into_iter().map(Kind::Heater))
        .chain((0..3).map(Kind::Stirling))
        .chain(
            [1, 0, 2]
                .into_iter()
                .flat_map(|axis| [false, true].map(move |lit| Kind::Rod(axis, lit))),
        )
        .chain([2, 3, 4, 5, 1, 0].into_iter().map(Kind::Vent))
        .chain([2, 3, 4, 5, 1, 0].into_iter().map(Kind::Fuel))
        .chain((0..384).filter_map(PumpState::from_index).map(Kind::Pump))
        .chain([false, true].map(Kind::Solar))
}
fn kind(content: Content, state: u32) -> Option<Kind> {
    static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            kinds()
                .filter_map(|k| content.state(&k.selector()).map(|s| (s, k)))
                .collect()
        })
        .get(&state)
        .copied()
}
pub fn is_block(content: Content, state: u32) -> bool {
    kind(content, state).is_some()
}

pub fn is_wrenchable(content: Content, state: u32) -> bool {
    matches!(
        kind(content, state),
        Some(
            Kind::Pipe(_)
                | Kind::Heater(_)
                | Kind::Stirling(_)
                | Kind::Pump(_)
                | Kind::Solar(_)
                | Kind::Rod(_, _)
                | Kind::Vent(_)
                | Kind::Fuel(_)
        )
    ) || [
        "create_new_age:reactor_casing",
        "create_new_age:reactor_glass",
    ]
    .into_iter()
    .any(|id| content.state(id) == Some(state))
}

/// Normal wrench use. The released Stirling override toggles X/Z regardless
/// of the clicked side; the pump uses IWrenchable's default directional turn.
/// Preserve the heat entity's NBT across the state change.
pub fn wrench(content: Content, world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    let mut states = [content::UNLOADED_STATE];
    world.read(&[pos], &mut states);
    if [
        "create_new_age:reactor_casing",
        "create_new_age:reactor_glass",
    ]
    .into_iter()
    .any(|id| content.state(id) == Some(states[0]))
    {
        return Some(false);
    }
    let me = Saved::get(content, world, pos)?;
    let next = match me.kind {
        Kind::Pump(pump) => Kind::Pump(pump.wrenched(face)?),
        Kind::Stirling(axis) => Kind::Stirling(if axis == 0 { 2 } else { 0 }),
        Kind::Rod(axis, lit) => Kind::Rod(thermal_model::wrench_axis(axis, face)?, lit),
        Kind::Vent(facing) => Kind::Vent(thermal_model::wrench_facing(facing, face)?),
        Kind::Fuel(facing) => Kind::Fuel(thermal_model::wrench_facing(facing, face)?),
        Kind::Pipe(_) | Kind::Heater(_) | Kind::Solar(_) => return Some(false),
    };
    let state = content.state(&next.selector())?;
    if world.can_survive(pos, state) != Some(true) {
        return None;
    }
    if next == me.kind {
        return Some(false);
    }
    world
        .compare_replace_entity(pos, &me.snapshot, state, Some(&me.snapshot.nbt))
        .then_some(true)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    crate::stirling_visual::require()?;
    let _ = KINETICS.set(create_kinetics::require()?);
    let _ = HEAT_SOURCES.set(create_heat::require()?);
    let _ = BOILER_HEAT.set(create_heat::require_boiler_heat()?);
    let _ = LIGHT.set(block_light::require()?);
    let _ = PHYSICS.set(block_physics::require()?);
    let _ = TAGS.set(tags::require()?);
    let automation = item_input::require()?;
    automation.require_output()?;
    let _ = AUTOMATION.set(automation);
    let _ = STACKS.set(stacks::require()?);
    let _ = FUEL_DELIVERY.set(multi_entity_cas::require()?);
    let content = content::require()?;
    content.require_state_shapes()?;
    content.require_random_tick()?;
    content.require_extension(WorldExtension::SkyLight)?;
    content.require_extension(WorldExtension::BlastResistance)?;
    content.require_extension(WorldExtension::TntExplosion)?;
    content.require_extension(WorldExtension::FallingBlock)?;
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::PlayerDestroyed)?;
    let _ = INTERACTION.set(interaction);
    let _ = CONTENT.set(content);
    moddedmc_api::entities::require()?;
    let _ = WRENCH.set(create_wrench::require()?);
    Ok(())
}

// The released rod refuses sneaking wrench pickup while active. Check the
// live state, not the fuel counter, and fail closed for unloaded/replaced rods.
fn rod_pickup(world: World<'_>, _: moddedmc_api::entities::Entity<'_>, pos: Pos, _: bool) -> bool {
    let Some(&content) = CONTENT.get() else {
        return false;
    };
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state) && matches!(kind(content, state[0]), Some(Kind::Rod(_, false)))
}
pub(crate) fn pipe_shape(mask: u8) -> Vec<ShapeBox> {
    let mut shapes = vec![ShapeBox {
        min: [4, 4, 4],
        max: [12, 12, 12],
    }];
    for (i, (min, max)) in [
        ([4, 0, 4], [12, 4, 12]),
        ([4, 12, 4], [12, 16, 12]),
        ([4, 4, 0], [12, 12, 4]),
        ([4, 4, 12], [12, 12, 16]),
        ([0, 4, 4], [4, 12, 12]),
        ([12, 4, 4], [16, 12, 12]),
    ]
    .into_iter()
    .enumerate()
    {
        if mask & (1 << i) != 0 {
            shapes.push(ShapeBox { min, max });
        }
    }
    shapes
}
/// ReactorRodBlock.getShape, identical active and inactive cross-sections.
fn rod_shape(axis: u8) -> CollisionBox {
    let (mut min, mut max) = ([4.5 / 16.; 3], [11.5 / 16.; 3]);
    min[usize::from(axis)] = 0.;
    max[usize::from(axis)] = 1.;
    CollisionBox { min, max }
}

pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    let light = LIGHT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let full = [ShapeBox {
        min: [0, 0, 0],
        max: [16, 16, 16],
    }];
    for (id, name, group, hardness) in [
        (PIPE, "Heat Pipe", 0, 1.6),
        (HEATER, "Heater", 1, 2.),
        (STIRLING, "Stirling Engine", 2, 2.),
        (ROD, "Reactor Rod", 3, 6.),
        (VENT, "Reactor Heat Vent", 4, 6.),
        (FUEL, "Reactor Fuel Acceptor", 5, 6.),
        (PUMP, "Heat Pump", 6, 1.6),
        (BASIC_SOLAR, "Basic Solar Heating Plate", 7, 4.),
        (ADVANCED_SOLAR, "Advanced Solar Heating Plate", 8, 4.),
    ] {
        let variants: Vec<_> = kinds()
            .filter(|k| match group {
                0 => matches!(k, Kind::Pipe(_)),
                1 => matches!(k, Kind::Heater(_)),
                2 => matches!(k, Kind::Stirling(_)),
                3 => matches!(k, Kind::Rod(_, _)),
                4 => matches!(k, Kind::Vent(_)),
                5 => matches!(k, Kind::Fuel(_)),
                6 => matches!(k, Kind::Pump(_)),
                7 => matches!(k, Kind::Solar(false)),
                _ => matches!(k, Kind::Solar(true)),
            })
            .collect();
        let props: Vec<_> = variants
            .iter()
            .map(|k| {
                k.selector()
                    .split_once('[')
                    .map_or("", |(_, p)| p.trim_end_matches(']'))
                    .to_owned()
            })
            .collect();
        let models: Vec<_> = variants
            .iter()
            .zip(&props)
            .map(|(k, properties)| {
                Some(match k {
                    Kind::Pipe(_) => crate::release_models::local_multipart_model(PIPE)?.into(),
                    Kind::Heater(_) => crate::release_models::model(HEATER, properties)?.into(),
                    Kind::Stirling(_) => "create_new_age:block/stirling_engine".into(),
                    Kind::Rod(_, lit) => format!(
                        "create_new_age:block/reactor_rod_{}",
                        if *lit { "on" } else { "off" }
                    ),
                    Kind::Vent(_) => "create_new_age:block/reactor_heat_vent".into(),
                    Kind::Fuel(_) => "create_new_age:block/reactor_fuel_acceptor".into(),
                    Kind::Pump(pump) => pump.model(),
                    Kind::Solar(advanced) => format!(
                        "create_new_age:block/{}_solar_heating_plate",
                        if *advanced { "advanced" } else { "basic" }
                    ),
                })
            })
            .collect::<Option<_>>()
            .ok_or(RegistrationError::InvalidDefinition)?;
        let physical: Vec<_> = variants
            .iter()
            .map(|k| match k {
                // The released heater is nonreplaceable and nonoccluding.
                Kind::Heater(_) => "minecraft:glass".into(),
                // A vanilla light block is replaceable; a reactor rod is not.
                Kind::Rod(axis, _) => format!(
                    "minecraft:iron_chain[axis={},waterlogged=false]",
                    AXES[usize::from(*axis)]
                ),
                _ => "minecraft:iron_block".into(),
            })
            .collect();
        let shapes: Vec<_> = variants
            .iter()
            .map(|k| match k {
                Kind::Pipe(m) => pipe_shape(*m),
                Kind::Heater(_) | Kind::Vent(_) | Kind::Fuel(_) => full.to_vec(),
                Kind::Rod(axis, _) => {
                    let (mut min, mut max) = ([4, 4, 4], [12, 12, 12]);
                    min[usize::from(*axis)] = 0;
                    max[usize::from(*axis)] = 16;
                    vec![ShapeBox { min, max }]
                }
                Kind::Stirling(0) => vec![ShapeBox {
                    min: [0, 0, 2],
                    max: [16, 14, 14],
                }],
                Kind::Stirling(_) => vec![ShapeBox {
                    min: [2, 0, 0],
                    max: [14, 14, 16],
                }],
                Kind::Pump(pump) => pump.shape(),
                Kind::Solar(_) => full.to_vec(),
            })
            .collect();
        let states: Vec<_> = variants
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let (x, y) = match k {
                    Kind::Stirling(0) => (0, 90),
                    Kind::Stirling(1) => (90, 0),
                    Kind::Rod(0, _) => (90, 90),
                    Kind::Rod(2, _) => (90, 180),
                    Kind::Vent(face) | Kind::Fuel(face) => {
                        [(180, 0), (0, 0), (90, 0), (90, 180), (90, 270), (90, 90)]
                            [usize::from(*face)]
                    }
                    _ => (0, 0),
                };
                State {
                    properties: &props[i],
                    physical: &physical[i],
                    model: &models[i],
                    rotating_model: if matches!(k, Kind::Stirling(_)) {
                        "create:block/shaft"
                    } else {
                        ""
                    },
                    x,
                    y,
                    orientation: match k {
                        Kind::Stirling(axis) => orientation(*axis),
                        _ => [0., 0., 0., 1.],
                    },
                    shape: &shapes[i],
                }
            })
            .collect();
        let item_model = format!("create_new_age:item/{}", id.split_once(':').unwrap().1);
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: id,
                item_model: &item_model,
                states: &states,
            },
            Some(placement),
        )?;
        for variant in &variants {
            if let Kind::Heater(level) = variant {
                light.set_emission(registry, &variant.selector(), *level as u8)?;
            }
            if let Kind::Rod(axis, lit) = variant {
                let exact = [rod_shape(*axis)];
                let selector = variant.selector();
                content.set_state_shapes(registry, &selector, &exact, &exact, None)?;
                light.set_emission(registry, &selector, if *lit { 12 } else { 0 })?;
            }
        }
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: Some(hardness),
                map_color: None,
            },
        )?;
    }
    let heat_sources = HEAT_SOURCES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let boiler_heat = BOILER_HEAT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    for level in Blaze::ALL {
        let ordinal = level as u8;
        let heat = Heat::from_raw(ordinal).ok_or(RegistrationError::InvalidDefinition)?;
        let selector = Kind::Heater(level).selector();
        if !heat_sources.declare_state(&selector, heat)
            || !boiler_heat.declare_state(&selector, i32::from(ordinal) - 1)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for (id, name, hardness) in [(CORIUM, "Corium", 70.), (SOLID_CORIUM, "Solid Corium", 50.)] {
        let name_id = id.split_once(':').unwrap().1;
        let model = format!("create_new_age:block/{name_id}");
        let item_model = format!("create_new_age:item/{name_id}");
        content.add_block(
            registry,
            &Block {
                id,
                display_name: name,
                entity: "",
                item_model: &item_model,
                states: &[State {
                    properties: "",
                    physical: "minecraft:iron_block",
                    model: &model,
                    rotating_model: "",
                    x: 0,
                    y: 0,
                    orientation: [0., 0., 0., 1.],
                    shape: &[],
                }],
            },
            None,
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: None,
                map_color: None,
            },
        )?;
        // The released Registrate properties use strength(value), which
        // sets both destroy time and resistance, and require a correct tool.
        physics.set(registry, id, hardness, hardness, true, "minecraft:stone")?;
    }
    content.on_random_tick(registry, &[CORIUM, SOLID_CORIUM], corium_tick)?;
    INTERACTION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .on_player_destroyed(registry, rod_destroyed)?;
    if !WRENCH
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .declare(ROD, rod_pickup)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    let automation = AUTOMATION
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    automation.register(registry, &[FUEL], offer_fuel)?;
    automation.register_output(registry, FUEL, FUEL_OUTPUT.advertised(), take_fuel)?;
    crate::release_models::register_local_multipart(content, registry)?;
    Ok(())
}
fn pipe_mask(content: Content, world: World<'_>, pos: Pos, old: u8) -> u8 {
    let positions = std::array::from_fn::<_, 6, _>(|i| relative(pos, i as u8));
    let mut states = [content::UNLOADED_STATE; 6];
    world.read(&positions, &mut states);
    states.into_iter().enumerate().fold(0, |m, (i, s)| {
        let on = if s == content::UNLOADED_STATE {
            old & (1 << i) != 0
        } else {
            kind(content, s).is_some_and(|k| k.connects(i as u8))
        };
        m | if on { 1 << i } else { 0 }
    })
}
pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    let k = match kind(content, context.state)? {
        Kind::Pipe(old) => Kind::Pipe(pipe_mask(content, context.world, context.position, old)),
        Kind::Stirling(_) => {
            let face = if context.face < 2 {
                None
            } else {
                preferred(&context, *KINETICS.get()?)
            };
            Kind::Stirling(face_axis(
                face.unwrap_or_else(|| look_face(context.yaw, 0.)),
            ))
        }
        Kind::Rod(_, _) => Kind::Rod(face_axis(context.face), false),
        Kind::Vent(_) => Kind::Vent(context.face ^ 1),
        Kind::Fuel(_) => Kind::Fuel(context.face ^ 1),
        Kind::Pump(_) => Kind::Pump(PumpState::placed(
            // Placement's face points back toward the clicked block.
            context.face ^ 1,
            context.sneak,
            pipe_mask(content, context.world, context.position, 0),
        )?),
        k => k,
    };
    content.state(&k.selector())
}
fn number(tag: &Tag, key: &str) -> f32 {
    match tag.get(key) {
        Some(Value::Float(v)) if v.is_finite() => *v,
        _ => 0.,
    }
}
fn heater_saved_heat(tag: &Tag) -> f32 {
    let heat = crate::release_saved_fields::SavedFields::read(tag).heat;
    if heat.is_finite() { heat } else { 0.0 }
}

fn overheated(heat: f32, max: f64) -> bool {
    let multiplier = crate::config::get().overheating;
    multiplier > 0. && f64::from(heat) > max * multiplier
}
fn pipe_generation(heat: f32, source: f32) -> (f32, f32) {
    pipe_generation_with_loss(heat, source, crate::config::get().pipe_loss)
}
fn pipe_generation_with_loss(heat: f32, source: f32, loss: f64) -> (f32, f32) {
    let heat = (f64::from(heat) - loss).max(0.) as f32;
    let generated = if source < 0. {
        0.
    } else {
        (1. + source * 3.) * 6.
    };
    let generated = f64::from(generated)
        .min((2. + 2_f64.powf(f64::from(source))) * 300. - f64::from(heat))
        .max(0.) as f32;
    (heat + generated, generated - loss as f32)
}
fn heater_step(heat: f32) -> (f32, Blaze) {
    for (level, amount) in [
        (Blaze::Seething, 500.),
        (Blaze::Kindled, 400.),
        (Blaze::Fading, 100.),
        (Blaze::Smouldering, 50.),
    ] {
        let amount = amount * crate::config::get().heater_heat;
        if f64::from(heat) > amount {
            return (heat - amount as f32, level);
        }
    }
    (heat, Blaze::None)
}
fn stirling_step(heat: f32) -> (f32, f32) {
    if heat > 100. {
        (heat - 100., 32.)
    } else if heat > 50. {
        (heat - 50., 16.)
    } else {
        (heat, 0.)
    }
}
fn source_heat(content: Content, world: World<'_>, pos: Pos) -> f32 {
    let mut s = [content::UNLOADED_STATE];
    world.read(&[relative(pos, 0)], &mut s);
    // The released New Age BoilerHeater returns the heat-level ordinal minus one.
    // Create's native burner instead collapses fading and kindled to one.
    if let Some(heat) = BOILER_HEAT.get().and_then(|api| api.heat_for_state(s[0])) {
        return heat as f32;
    }
    let Some(desc) = content.describe_state(s[0]) else {
        return -1.;
    };
    let id = desc.split('[').next().unwrap_or("");
    if TAGS
        .get()
        .is_some_and(|t| t.contains("block", "create:passive_boiler_heaters", id))
        && !desc.contains("lit=false")
    {
        0.
    } else {
        -1.
    }
}
struct Saved {
    pos: Pos,
    snapshot: EntitySnapshot,
    kind: Kind,
    tag: Tag,
}
impl Saved {
    fn get(content: Content, world: World<'_>, pos: Pos) -> Option<Self> {
        let snapshot = world.entity_snapshot(pos)?;
        let kind = kind(content, snapshot.state)?;
        let tag = fastnbt::from_bytes(&snapshot.nbt).ok()?;
        Some(Self {
            pos,
            snapshot,
            kind,
            tag,
        })
    }
    fn heat(&self) -> f32 {
        if matches!(self.kind, Kind::Heater(_)) {
            heater_saved_heat(&self.tag)
        } else {
            number(&self.tag, "heat")
        }
    }
    fn save(&self, world: World<'_>, tag: &Tag) -> bool {
        fastnbt::to_bytes(tag)
            .is_ok_and(|bytes| world.compare_entity(self.pos, &self.snapshot, &bytes))
    }
}
fn corium_tick(world: World<'_>, pos: Pos, state: u32) {
    let Some(&content) = CONTENT.get() else {
        return;
    };
    let molten = content.state(CORIUM) == Some(state);
    if !molten && content.state(SOLID_CORIUM) != Some(state) {
        return;
    }
    crate::radiation::pulse(content, world, pos, if molten { 20 } else { 8 });
    let mut rng = rand::rng();
    for face in 0..6 {
        let Some(peer) = Saved::get(content, world, relative(pos, face)) else {
            continue;
        };
        if matches!(peer.kind, Kind::Fuel(_)) {
            continue;
        }
        let mut tag = peer.tag.clone();
        tag.insert(
            "heat".into(),
            Value::Float(peer.heat() + crate::thermal_model::corium_heat(molten, rng.random())),
        );
        peer.save(world, &tag);
    }
    let below = relative(pos, 0);
    // Draw the resistance roll only if solidification failed, like Java.
    let solidify_roll = if molten { rng.random() } else { 0. };
    let change = thermal_model::corium_change(
        molten,
        || solidify_roll,
        || Some((world.blast_resistance(below)?, rng.random_range(2..12))),
    );
    let target = match change {
        thermal_model::CoriumChange::Solidify => Some((pos, SOLID_CORIUM)),
        thermal_model::CoriumChange::ErodeBelow => Some((below, "minecraft:air")),
        thermal_model::CoriumChange::None => None,
    };
    if let Some((position, id)) = target
        && let Some(state) = content.state(id)
    {
        world.write(&[content::BlockUpdate {
            position,
            state,
            flags: content::UPDATE_ALL,
        }]);
    }
}
fn average(values: impl Iterator<Item = f32>, heat: f32) -> f32 {
    let (sum, count) = values.fold((heat, 1), |(sum, count), v| (sum + v, count + 1));
    sum / count as f32
}
// The ABI provides incarnation-guarded single-entity writes. Apply peer
// writes synchronously and restore successful writes if a later one fails.
// This is not a durable multi-chunk transaction across a server crash.
fn transfer(content: Content, world: World<'_>, me: &Saved, heat: f32, mut tag: Tag) -> bool {
    let peers: Vec<_> = (0..6)
        .filter_map(|face| {
            let peer = Saved::get(content, world, relative(me.pos, face))?;
            let allowed = match me.kind {
                Kind::Rod(_, _) => matches!(peer.kind, Kind::Rod(_, _)) && peer.kind.accepts(face),
                Kind::Vent(_) => !matches!(peer.kind, Kind::Rod(_, _)) && peer.kind.accepts(face),
                _ => peer.kind.accepts(face) && me.kind.accepts(face ^ 1),
            };
            allowed.then_some(peer)
        })
        .collect();
    let value = average(peers.iter().map(Saved::heat), heat);
    tag.insert("heat".into(), Value::Float(value));
    let mut committed = Vec::new();
    for peer in &peers {
        if peer.heat() == value {
            continue;
        }
        let mut next = peer.tag.clone();
        next.insert("heat".into(), Value::Float(value));
        if !peer.save(world, &next) {
            rollback(content, world, &committed, value);
            return false;
        }
        committed.push(peer);
    }
    if !me.save(world, &tag) {
        rollback(content, world, &committed, value);
        return false;
    }
    true
}
fn rollback(content: Content, world: World<'_>, peers: &[&Saved], expected: f32) {
    for peer in peers.iter().rev() {
        if let Some(current) = Saved::get(content, world, peer.pos)
            .filter(|p| p.snapshot.incarnation == peer.snapshot.incarnation && p.heat() == expected)
        {
            let mut tag = current.tag.clone();
            if let Some(v) = peer.tag.get("heat") {
                tag.insert("heat".into(), v.clone());
            } else {
                tag.remove("heat");
            }
            if current.save(world, &tag) {
                continue;
            }
        }
        moddedmc_api::warn("New Age thermal rollback rejected");
    }
}
// Release 1.2.0 builds a three-slot SimpleContainer. Existing one-stack
// native and compact release saves both fill the slots in list order.
type FuelSlots = [Option<Tag>; FUEL_SLOTS];

fn fuel_slots(tag: &Tag) -> Option<FuelSlots> {
    FUEL_SAVED_CONTENTS_FIXED.read(tag, |fields| {
        (count(&fields) > 0 && item_id(&fields).is_some()).then_some(fields)
    })
}
fn count(stack: &Tag) -> i32 {
    match stack.get("count") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}
fn with_count(mut stack: Tag, n: i32) -> Tag {
    stack.insert("count".into(), Value::Int(n));
    stack
}
fn item_id(stack: &Tag) -> Option<&str> {
    match stack.get("id") {
        Some(Value::String(id)) => Some(id),
        _ => None,
    }
}
fn put_fuel_slots(tag: &mut Tag, slots: FuelSlots) {
    let _ = FUEL_SAVED_CONTENTS_FIXED.store(tag, &slots);
}

fn fuel_insert_slot(slots: &FuelSlots, one: &Tag, max: i32) -> Option<usize> {
    if max <= 0 {
        return None;
    }
    slots
        .iter()
        .position(|entry| {
            entry
                .as_ref()
                .is_some_and(|saved| count(saved) < max && with_count(saved.clone(), 1) == *one)
        })
        .or_else(|| slots.iter().position(Option::is_none))
}

fn accepted_fuel(stack: &Tag) -> bool {
    item_id(stack).is_some_and(|id| {
        TAGS.get()
            .is_some_and(|t| t.contains("item", FUEL_ITEM_TAG, id))
    })
}
fn offer_fuel(offer: Offer<'_>) -> u32 {
    let Some(&content) = CONTENT.get() else {
        return 0;
    };
    let Some(me) = Saved::get(content, offer.world, offer.position)
        .filter(|s| matches!(s.kind, Kind::Fuel(_)) && s.snapshot.state == offer.state)
    else {
        return 0;
    };
    let Ok(stack) = fastnbt::from_bytes::<Tag>(offer.stack) else {
        return 0;
    };
    if !accepted_fuel(&stack) || count(&stack) <= 0 {
        return 0;
    }
    let Some(info) = STACKS.get().and_then(|s| s.info(offer.stack)) else {
        return 0;
    };
    let max = info.max_count.min(i32::MAX as u32) as i32;
    let Some(mut slots) = fuel_slots(&me.tag) else {
        return 0;
    };
    let one = with_count(stack.clone(), 1);
    let Some(slot) = fuel_insert_slot(&slots, &one, max) else {
        return 0;
    };
    let n = slots[slot].as_ref().map_or(0, count);
    if offer.simulate {
        return 1;
    }
    let mut tag = me.tag.clone();
    slots[slot] = Some(with_count(stack, n + 1));
    put_fuel_slots(&mut tag, slots);
    u32::from(me.save(offer.world, &tag))
}
fn take_fuel(take: Take<'_>) -> Option<Vec<u8>> {
    let content = *CONTENT.get()?;
    let me = Saved::get(content, take.world, take.position)
        .filter(|s| matches!(s.kind, Kind::Fuel(_)) && s.snapshot.state == take.state)?;
    let mut slots = fuel_slots(&me.tag)?;
    let proposal = FUEL_OUTPUT.quote(take.slot, &slots, take.expected)?;
    proposal.finish(|index, rest| {
        let mut tag = me.tag.clone();
        slots[index] = rest;
        put_fuel_slots(&mut tag, slots);
        me.save(take.world, &tag).then_some(())
    })
}
fn fuel_ticks(tag: &Tag) -> i32 {
    match tag.get("fuel") {
        Some(Value::Int(n)) => *n,
        _ => 0,
    }
}
fn find_rods(content: Content, world: World<'_>, pos: Pos) -> Vec<Saved> {
    let mut rods = Vec::new();
    for direction in 0..6 {
        let mut next = pos;
        for _ in 0..crate::config::get().max_rods {
            next = relative(next, direction);
            let Some(rod) =
                Saved::get(content, world, next).filter(|s| matches!(s.kind, Kind::Rod(_, _)))
            else {
                break;
            };
            rods.push(rod);
        }
    }
    rods
}
fn consume_fuel(needed: &mut i64, count: i32, values: &[i32]) -> (i64, i32) {
    let mut added = 0_i64;
    let mut remaining = i64::from(count.max(0));
    for &value in values.iter().filter(|&&v| v > 0) {
        let value = i64::from(value);
        let consumed = remaining.min(*needed / value);
        remaining -= consumed;
        added += consumed * value;
        *needed -= consumed * value;
    }
    (added, count.max(0) - remaining as i32)
}
// A synchronous group of guarded entity writes, with exact preimage rollback.
// This guards ordinary rejected writes; chunk/player-file crash atomicity is not
// offered by this ABI and remains a separate host requirement.
fn commit_group(world: World<'_>, changes: Vec<(&Saved, Tag)>) -> bool {
    let mut committed: Vec<(&Saved, Tag)> = Vec::new();
    for (old, next) in changes {
        if old.tag == next {
            continue;
        }
        if !old.save(world, &next) {
            for (before, after) in committed.iter().rev() {
                let restored = world
                    .entity_snapshot(before.pos)
                    .filter(|s| {
                        s.incarnation == before.snapshot.incarnation
                            && fastnbt::from_bytes::<Tag>(&s.nbt).ok().as_ref() == Some(after)
                    })
                    .is_some_and(|s| world.compare_entity(before.pos, &s, &before.snapshot.nbt));
                if !restored {
                    moddedmc_api::warn("New Age reactor rollback rejected");
                }
            }
            return false;
        }
        committed.push((old, next));
    }
    true
}

fn journal_fuel_delivery(consumed: i32, participants: usize) -> bool {
    consumed > 0
        && (2..=moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS).contains(&participants)
}

#[cfg(test)]
mod fuel_delivery_tests {
    use super::*;

    #[test]
    fn one_fuel_item_funds_two_rods_with_a_bounded_commit() {
        let mut needed = 2 * i64::from(MAX_FUEL);
        let (total, consumed) = consume_fuel(&mut needed, 1, &[28_800]);
        assert_eq!((total / 2, consumed), (14_400, 1));
        assert!(journal_fuel_delivery(consumed, 3));
        assert!(!journal_fuel_delivery(0, 3));
        let max = moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS;
        assert!(journal_fuel_delivery(consumed, max));
        assert!(!journal_fuel_delivery(consumed, max + 1));
        assert!(!journal_fuel_delivery(consumed, 1));
    }

    fn marked(count: i32, marker: i32) -> Tag {
        Tag::from([
            (
                "id".into(),
                Value::String("create_new_age:nuclear_fuel".into()),
            ),
            ("count".into(), Value::Int(count)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("FuelCase".into(), Value::Int(marker))])),
                )])),
            ),
        ])
    }

    #[test]
    fn marked_stacks_use_separate_slots_and_round_trip_without_index_shift() {
        let first = marked(64, 1);
        let second = marked(1, 2);
        let third = marked(1, 3);
        let mut data = Tag::from([(
            "contents".into(),
            Value::List(vec![Value::Compound(first.clone())]),
        )]);
        let mut slots = fuel_slots(&data).unwrap();
        assert_eq!(fuel_insert_slot(&slots, &second, 64), Some(1));
        slots[1] = Some(second.clone());
        assert_eq!(fuel_insert_slot(&slots, &third, 64), Some(2));
        slots[2] = Some(third.clone());
        assert_eq!(fuel_insert_slot(&slots, &marked(1, 4), 64), None);
        assert_eq!(fuel_insert_slot(&slots, &second, 64), Some(1));
        slots[0] = None;
        put_fuel_slots(&mut data, slots);
        assert_eq!(
            fuel_slots(&data).unwrap(),
            [None, Some(second), Some(third)]
        );
    }

    #[test]
    fn all_slots_share_capacity_without_per_slot_rounding() {
        let mut remaining = 34_560;
        assert_eq!(consume_fuel(&mut remaining, 1, &[28_800]), (28_800, 1));
        assert_eq!(consume_fuel(&mut remaining, 1, &[28_800]), (0, 0));
        assert_eq!(consume_fuel(&mut remaining, 1, &[5_760]), (5_760, 1));
        assert_eq!(remaining, 0);
    }
}

fn commit_refill(world: World<'_>, changes: Vec<(&Saved, Tag)>, consumed: i32) -> bool {
    if !journal_fuel_delivery(consumed, changes.len()) {
        // The released configuration admits banks larger than the host's
        // bounded settlement. Preserve their prior semantics, and keep the
        // ordinary no-input redistribution path off the disk journal.
        return commit_group(world, changes);
    }
    let Some(settlement) = FUEL_DELIVERY.get() else {
        return false;
    };
    let Some(replacements) = changes
        .iter()
        .map(|(old, next)| {
            if old.tag == *next {
                Some(old.snapshot.nbt.clone())
            } else {
                fastnbt::to_bytes(next).ok()
            }
        })
        .collect::<Option<Vec<_>>>()
    else {
        return false;
    };
    let participants: Vec<_> = changes
        .iter()
        .zip(&replacements)
        .map(|((old, _), replacement)| Participant {
            position: old.pos,
            expected: &old.snapshot,
            replacement,
        })
        .collect();
    // A stale rod or slot fails the entire delivery. In particular, do not
    // retry through independent writes if the durable operation refused.
    settlement.compare(world, &participants)
}

fn pump_tick(content: Content, world: World<'_>, me: &Saved, pump: PumpState) {
    let face = pump.facing();
    let peer =
        Saved::get(content, world, relative(me.pos, face)).filter(|peer| peer.kind.accepts(face));
    let (heat, moved) = thermal_model::pump_transfer(
        me.heat(),
        peer.as_ref().map(|p| (p.heat(), p.kind.max_heat())),
    );
    let mut tag = me.tag.clone();
    tag.insert("heat".into(), Value::Float(heat));
    tag.insert("last".into(), Value::Float(moved));
    let mut changes = vec![(me, tag)];
    if let Some(peer) = &peer {
        let mut tag = peer.tag.clone();
        tag.insert("heat".into(), Value::Float(peer.heat() + moved));
        changes.push((peer, tag));
    }
    if commit_group(world, changes)
        && overheated(heat, 10000.)
        && let Some(updated) = Saved::get(content, world, me.pos)
        && let Some(lava) = content.state("minecraft:lava[level=0]")
    {
        world.compare_replace_entity(me.pos, &updated.snapshot, lava, None);
    }
}
fn refill(content: Content, world: World<'_>, me: &Saved) {
    let rods = find_rods(content, world, me.pos);
    if rods.is_empty() {
        return;
    }
    let existing: i64 = rods
        .iter()
        .map(|r| i64::from(fuel_ticks(&r.tag).clamp(0, MAX_FUEL)))
        .sum();
    let Some(mut slots) = fuel_slots(&me.tag) else {
        return;
    };
    let mut needed = (i64::from(MAX_FUEL) * rods.len() as i64 - existing).max(0);
    let mut added = 0;
    let mut consumed = 0_i32;
    for slot in &mut slots {
        let Some(stack) = slot.as_ref().filter(|s| accepted_fuel(s)) else {
            continue;
        };
        let Some(tags) = item_id(stack).and_then(|id| TAGS.get()?.memberships("item", id)) else {
            continue;
        };
        let values: Vec<_> = tags
            .iter()
            .filter_map(|tag| {
                tag.strip_prefix("create_new_age:nuclear/energy_")?
                    .parse::<i32>()
                    .ok()
            })
            .collect();
        let (credited, spent) = consume_fuel(&mut needed, count(stack), &values);
        added += credited;
        consumed = consumed.saturating_add(spent);
        if spent > 0 {
            let remaining = count(stack) - spent;
            *slot = (remaining > 0).then(|| with_count(stack.clone(), remaining));
        }
    }
    let target = ((existing + added) / rods.len() as i64).clamp(0, i64::from(MAX_FUEL)) as i32;
    let mut changes: Vec<_> = rods
        .iter()
        .map(|rod| {
            let mut tag = rod.tag.clone();
            tag.insert("fuel".into(), Value::Int(target));
            (rod, tag)
        })
        .collect();
    let mut tag = me.tag.clone();
    if consumed > 0 {
        put_fuel_slots(&mut tag, slots);
    }
    changes.push((me, tag));
    commit_refill(world, changes, consumed);
}
fn vent_extract(content: Content, world: World<'_>, me: &Saved) {
    let rods = find_rods(content, world, me.pos);
    let mut heat = me.heat();
    let mut extracted = 0.;
    let mut changes = Vec::new();
    for rod in &rods {
        let amount = rod.heat().min(10000. - heat);
        heat += amount;
        extracted += amount;
        let mut tag = rod.tag.clone();
        tag.insert("heat".into(), Value::Float(rod.heat() - amount));
        changes.push((rod, tag));
    }
    let mut tag = me.tag.clone();
    tag.insert("heat".into(), Value::Float(heat));
    tag.insert("extract".into(), Value::Float(extracted));
    changes.push((me, tag));
    commit_group(world, changes);
}
// Released bytecode subtracts heat loss before averaging, even without
// fuel. The newer public source branch combines loss with generation.
fn rod_loss(heat: f32) -> f32 {
    if crate::config::get().overheating > 0.
        && f64::from(heat) > 16000. * crate::config::get().overheating
    {
        (f64::from(heat) - crate::config::get().rod_loss) as f32
    } else {
        heat
    }
}
fn rod_step(fuel: i32, heat: f32) -> (i32, f32) {
    (
        fuel.saturating_sub(1).max(0),
        if fuel > 0 {
            (f64::from(heat) + crate::config::get().rod_heat) as f32
        } else {
            heat
        },
    )
}
/// The release removes the rod before dispatching a TNT blast, then places
/// corium even when explosions are disabled. A player break has already
/// removed it; overheating must first remove the exact saved incarnation.
fn meltdown(
    content: Content,
    world: World<'_>,
    pos: Pos,
    overheated: bool,
    snapshot: Option<&EntitySnapshot>,
) {
    let Some(plan) = thermal_model::rod_meltdown(true, overheated, crate::config::get()) else {
        return;
    };
    let (Some(air), Some(corium)) = (content.state("minecraft:air"), content.state(CORIUM)) else {
        return;
    };
    if let Some(snapshot) = snapshot {
        if !world.compare_replace_entity(pos, snapshot, air, None) {
            return;
        }
    } else {
        let mut state = [0];
        if !world.read(&[pos], &mut state) || state[0] != air {
            return;
        }
    }
    if let Some((power, fire)) = plan.blast {
        // The generic host bounds TNT power to 64; never silently clamp it.
        if world.tnt_explosion(
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            power,
            fire,
        ) != Some(true)
        {
            moddedmc_api::warn("new-age: reactor blast could not be dispatched");
        }
    }
    world.write(&[content::BlockUpdate {
        position: pos,
        state: corium,
        flags: content::UPDATE_ALL,
    }]);
}

fn rod_destroyed(ctx: &PlayerDestroyed<'_>) {
    if let Some(&content) = CONTENT.get()
        && matches!(kind(content, ctx.state), Some(Kind::Rod(_, true)))
    {
        meltdown(content, ctx.world, ctx.position, false, None);
    }
}

fn rod_tick(content: Content, world: World<'_>, mut me: Saved, loaded: &mut Loaded) {
    let Kind::Rod(axis, lit) = me.kind else {
        return;
    };
    let mut heat = rod_loss(me.heat());
    if overheated(heat, 26000.) && lit {
        meltdown(content, world, me.pos, true, Some(&me.snapshot));
        return;
    }
    loaded.age = loaded.age.wrapping_add(1);
    if loaded.age > 40 {
        loaded.age = 0;
        if lit {
            crate::radiation::pulse(content, world, me.pos, 8);
        }
        if !transfer(content, world, &me, heat, me.tag.clone()) {
            return;
        }
        let Some(updated) = Saved::get(content, world, me.pos) else {
            return;
        };
        me = updated;
        heat = me.heat();
    }
    let fuel = fuel_ticks(&me.tag);
    let (remaining, heat) = rod_step(fuel, heat);
    let mut tag = me.tag.clone();
    tag.insert("fuel".into(), Value::Int(remaining));
    tag.insert("heat".into(), Value::Float(heat));
    tag.insert(
        "last".into(),
        Value::Double(if fuel > 0 {
            crate::config::get().rod_heat
        } else {
            0.
        }),
    );
    let next = Kind::Rod(axis, fuel > 0);
    let Some(target) = content.state(&next.selector()) else {
        return;
    };
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return;
    };
    if me.tag == tag && target == me.snapshot.state {
        return;
    }
    let success = if target == me.snapshot.state {
        world.compare_entity(me.pos, &me.snapshot, &bytes)
    } else {
        world.compare_replace_entity(me.pos, &me.snapshot, target, Some(&bytes))
    };
    if success && let Some(s) = world.entity_snapshot(me.pos) {
        loaded.kind = next;
        loaded.incarnation = s.incarnation;
    }
}
type FuelDrops = HashMap<usize, Vec<(Pos, Vec<u8>)>>;
static FUEL_DROPS: LazyLock<Mutex<FuelDrops>> = LazyLock::new(Mutex::default);
static HAS_FUEL_DROPS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

// The host has already written the new block state, but the old block entity
// remains readable during the replacement callback. Defer spawning to tick.
pub fn replaced(content: Content, world: World<'_>, event: &ContentEvent) {
    if event.reason == content::MOVED_STATE_CHANGED {
        return;
    }
    if !matches!(kind(content, event.previous), Some(Kind::Fuel(_)))
        || matches!(kind(content, event.state), Some(Kind::Fuel(_)))
    {
        return;
    }
    let Some(slots) = world
        .entity(event.position)
        .and_then(|nbt| fastnbt::from_bytes::<Tag>(&nbt).ok())
        .and_then(|tag| fuel_slots(&tag))
    else {
        return;
    };
    let drops: Vec<_> = slots
        .into_iter()
        .flatten()
        .filter_map(|stack| {
            fastnbt::to_bytes(&stack)
                .ok()
                .map(|bytes| (event.position, bytes))
        })
        .collect();
    if !drops.is_empty() {
        FUEL_DROPS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(world.id())
            .or_default()
            .extend(drops);
        HAS_FUEL_DROPS.store(true, std::sync::atomic::Ordering::Release);
    }
}

fn drop_fuel(world: World<'_>) {
    if !HAS_FUEL_DROPS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let drops = {
        let mut all = FUEL_DROPS.lock().unwrap_or_else(PoisonError::into_inner);
        let removed = all.remove(&world.id());
        HAS_FUEL_DROPS.store(
            all.values().any(|entries| !entries.is_empty()),
            std::sync::atomic::Ordering::Release,
        );
        removed
    };
    let (Some(stacks), Some(drops)) = (STACKS.get(), drops) else {
        return;
    };
    for (pos, bytes) in drops {
        stacks.spawn(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            [0., 0.1, 0.],
            &bytes,
        );
    }
}

struct Loaded {
    kind: Kind,
    incarnation: u64,
    phase: u8,
    age: u8,
    drive: Option<Drive>,
    restore: bool,
    flywheel: Flywheel,
}
impl Loaded {
    fn owns(&self, saved: &Saved) -> bool {
        self.incarnation == saved.snapshot.incarnation && self.kind.same_loaded_kind(saved.kind)
    }
}

fn reconcile_stirling_drive(
    world: World<'_>,
    me: &Saved,
    loaded: &mut Loaded,
    kinetics: Kinetics,
) -> bool {
    let Some(drive) = me.kind.drive(number(&me.tag, "gSpeed")) else {
        return true;
    };
    if !loaded.owns(me) {
        return false;
    }
    if loaded.drive == Some(drive) {
        return true;
    }
    if !world.entity_snapshot(me.pos).is_some_and(|snapshot| {
        snapshot.state == me.snapshot.state
            && snapshot.incarnation == me.snapshot.incarnation
            && fastnbt::from_bytes::<Tag>(&snapshot.nbt)
                .is_ok_and(|tag| number(&tag, "gSpeed") == drive.generated_rpm)
    }) {
        return false;
    }
    let applied = if loaded.drive.is_none() {
        kinetics.register(world, me.pos, drive, loaded.restore)
    } else {
        kinetics.update(world, me.pos, drive)
    };
    if applied {
        loaded.drive = Some(drive);
        loaded.restore = false;
    }
    // A loaded or unpublished saved drive gets its own reconciliation step,
    // without charging for another thermal cycle on that same scheduled tick.
    false
}
type WorldHeat = BTreeMap<(i32, i32, i32), Loaded>;
static WORLDS: LazyLock<Mutex<HashMap<usize, WorldHeat>>> = LazyLock::new(Mutex::default);
static HAS_WORLDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
// FallingBlock schedules a two-tick check on placement and neighbor updates.
// Schedule once per position, not every tick for every supported corium block.
type FallChecks = HashMap<usize, BTreeMap<(i32, i32, i32), u64>>;
static FALL_CHECKS: LazyLock<Mutex<FallChecks>> = LazyLock::new(Mutex::default);
static HAS_FALL_CHECKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tick_falling(content: Content, world: World<'_>, time: u64, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_FALL_CHECKS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some(corium) = content.state(CORIUM) else {
        return;
    };
    let due = {
        let mut checks = FALL_CHECKS.lock().unwrap_or_else(PoisonError::into_inner);
        let pending = checks.entry(world.id()).or_default();
        for event in events {
            let pos = key(event.position);
            if event.reason == content::UNLOADED || event.state != corium {
                pending.remove(&pos);
            } else if matches!(
                event.reason,
                content::LOADED
                    | content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
                    | content::NEIGHBOR_CHANGED
            ) {
                pending.entry(pos).or_insert(time.saturating_add(2));
            }
        }
        let mut due = Vec::new();
        pending.retain(|&(x, y, z), deadline| {
            if *deadline <= time {
                due.push(Pos { x, y, z });
                false
            } else {
                true
            }
        });
        HAS_FALL_CHECKS.store(
            checks.values().any(|entries| !entries.is_empty()),
            std::sync::atomic::Ordering::Release,
        );
        due
    };
    for pos in due {
        // Host verifies exact state, loaded support and vanilla free-space
        // rules atomically. It owns the falling entity and landing state.
        world.fall_block(pos, corium);
    }
}
// Release HeatPipeBlock.getTicker captures massPipe, then increments modulo 20.
// Share the allocation across worlds, rather than hashing block coordinates.
static PIPE_PHASE: Mutex<u8> = Mutex::new(0);
fn next_pipe_phase(counter: &mut u8) -> u8 {
    let phase = *counter;
    *counter = (phase + 1) % 20;
    phase
}
fn key(pos: Pos) -> (i32, i32, i32) {
    (pos.x, pos.y, pos.z)
}
fn process(
    content: Content,
    world: World<'_>,
    me: Saved,
    loaded: &mut Loaded,
    time: u64,
    kinetics: Kinetics,
) {
    if matches!(me.kind, Kind::Rod(_, _)) {
        rod_tick(content, world, me, loaded);
        return;
    }
    if matches!(me.kind, Kind::Fuel(_)) {
        refill(content, world, &me);
        return;
    }
    if matches!(me.kind, Kind::Vent(_)) {
        if overheated(me.heat(), 10000.) {
            if let Some(lava) = content.state("minecraft:lava[level=0]") {
                world.compare_replace_entity(me.pos, &me.snapshot, lava, None);
            }
            return;
        }
        if transfer(content, world, &me, me.heat(), me.tag.clone())
            && let Some(me) = Saved::get(content, world, me.pos)
        {
            vent_extract(content, world, &me);
        }
        return;
    }
    if !reconcile_stirling_drive(world, &me, loaded, kinetics) {
        return;
    }
    let phase = if me.kind.phased() {
        u64::from(loaded.phase)
    } else {
        0
    };
    if !(time + phase).is_multiple_of(20) {
        return;
    }
    if let Kind::Pump(pump) = me.kind {
        pump_tick(content, world, &me, pump);
        return;
    }
    let mut tag = me.tag.clone();
    let mut heat = me.heat();
    if matches!(me.kind, Kind::Pipe(_)) {
        let (h, g) = pipe_generation(heat, source_heat(content, world, me.pos));
        heat = h;
        tag.insert("generating".into(), Value::Float(g));
    }
    if !transfer(content, world, &me, heat, tag) {
        return;
    }
    let Some(me) = Saved::get(content, world, me.pos) else {
        return;
    };
    if (matches!(me.kind, Kind::Stirling(_)) || matches!(loaded.kind, Kind::Stirling(_)))
        && !loaded.owns(&me)
    {
        return;
    }
    let mut heat = me.heat();
    let mut tag = me.tag.clone();
    let mut next = me.kind;
    let mut drive = None;
    let mut overheat = overheated(heat, 10000.);
    match me.kind {
        Kind::Pipe(old) => next = Kind::Pipe(pipe_mask(content, world, me.pos, old)),
        Kind::Rod(_, _) | Kind::Fuel(_) | Kind::Vent(_) => return,
        Kind::Pump(_) => return,
        Kind::Solar(advanced) => {
            let (Some(sky), Some(dark)) =
                (world.sky_light(relative(me.pos, 1)), world.sky_darken())
            else {
                return;
            };
            let config = crate::config::get();
            let step = thermal_model::solar_step(
                heat,
                sky,
                dark,
                advanced,
                config.solar_heat,
                config.overheating,
            );
            heat = step.heat;
            overheat = step.overheated;
            tag.insert("last".into(), Value::Float(step.last));
        }
        Kind::Heater(_) => {
            let (h, l) = heater_step(heat);
            heat = h;
            next = Kind::Heater(l);
        }
        Kind::Stirling(_) => {
            let (h, rpm) = stirling_step(heat);
            heat = h;
            drive = me.kind.drive(rpm);
            tag.insert("gSpeed".into(), Value::Float(rpm));
            overheat = overheated(heat, 10000.) && rpm == 32.;
        }
    }
    if overheat {
        if let Some(lava) = content.state("minecraft:lava[level=0]")
            && world.compare_replace_entity(me.pos, &me.snapshot, lava, None)
            && loaded.drive.is_some()
        {
            kinetics.remove(world, me.pos);
        }
        return;
    }
    if matches!(me.kind, Kind::Heater(_)) {
        crate::release_saved_fields::SavedFields { heat }.write_to(&mut tag);
    } else {
        tag.insert("heat".into(), Value::Float(heat));
    }
    let Some(target) = content.state(&next.selector()) else {
        return;
    };
    let Ok(bytes) = fastnbt::to_bytes(&tag) else {
        return;
    };
    let success = if target == me.snapshot.state {
        world.compare_entity(me.pos, &me.snapshot, &bytes)
    } else {
        world.compare_replace_entity(me.pos, &me.snapshot, target, Some(&bytes))
    };
    if success {
        if let Some(drive) = drive {
            if loaded.drive != Some(drive)
                && let Some(saved) = Saved::get(content, world, me.pos)
                && saved.kind == me.kind
                && saved.snapshot.incarnation == me.snapshot.incarnation
                && saved.kind.drive(number(&saved.tag, "gSpeed")) == Some(drive)
            {
                reconcile_stirling_drive(world, &saved, loaded, kinetics);
            }
            return;
        }
        if let Some(snapshot) = world.entity_snapshot(me.pos) {
            loaded.incarnation = snapshot.incarnation;
            loaded.kind = next;
        }
    }
}
pub fn tick(content: Content, world: World<'_>, time: u64, events: &[ContentEvent]) {
    tick_falling(content, world, time, events);
    drop_fuel(world);
    if events.is_empty() && !HAS_WORLDS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for event in events {
        if !matches!(
            event.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
                | content::NEIGHBOR_CHANGED
        ) {
            continue;
        }
        let pos = event.position;
        let k = key(pos);
        if !loaded.contains_key(&k) && !is_block(content, event.state) {
            continue;
        }
        if event.reason == content::UNLOADED {
            if let Some(mut old) = loaded.remove(&k) {
                old.flywheel.clear(world);
                if old.drive.is_some() {
                    kinetics.unload(world, pos);
                }
            }
            continue;
        }
        let Some(me) = Saved::get(content, world, pos) else {
            if let Some(mut old) = loaded.remove(&k) {
                old.flywheel.clear(world);
                if old.drive.is_some() {
                    kinetics.remove(world, pos);
                }
            }
            continue;
        };
        let connected = match me.kind {
            Kind::Pipe(old) => Some(Kind::Pipe(pipe_mask(content, world, pos, old))),
            Kind::Pump(pump) => PumpState::new(
                pump.facing(),
                pipe_mask(content, world, pos, pump.connections()),
            )
            .map(Kind::Pump),
            _ => None,
        };
        if let Some(next) = connected
            && next != me.kind
            && let Some(state) = content.state(&next.selector())
        {
            world.compare_replace_entity(pos, &me.snapshot, state, Some(&me.snapshot.nbt));
        }
        let Some(me) = Saved::get(content, world, pos) else {
            continue;
        };
        if loaded.get(&k).is_some_and(|l| l.owns(&me)) {
            continue;
        }
        let mut previous = loaded.remove(&k);
        if let Some(old) = &mut previous {
            old.flywheel.clear(world);
        }
        if previous.as_ref().is_some_and(|l| l.drive.is_some()) {
            kinetics.remove(world, pos);
        }
        let phase = if me.kind.phased() {
            previous
                .as_ref()
                .filter(|entry| entry.kind.same_type(me.kind))
                .map(|entry| entry.phase)
                .unwrap_or_else(|| {
                    next_pipe_phase(&mut PIPE_PHASE.lock().unwrap_or_else(PoisonError::into_inner))
                })
        } else {
            0
        };
        loaded.insert(
            k,
            Loaded {
                kind: me.kind,
                incarnation: me.snapshot.incarnation,
                phase,
                age: if matches!(me.kind, Kind::Fuel(_)) {
                    19
                } else {
                    0
                },
                drive: None,
                restore: event.reason == content::LOADED,
                flywheel: Flywheel::default(),
            },
        );
    }
    loaded.retain(|&(x, y, z), entry| {
        let pos = Pos { x, y, z };
        if let Kind::Stirling(axis) = entry.kind {
            // Visuals run every tick independently of the scheduled thermal
            // simulation. Events and the scheduled snapshot check own cleanup.
            let rpm = kinetics.read(world, pos).map_or(0.0, |r| r.rpm);
            entry.flywheel.tick(world, pos, axis, rpm, time);
        }
        let phase = if entry.kind.phased() {
            u64::from(entry.phase)
        } else {
            0
        };
        let local_tick = matches!(entry.kind, Kind::Fuel(_) | Kind::Vent(_));
        if local_tick {
            entry.age += 1;
            if entry.age < 20 {
                return true;
            }
            entry.age = 0;
        }
        if !local_tick
            && !(time + phase).is_multiple_of(20)
            && !matches!(entry.kind, Kind::Rod(_, _))
            && !(matches!(entry.kind, Kind::Stirling(_)) && entry.drive.is_none())
        {
            return true;
        }
        let Some(me) = Saved::get(content, world, pos) else {
            entry.flywheel.clear(world);
            if entry.drive.is_some() {
                kinetics.remove(world, pos);
            }
            return false;
        };
        if !entry.owns(&me) {
            entry.flywheel.clear(world);
            if entry.drive.is_some() {
                kinetics.remove(world, pos);
            }
            let phase = if me.kind.phased() {
                if entry.kind.same_type(me.kind) {
                    entry.phase
                } else {
                    next_pipe_phase(&mut PIPE_PHASE.lock().unwrap_or_else(PoisonError::into_inner))
                }
            } else {
                0
            };
            *entry = Loaded {
                kind: me.kind,
                incarnation: me.snapshot.incarnation,
                phase,
                age: 0,
                drive: None,
                restore: false,
                flywheel: Flywheel::default(),
            };
        }
        // Only scheduled thermal ticks deserialize neighboring entities.
        process(content, world, me, entry, time, kinetics);
        true
    });
    HAS_WORLDS.store(
        worlds.values().any(|entries| !entries.is_empty()),
        std::sync::atomic::Ordering::Release,
    );
}

#[cfg(test)]
mod saved_heat_tests {
    use super::*;

    #[test]
    fn only_the_same_stirling_axis_retains_a_loaded_kinetic_owner() {
        assert!(Kind::Stirling(0).same_loaded_kind(Kind::Stirling(0)));
        assert!(!Kind::Stirling(0).same_loaded_kind(Kind::Stirling(2)));
        assert!(!Kind::Stirling(0).same_loaded_kind(Kind::Pipe(0)));
        assert!(Kind::Pipe(0).same_loaded_kind(Kind::Pipe(1)));
        assert!(Kind::Heater(Blaze::None).same_loaded_kind(Kind::Heater(Blaze::Kindled)));
    }

    #[test]
    fn stirling_keeps_strict_release_tiers_and_axis_specific_shaft_faces() {
        assert_eq!(stirling_step(50.), (50., 0.));
        assert_eq!(stirling_step(51.), (1., 16.));
        assert_eq!(stirling_step(100.), (50., 16.));
        assert_eq!(stirling_step(101.), (1., 32.));
        let x = Kind::Stirling(0).drive(32.).unwrap();
        let z = Kind::Stirling(2).drive(32.).unwrap();
        assert_eq!((x.shaft_faces, z.shaft_faces), (0b110000, 0b001100));
        assert_eq!((x.generated_rpm, z.generated_rpm), (32., 32.));
    }

    #[test]
    fn heater_preserves_exact_floats_and_rejects_wrong_or_nonfinite_values() {
        let mut nbt = Tag::from([("unrelated".into(), Value::Int(17))]);
        assert_eq!(heater_saved_heat(&nbt), 0.0);
        for malformed in [
            Value::Int(499),
            Value::Float(f32::INFINITY),
            Value::Float(f32::NAN),
        ] {
            nbt.insert("heat".into(), malformed);
            assert_eq!(heater_saved_heat(&nbt), 0.0);
        }
        let heat = 499.125;
        crate::release_saved_fields::SavedFields { heat }.write_to(&mut nbt);
        let wire = fastnbt::to_bytes(&nbt).unwrap();
        let restored = fastnbt::from_bytes::<Tag>(&wire).unwrap();
        assert_eq!(heater_saved_heat(&restored).to_bits(), heat.to_bits());
        assert_eq!(restored.get("unrelated"), Some(&Value::Int(17)));
    }
}

#[cfg(test)]
mod fixed_saved_bank_tests {
    use super::*;
    use crate::release_layouts::FUEL_SAVED_CONTENTS;

    #[test]
    fn generated_fuel_bank_preserves_fixed_native_holes_and_malformed_refusals() {
        let marked = Tag::from([
            (
                "id".into(),
                Value::String("create_new_age:nuclear_fuel".into()),
            ),
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(Tag::from([(
                    "minecraft:custom_data".into(),
                    Value::Compound(Tag::from([("FuelBankCase".into(), Value::Int(37))])),
                )])),
            ),
        ]);
        let hole = Value::Compound(Tag::new());
        let values = [
            None,
            Some(Value::Int(9)),
            Some(Value::List(vec![
                hole.clone(),
                Value::Compound(marked.clone()),
            ])),
            Some(Value::List(vec![
                hole.clone(),
                hole.clone(),
                hole.clone(),
                hole.clone(),
            ])),
            Some(Value::List(vec![Value::Int(1)])),
            Some(Value::List(vec![Value::Compound(Tag::from([(
                "id".into(),
                Value::Int(7),
            )]))])),
        ];
        for value in values {
            let mut data = Tag::from([("Unrelated".into(), Value::Int(17))]);
            if let Some(value) = value {
                data.insert(FUEL_SAVED_CONTENTS.key().into(), value);
            }
            let legacy: Option<FuelSlots> = FUEL_SAVED_CONTENTS.read(&data, |fields| {
                (count(&fields) > 0 && item_id(&fields).is_some()).then_some(fields)
            });
            assert_eq!(fuel_slots(&data), legacy);
            if let Some(slots) = legacy {
                let mut expected = data.clone();
                assert!(FUEL_SAVED_CONTENTS.store(&mut expected, &slots));
                put_fuel_slots(&mut data, slots);
                assert_eq!(data, expected);
            }
        }
    }
}
