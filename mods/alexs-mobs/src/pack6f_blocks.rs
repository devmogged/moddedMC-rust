//! Capsid and void worm blocks from the 1.22.9 release.
mod eye_rod;
mod passive_lift;

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, block_output, block_physics,
    containers,
    content::{
        self, Block, BlockMaterial, CollisionBox, ContentEvent, EntitySnapshot, Placement,
        ShapeBox, State, World, WorldExtension,
    },
    effects,
    entities::{self, ENTITY_LIVING},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock},
    item_input::{self, HopperTransfer, Offer},
    multi_entity_cas::{self, Participant},
    player_transactions::BlockEntityEdit,
    stacks, tags,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const CAPSID: &str = "alexsmobs:capsid";
pub const BEAK: &str = "alexsmobs:void_worm_beak";
pub const EFFIGY: &str = "alexsmobs:void_worm_effigy";
pub const RESIDUE: &str = "alexsmobs:ender_residue";
const FACES: [&str; 6] = ["down", "up", "north", "south", "west", "east"];
const HORIZONTAL: [&str; 4] = ["north", "south", "west", "east"];
const CAPSID_SCARE_TICKS: u16 = 160;
const CAPSID_SCARE_ROLL: u64 = 100;
const CAPSID_SCARE_SOUND: &str = "alexsmobs:mosquito_capsid_convert";

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_replaced()?;
    c.require_state_shapes()?;
    c.require_extension(WorldExtension::BlockEntities)?;
    c.require_extension(WorldExtension::NeighborSignal)?;
    c.require_extension(WorldExtension::DescribeState)?;
    c.require_extension(WorldExtension::Random)?;
    c.require_extension(WorldExtension::CompareTransition)?;
    c.require_extension(WorldExtension::ContentEntityTransaction)?;
    interaction::require()?.require_extension(InteractionExtension::HandBlockTransaction)?;
    block_output::require_positioned()?;
    multi_entity_cas::require()?;
    stacks::require()?.require_extension(stacks::StacksExtension::Match)?;
    effects::require()?.require_particle_options()?;
    let physics = block_physics::require()?;
    physics.require_step()?;
    physics.require_land()?;
    item_input::require()?.require_hopper_transfer()?;
    containers::require_ticking_mixed_item_transfer()?;
    containers::require_archive_slot_transfer()?;
    moddedmc_api::resources::require()?;
    tags::require()?;
    Ok(())
}

fn is_block(c: content::Content, state: u32, id: &str) -> bool {
    c.describe_state(state)
        .is_some_and(|name| name.split('[').next() == Some(id))
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    let c = content::require().ok()?;
    if is_block(c, p.state, BEAK) {
        let facing = FACES.get(usize::from(p.face))?;
        return c.state(&format!(
            "{BEAK}[facing={facing},powered={}]",
            p.world.has_neighbor_signal(p.position)
        ));
    }
    if is_block(c, p.state, EFFIGY) {
        let facing = FACES.get(usize::from(p.face))?;
        return c.state(&format!("{EFFIGY}[facing={facing}]"));
    }
    let index = ((p.yaw / 90.).round() as i32).rem_euclid(4) as usize;
    let facing = ["south", "west", "north", "east"][index];
    c.state(&format!("{CAPSID}[facing={facing}]"))
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let c = content::require().map_err(missing)?;
    let props = HORIZONTAL.map(|f| format!("facing={f}"));
    let states = props
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:purple_stained_glass",
            model: "minecraft:block/purple_stained_glass",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect::<Vec<_>>();
    c.add_block(
        reg,
        &Block {
            id: CAPSID,
            display_name: "Capsid",
            entity: CAPSID,
            item_model: "minecraft:block/purple_stained_glass",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        CAPSID,
        &BlockMaterial {
            template: "minecraft:glass",
            hardness: Some(1.5),
            map_color: Some("color_purple"),
        },
    )?;
    c.on_replaced(reg, replaced)?;
    let input = item_input::require().map_err(missing)?;
    input.register(reg, &[CAPSID], |offer| receive(offer, None))?;
    // Forge's Capsid admits items from a sided handler but never exposes an output.
    input.register_hopper_transfer(reg, &[CAPSID], |transfer| {
        transfer.dispatch(receive, |_, _| None)
    })?;
    register_beak(reg)?;
    register_effigy(reg)?;
    register_residue(reg)?;
    Ok(())
}

fn residue_selector(age: u8, slow: bool) -> String {
    format!("{RESIDUE}[age={age},slow_decay={slow}]")
}

fn register_residue(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let props: Vec<_> = (0..=3)
        .flat_map(|age| [false, true].map(|slow| format!("age={age},slow_decay={slow}")))
        .collect();
    let states: Vec<_> = props
        .iter()
        .map(|properties| State {
            properties,
            physical: "minecraft:light_blue_stained_glass",
            model: "minecraft:block/light_blue_stained_glass",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: RESIDUE,
            display_name: "Ender Residue",
            entity: "",
            item_model: "minecraft:block/light_blue_stained_glass",
            states: &states,
        },
        None,
    )?;
    c.set_block_material(
        reg,
        RESIDUE,
        &BlockMaterial {
            template: "minecraft:amethyst_block",
            hardness: Some(0.2),
            map_color: Some("color_light_blue"),
        },
    )?;
    let physics = block_physics::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let reptile_eggs = [
        super::caiman::EGG,
        super::pack2::EGG,
        super::terrapin::EGG,
        super::platypus::EGG,
    ];
    physics.on_step(reg, &reptile_eggs, super::caiman::step_on_egg)?;
    physics.on_land(
        reg,
        &[
            super::caiman::EGG,
            super::pack2::EGG,
            super::terrapin::EGG,
            super::platypus::EGG,
            super::anthill::HILL,
        ],
        land,
    )?;
    c.on_random_tick(
        reg,
        &[
            super::platypus::EGG,
            super::terrapin::EGG,
            super::caiman::EGG,
            super::pack2::EGG,
            super::pack6m_blocks::MUCUS,
            super::skunk_spray::SPRAY,
            super::anthill::CHAMBER,
            RESIDUE,
        ],
        random_tick,
    )
}

fn land(
    world: World<'_>,
    pos: Pos,
    state: u32,
    entity: moddedmc_api::entities::Entity<'_>,
    distance: f64,
) {
    if super::anthill::is_hill(state) {
        super::anthill::land(world, pos, state, entity, distance);
    } else {
        super::caiman::land_on_egg(world, pos, state, entity, distance);
    }
}

fn residue_props(c: content::Content, state: u32) -> Option<(u8, bool)> {
    let name = c.describe_state(state)?;
    let props = name
        .strip_prefix(RESIDUE)?
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let age = props
        .split(',')
        .find_map(|p| p.strip_prefix("age="))?
        .parse()
        .ok()?;
    Some((age, props.split(',').any(|p| p == "slow_decay=true")))
}

fn advance_age(age: u8) -> Option<u8> {
    (age < 3).then(|| age + 1)
}

fn increment(
    world: World<'_>,
    c: content::Content,
    pos: Pos,
    state: u32,
    age: u8,
    slow: bool,
) -> bool {
    let next = advance_age(age);
    let selector = next.map_or_else(|| "minecraft:air".into(), |age| residue_selector(age, slow));
    c.state(&selector)
        .is_some_and(|id| super::replace_block(world, pos, state, id))
        && next.is_some()
}

static DECAY: LazyLock<Mutex<HashMap<usize, HashMap<Pos, i64>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_DECAY: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn schedule_decay(world: World<'_>, pos: Pos) {
    if let Some(now) = world.game_time() {
        DECAY
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(world.id())
            .or_default()
            .entry(pos)
            .or_insert(now + 20 + super::random(21) as i64);
        HAS_DECAY.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

fn random_tick(world: World<'_>, pos: Pos, state: u32) {
    let Ok(c) = content::require() else { return };
    if is_block(c, state, super::anthill::CHAMBER) {
        super::anthill::random_tick(world, pos, state);
        return;
    }
    if is_block(c, state, super::skunk_spray::SPRAY) {
        super::skunk_spray::random_tick(world, pos, state);
        return;
    }
    if is_block(c, state, super::pack6m_blocks::MUCUS) {
        super::pack6m_blocks::random_tick(world, pos, state);
        return;
    }
    if is_block(c, state, super::caiman::EGG) {
        super::caiman::hatch(world, pos, state);
        return;
    }
    if is_block(c, state, super::pack2::EGG) {
        super::crocodile::hatch(world, pos, state);
        return;
    }
    if is_block(c, state, super::terrapin::EGG) {
        super::terrapin::hatch(world, pos, state);
        return;
    }
    if !is_block(c, state, RESIDUE) {
        super::platypus::hatch(world, pos, state);
        return;
    }
    decay(world, pos, state, c);
}

fn decay(world: World<'_>, pos: Pos, state: u32, c: content::Content) {
    let Some((age, slow)) = residue_props(c, state) else {
        return;
    };
    if super::random(if slow { 15 } else { 5 }) != 0 {
        schedule_decay(world, pos);
        return;
    }
    for [x, y, z] in [
        [1, 0, 0],
        [-1, 0, 0],
        [0, 1, 0],
        [0, -1, 0],
        [0, 0, 1],
        [0, 0, -1],
    ] {
        let neighbor = Pos {
            x: pos.x + x,
            y: pos.y + y,
            z: pos.z + z,
        };
        let mut other = [0];
        if world.read(&[neighbor], &mut other)
            && let Some((age, slow)) = residue_props(c, other[0])
            && increment(world, c, neighbor, other[0], age, slow)
        {
            schedule_decay(world, neighbor);
        }
    }
    increment(world, c, pos, state, age, slow);
}

fn tick_decay(world: World<'_>, c: content::Content) {
    if !HAS_DECAY.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let Some(now) = world.game_time() else { return };
    let due = {
        let mut scheduled = DECAY.lock().unwrap_or_else(|e| e.into_inner());
        let Some(positions) = scheduled.get_mut(&world.id()) else {
            return;
        };
        let due: Vec<_> = positions
            .iter()
            .filter_map(|(&pos, &tick)| (tick <= now).then_some(pos))
            .collect();
        for pos in &due {
            positions.remove(pos);
        }
        HAS_DECAY.store(
            scheduled.values().any(|p| !p.is_empty()),
            std::sync::atomic::Ordering::Relaxed,
        );
        due
    };
    for pos in due {
        let mut state = [0];
        if world.read(&[pos], &mut state) {
            decay(world, pos, state[0], c);
        }
    }
}

const fn box_at(min: [i16; 3], max: [i16; 3]) -> ShapeBox {
    ShapeBox { min, max }
}
const EFFIGY_SHAPES: [[ShapeBox; 2]; 6] = [
    [
        box_at([0, 9, 0], [16, 16, 16]),
        box_at([4, 0, 4], [12, 10, 12]),
    ],
    [
        box_at([0, 0, 0], [16, 7, 16]),
        box_at([4, 6, 4], [12, 16, 12]),
    ],
    [
        box_at([0, 0, 9], [16, 16, 16]),
        box_at([4, 4, 0], [12, 12, 10]),
    ],
    [
        box_at([0, 0, 0], [16, 16, 7]),
        box_at([4, 4, 6], [12, 12, 16]),
    ],
    [
        box_at([9, 0, 0], [16, 16, 16]),
        box_at([0, 4, 4], [10, 12, 12]),
    ],
    [
        box_at([0, 0, 0], [7, 16, 16]),
        box_at([6, 4, 4], [16, 12, 12]),
    ],
];

fn register_effigy(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let props = FACES.map(|face| format!("facing={face}"));
    let states = props
        .iter()
        .zip(&EFFIGY_SHAPES)
        .map(|(properties, shape)| State {
            properties,
            physical: "minecraft:purpur_block",
            model: "minecraft:block/purpur_block",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape,
        })
        .collect::<Vec<_>>();
    c.add_block(
        reg,
        &Block {
            id: EFFIGY,
            display_name: "Void Worm Effigy",
            entity: "",
            item_model: "minecraft:block/purpur_block",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        EFFIGY,
        &BlockMaterial {
            template: "minecraft:purpur_block",
            hardness: Some(1.5),
            map_color: Some("color_pink"),
        },
    )
}

fn register_beak(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let variants: Vec<_> = FACES
        .iter()
        .flat_map(|&face| [false, true].map(|on| (face, format!("facing={face},powered={on}"))))
        .collect();
    let states: Vec<_> = variants
        .iter()
        .map(|(_, properties)| State {
            properties,
            physical: "minecraft:structure_void",
            model: "minecraft:block/purpur_block",
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: BEAK,
            display_name: "Void Worm Beak",
            entity: "",
            item_model: "minecraft:block/purpur_block",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    // BlockVoidWormBeak 1.22.9 has a selectable half-height horizontal outline
    // or half-depth Y-facing outline, but no movement collision in either case.
    for (face, properties) in variants {
        let outline = if matches!(face, "up" | "down") {
            CollisionBox {
                min: [0., 0., 0.25],
                max: [1., 1., 0.75],
            }
        } else {
            CollisionBox {
                min: [0., 0.25, 0.],
                max: [1., 0.75, 1.],
            }
        };
        c.set_state_shapes(reg, &format!("{BEAK}[{properties}]"), &[], &[outline], None)?;
    }
    c.set_block_material(
        reg,
        BEAK,
        &BlockMaterial {
            template: "minecraft:ancient_debris",
            hardness: Some(1.),
            map_color: Some("color_purple"),
        },
    )
}

#[derive(Default)]
struct Beak {
    progress: u8,
    ticks: u8,
}
impl Beak {
    fn step(&mut self, powered: bool) -> bool {
        self.progress = if powered {
            (self.progress + 1).min(5)
        } else {
            self.progress.saturating_sub(1)
        };
        let bite = self.progress == 5 && self.ticks == 0;
        self.ticks = (self.ticks + 1) % 5;
        bite
    }
}
static BEAKS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Beak>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_BEAKS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

fn tick_beaks(world: World<'_>, events: &[ContentEvent], c: content::Content) {
    if events.is_empty() && !HAS_BEAKS.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut beaks = {
        let mut map = BEAKS.lock().unwrap_or_else(|e| e.into_inner());
        if events.is_empty() && !map.contains_key(&world.id()) {
            HAS_BEAKS.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let removed = map.remove(&world.id()).unwrap_or_default();
        HAS_BEAKS.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
        removed
    };
    for event in events {
        if event.reason != content::UNLOADED && is_block(c, event.state, BEAK) {
            beaks.entry(event.position).or_default();
        } else {
            beaks.remove(&event.position);
        }
    }
    static BEAK_STATES: std::sync::OnceLock<HashMap<u32, [u32; 2]>> = std::sync::OnceLock::new();
    let beak_states = BEAK_STATES.get_or_init(|| {
        let mut map = HashMap::new();
        for facing in ["down", "up", "north", "south", "west", "east"] {
            if let (Some(off), Some(on)) = (
                c.state(&format!("{BEAK}[facing={facing},powered=false]")),
                c.state(&format!("{BEAK}[facing={facing},powered=true]")),
            ) {
                map.insert(off, [off, on]);
                map.insert(on, [off, on]);
            }
        }
        map
    });
    beaks.retain(|&pos, beak| {
        let mut state = [0];
        if !world.read(&[pos], &mut state) {
            return false;
        }
        let Some(&pair) = beak_states.get(&state[0]) else {
            return false;
        };
        let powered = world.has_neighbor_signal(pos);
        let next = pair[usize::from(powered)];
        if next != state[0] {
            world.compare_state(pos, state[0], next);
        }
        if beak.step(powered)
            && let Ok(es) = entities::require()
        {
            let min = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
            for id in es.entities_matching(
                world,
                min,
                min.map(|v| v + 1.),
                0,
                moddedmc_api::abi::ENTITY_NON_LIVING,
            ) {
                es.with_entity(world, id, |entity| {
                    if entity.view().is_some_and(|v| v.kind & ENTITY_LIVING != 0) {
                        entity.hurt("minecraft:generic", 5.);
                    }
                });
            }
        }
        true
    });
    if !beaks.is_empty() {
        BEAKS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(world.id(), beaks);
        HAS_BEAKS.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Capsid {
    #[serde(skip_serializing_if = "Option::is_none")]
    stack: Option<super::MobNbt>,
    transform: u16,
    // The mod keeps a committed conversion timer over reboot; keep its mode with it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    scare: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    capsid_recipe: Option<super::capsid_recipes::Binding>,
}
impl Capsid {
    fn replacement(&self, snapshot: &EntitySnapshot) -> Option<Vec<u8>> {
        let mut current = fastnbt::from_bytes::<super::MobNbt>(&snapshot.nbt).ok()?;
        let Value::Compound(fields) = fastnbt::to_value(self).ok()? else {
            return None;
        };
        current.remove("stack");
        current.remove("capsid_recipe");
        current.remove("scare");
        current.extend(fields);
        fastnbt::to_bytes(&current).ok()
    }
    fn interrupted_recipe(&mut self, snapshot: &EntitySnapshot) -> Option<Vec<u8>> {
        if self.transform == 0 {
            return None;
        }
        self.transform = 0;
        self.replacement(snapshot)
    }

    fn manual_insert(&mut self, item: super::MobNbt, max: u32) -> Option<bool> {
        let empty = self.stack.is_none();
        if !self.insert(item, max) {
            return Some(false);
        }
        // BlockCapsid.use grows the existing stack without calling setItem.
        if empty && !self.bind_current_stack() {
            return None;
        }
        Some(true)
    }

    fn ready(&self, duration: u16) -> bool {
        let duration = if self.scare {
            duration.max(CAPSID_SCARE_TICKS)
        } else {
            duration
        };
        self.transform > duration
    }

    fn advance_transform(
        &mut self,
        forced: impl FnOnce() -> bool,
        roll: impl FnOnce() -> u64,
    ) -> bool {
        // The released tile checks the second active tick before incrementing.
        // The separate mod draw never advances the world's remainder RNG stream.
        let play_scare = self.transform == 1 && (forced() || roll() == 0);
        self.scare |= play_scare;
        self.transform += 1;
        play_scare
    }

    fn conversion(&self, result: &str, result_count: i32) -> Option<(Self, Option<super::MobNbt>)> {
        let original = self.stack.as_ref()?;
        let Value::Int(count) = original.get("count")? else {
            return None;
        };
        if *count < 1 || result_count != 1 {
            return None;
        }
        let remainder = (*count > 1).then(|| {
            let mut item = original.clone();
            item.insert("count".into(), Value::Int(count - 1));
            item
        });
        let converted = Self {
            stack: Some(super::MobNbt::from([
                ("id".into(), Value::String(result.into())),
                ("count".into(), Value::Int(result_count)),
            ])),
            ..Self::default()
        };
        Some((converted, remainder))
    }

    fn lift_into(
        &self,
        upper: &Self,
        item_limit: u32,
        matches_components: impl FnOnce(&super::MobNbt) -> bool,
    ) -> Option<(Self, Self)> {
        let stack = self.stack.as_ref()?;
        let item = self.item_id()?;
        let Value::Int(count) = stack.get("count")? else {
            return None;
        };
        let limit = i32::try_from(item_limit.min(64)).ok()?;
        if !(1..=limit).contains(count) {
            return None;
        }

        let (count, transform) = if let Some(existing) = &upper.stack {
            let Value::Int(existing_count) = existing.get("count")? else {
                return None;
            };
            let total = count.checked_add(*existing_count)?;
            if *existing_count < 1 || total > limit || upper.item_id() != Some(item) {
                return None;
            }
            // Compare the complete saved payload as well as effective native
            // components. Do not merge unequal opaque metadata or lose tags.
            if stack.len() != existing.len()
                || stack
                    .iter()
                    .any(|(key, value)| key != "count" && existing.get(key) != Some(value))
                || !matches_components(existing)
            {
                return None;
            }
            (total, upper.transform)
        } else {
            (*count, 0)
        };
        let mut received = stack.clone();
        received.insert("count".into(), Value::Int(count));

        Some((
            Self {
                scare: self.scare,
                ..Self::default()
            },
            Self {
                stack: Some(received),
                transform,
                scare: upper.scare,
                ..Self::default()
            },
        ))
    }

    fn item_id(&self) -> Option<&str> {
        match self.stack.as_ref()?.get("id")? {
            Value::String(id) => Some(id),
            _ => None,
        }
    }

    fn bind_current_stack(&mut self) -> bool {
        let Some(binding) = self.item_id().and_then(super::capsid_recipes::bind) else {
            return false;
        };
        self.capsid_recipe = Some(binding);
        true
    }

    fn stack_limit(&self, stacks: stacks::ItemStacks, incoming_limit: u32) -> u32 {
        self.stack
            .as_ref()
            .and_then(|stack| fastnbt::to_bytes(stack).ok())
            .and_then(|stack| stacks.info(&stack))
            .map_or(incoming_limit, |existing| existing.max_count)
    }
    fn insert(&mut self, mut incoming: super::MobNbt, max: u32) -> bool {
        incoming.insert("count".into(), Value::Int(1));
        if let Some(current) = &mut self.stack {
            let Some(Value::Int(count)) = current.get("count") else {
                return false;
            };
            if current.get("id") != incoming.get("id")
                || *count < 1
                || (*count as u32).saturating_add(1) >= max
            {
                return false;
            }
            current.insert("count".into(), Value::Int(count + 1));
        } else {
            self.stack = Some(incoming);
            self.transform = 0;
            self.capsid_recipe = None;
        }
        true
    }
}

fn center(pos: Pos) -> [f64; 3] {
    pos.center()
}

pub fn use_capsid(click: &mut UseBlock<'_>) -> BlockUseResult {
    if click.sneaking {
        return BlockUseResult::Pass;
    }
    let Ok(st) = stacks::require() else {
        return BlockUseResult::Fail;
    };
    let raw = click.stack.read();
    let incoming = raw
        .as_deref()
        .and_then(|b| fastnbt::from_bytes::<super::MobNbt>(b).ok());
    if incoming
        .as_ref()
        .is_some_and(|s| s.get("id") == Some(&Value::String(CAPSID.into())))
    {
        return BlockUseResult::Pass;
    }
    let Some(snapshot) = click.world.entity_snapshot(click.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != click.state {
        return BlockUseResult::Fail;
    }
    let Ok(mut capsid) = fastnbt::from_bytes::<Capsid>(&snapshot.nbt) else {
        return BlockUseResult::Fail;
    };
    if let Some((mut item, before)) = incoming.zip(raw.as_deref())
        && let Some(info) = st.info(before)
        && info.count > 0
    {
        let maximum = capsid.stack_limit(st, info.max_count);
        let Some(inserted) = capsid.manual_insert(item.clone(), maximum) else {
            return BlockUseResult::Fail;
        };
        if inserted {
            let Some(after) = capsid.replacement(&snapshot) else {
                return BlockUseResult::Fail;
            };
            let committed = if click.creative {
                click
                    .world
                    .compare_entity(click.position, &snapshot, &after)
            } else {
                let remainder = if info.count == 1 {
                    Vec::new()
                } else {
                    item.insert("count".into(), Value::Int(info.count as i32 - 1));
                    let Ok(remainder) = fastnbt::to_bytes(&item) else {
                        return BlockUseResult::Fail;
                    };
                    remainder
                };
                click.compare_hand_block(before, &remainder, &snapshot, &after)
            };
            return if committed {
                BlockUseResult::Success
            } else {
                BlockUseResult::Fail
            };
        }
    }
    if let Some(item) = capsid.stack.take() {
        capsid.transform = 0;
        capsid.capsid_recipe = None;
        let (Ok(output), Ok(stack), Some(after)) = (
            block_output::require_positioned(),
            fastnbt::to_bytes(&item),
            capsid.replacement(&snapshot),
        ) else {
            return BlockUseResult::Fail;
        };
        if !output.item(
            click.world,
            BlockEntityEdit {
                position: click.position,
                expected: &snapshot,
                replacement: &after,
            },
            &stack,
            center(click.position),
            [0.; 3],
        ) {
            return BlockUseResult::Fail;
        }
    }
    BlockUseResult::Success
}

fn plan_capsid_intake(
    target: &Capsid,
    incoming: super::MobNbt,
    limit: u32,
    matches_components: impl FnOnce(&super::MobNbt) -> bool,
) -> Option<Capsid> {
    if incoming.get("count") != Some(&Value::Int(1)) {
        return None;
    }
    // A one-unit automation offer has the same admission rules as a Forge
    // wrapper lift, not the distinct manual player's isSameItem/grow branch.
    let source = Capsid {
        stack: Some(incoming),
        ..Capsid::default()
    };
    source
        .lift_into(target, limit, matches_components)
        .map(|(_, received)| received)
}

fn receive(offer: Offer<'_>, hopper: Option<&HopperTransfer<'_>>) -> u32 {
    let (Ok(st), Ok(item)) = (
        stacks::require(),
        fastnbt::from_bytes::<super::MobNbt>(offer.stack),
    ) else {
        return 0;
    };
    let Some(info) = st.info(offer.stack).filter(|info| info.count == 1) else {
        return 0;
    };
    let Some(snapshot) = offer
        .world
        .entity_snapshot(offer.position)
        .filter(|snapshot| snapshot.state == offer.state)
    else {
        return 0;
    };
    let Ok(capsid) = fastnbt::from_bytes::<Capsid>(&snapshot.nbt) else {
        return 0;
    };
    let Some(mut received) = plan_capsid_intake(&capsid, item, info.max_count, |existing| {
        fastnbt::to_bytes(existing).ok().is_some_and(|existing| {
            st.matches_components(offer.stack, &existing, true, true) == Some(true)
        })
    }) else {
        return 0;
    };
    if !received.bind_current_stack() {
        return 0;
    }
    if offer.simulate {
        return 1;
    }
    let Some(after) = received.replacement(&snapshot) else {
        return 0;
    };
    let committed = if let Some(hopper) = hopper {
        // The host owns the native slot debit and the exact replacement cell
        // together. A stale or failed decision never falls back to a local save.
        containers::require_ticking_mixed_item_transfer().is_ok_and(|transfer| {
            transfer.compare_at(
                offer.world,
                hopper.hopper,
                containers::NO_FACE,
                hopper.hopper_slot,
                hopper.hopper_state,
                hopper.expected,
                hopper.item,
                false,
                &[Participant {
                    position: offer.position,
                    expected: &snapshot,
                    replacement: &after,
                }],
            )
        })
    } else {
        offer
            .world
            .compare_entity(offer.position, &snapshot, &after)
    };
    u32::from(committed)
}

fn replaced(world: World<'_>, event: &ContentEvent) {
    let Ok(c) = content::require() else { return };
    if !is_block(c, event.previous, CAPSID)
        || is_block(c, event.state, CAPSID)
        || event.reason == content::MOVED_STATE_CHANGED
    {
        return;
    }
    if let Some(capsid) = world
        .block_entity(event.position)
        .and_then(|b| fastnbt::from_bytes::<Capsid>(&b).ok())
        && let Some(item) = capsid.stack
        && let (Ok(raw), Ok(st)) = (fastnbt::to_bytes(&item), stacks::require())
    {
        st.spawn(world, center(event.position), [0.; 3], &raw);
    }
}

#[derive(Default)]
struct CapsidTrack {
    rise: CapsidRise,
    eye: eye_rod::Phase,
}
type CapsidColumns = HashMap<Pos, CapsidTrack>;
static LOADED: LazyLock<Mutex<HashMap<usize, CapsidColumns>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static HAS_LOADED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// The old table is used only to validate an existing saved counter, never to select work.
fn legacy_capsid_recipe(item: &super::MobNbt) -> Option<(&'static str, u16)> {
    capsid_recipe_with(item, |id| {
        tags::require().is_ok_and(|t| t.contains("item", "minecraft:music_discs", id))
    })
}

fn capsid_recipe_with(
    item: &super::MobNbt,
    is_disc: impl FnOnce(&str) -> bool,
) -> Option<(&'static str, u16)> {
    use super::pack6f_extras::{CARVER, SHATTERED, WORM};
    match item.get("id") {
        Some(Value::String(id)) if id == "alexsmobs:mosquito_larva" => Some((WORM, 120)),
        Some(Value::String(id)) if id == "minecraft:cod" => Some(("alexsmobs:cosmic_cod", 120)),
        Some(Value::String(id)) if id == CARVER => Some((SHATTERED, 200)),
        Some(Value::String(id)) if is_disc(id) => Some(("alexsmobs:music_disc_daze", 120)),
        _ => None,
    }
}

/// Route a conversion through either its direct cell update or one native
/// positioned output. Vanilla ItemEntity(Level, x, y, z, stack) draws X, then
/// Z, from the level stream and uses a fixed upward kick.
fn commit_capsid_conversion<T>(
    remainder: Option<T>,
    mut sample: impl FnMut() -> Option<f64>,
    write_cell: impl FnOnce() -> bool,
    write_positioned: impl FnOnce(T, [f64; 3]) -> bool,
) -> bool {
    let Some(remainder) = remainder else {
        return write_cell();
    };
    let Some(x) = sample() else {
        return false;
    };
    let Some(z) = sample() else {
        return false;
    };
    // A rejected exact-state transaction never publishes an item. The world
    // RNG is not transactional: an attempt may have already drawn X and Z.
    write_positioned(remainder, [x * 0.2 - 0.1, 0.2, z * 0.2 - 0.1])
}

// Java checks floatUpProgress >= 1 before adding 0.05f; the twentieth
// addition crosses 1 and the twenty-first eligible tick tries the transfer.
const CAPSID_LIFT_TICKS: u8 = 21;

#[derive(Clone, Copy, PartialEq, Eq)]
enum UpperReceiver {
    Capsid(u64),
    Furnace,
    PassiveInventory,
}

#[derive(Default)]
struct CapsidRise {
    pair: Option<(u64, UpperReceiver)>,
    ticks: u8,
}

impl CapsidRise {
    fn attempt(&mut self, lower: u64, upper: u64) -> bool {
        if lower == 0 || upper == 0 {
            *self = Self::default();
            return false;
        }
        self.advance(lower, UpperReceiver::Capsid(upper))
    }

    fn advance(&mut self, lower: u64, upper: UpperReceiver) -> bool {
        if lower == 0 {
            *self = Self::default();
            return false;
        }
        let pair = Some((lower, upper));
        if self.pair != pair {
            *self = Self { pair, ticks: 0 };
        }
        self.ticks += 1;
        if self.ticks == CAPSID_LIFT_TICKS {
            self.ticks = 0;
            return true;
        }
        false
    }
}

fn tick_capsid_lift(
    world: World<'_>,
    rise: &mut CapsidRise,
    (lower_pos, lower, source): (Pos, &EntitySnapshot, &Capsid),
    (upper_pos, upper_state): (Pos, u32),
) {
    let Some(upper) = world
        .entity_snapshot(upper_pos)
        .filter(|upper| upper.state == upper_state)
    else {
        *rise = CapsidRise::default();
        return;
    };
    if !rise.attempt(lower.incarnation, upper.incarnation) {
        return;
    }
    let _outcome = offer_capsid(world, (lower_pos, lower, source), (upper_pos, &upper));
}

/// Only a verified receiver refusal permits a separate Eye hatch.
/// Unknown components, malformed counts and lost comparisons must retry.
fn settle_capsid_offer(
    source: &Capsid,
    destination: &Capsid,
    inspect: impl Fn(&[u8]) -> Option<(u32, u32)>,
    matches: impl FnOnce(&[u8], &[u8]) -> Option<bool>,
    commit: impl FnOnce(Capsid, Capsid) -> bool,
) -> Result<bool, ()> {
    let checked = |cell: &Capsid| {
        let item = cell.stack.as_ref()?;
        cell.item_id()?;
        let bytes = fastnbt::to_bytes(item).ok()?;
        let (count, maximum) = inspect(&bytes)?;
        let limit = maximum.min(64);
        if !(1..=limit).contains(&count)
            || item.get("count") != Some(&Value::Int(i32::try_from(count).ok()?))
        {
            return None;
        }
        Some((bytes, count, limit))
    };
    let (bytes, count, limit) = checked(source).ok_or(())?;
    if destination.stack.is_some() {
        let (existing, held, upper_limit) = checked(destination).ok_or(())?;
        if source.item_id() != destination.item_id() {
            return Ok(false);
        }
        if !matches(&bytes, &existing).ok_or(())? {
            return Ok(false);
        }
        if limit != upper_limit {
            return Err(());
        }
        if count.checked_add(held).ok_or(())? > limit {
            return Ok(false);
        }
    }
    // Native components have already matched. lift_into additionally
    // rejects unequal opaque saved payloads, which are never discarded.
    let (cleared, received) = source.lift_into(destination, limit, |_| true).ok_or(())?;
    commit(cleared, received).then_some(true).ok_or(())
}

fn offer_capsid(
    world: World<'_>,
    (lower_pos, lower, source): (Pos, &EntitySnapshot, &Capsid),
    (upper_pos, upper): (Pos, &EntitySnapshot),
) -> Result<bool, ()> {
    if lower.incarnation == 0 || upper.incarnation == 0 {
        return Err(());
    }
    let destination = fastnbt::from_bytes::<Capsid>(&upper.nbt).map_err(|_| ())?;
    let items = stacks::require().map_err(|_| ())?;
    let cas = multi_entity_cas::require().map_err(|_| ())?;
    settle_capsid_offer(
        source,
        &destination,
        |bytes| items.info(bytes).map(|info| (info.count, info.max_count)),
        |a, b| items.matches_components(a, b, true, true),
        |cleared, mut received| {
            if !received.bind_current_stack() {
                return false;
            }
            let (Some(debit), Some(credit)) =
                (cleared.replacement(lower), received.replacement(upper))
            else {
                return false;
            };
            // One durable decision owns the entire tagged stack; never clear the
            // lower cell or insert into the upper separately if this rejects.
            cas.compare(
                world,
                &[
                    Participant {
                        position: lower_pos,
                        expected: lower,
                        replacement: &debit,
                    },
                    Participant {
                        position: upper_pos,
                        expected: upper,
                        replacement: &credit,
                    },
                ],
            )
        },
    )
}

fn is_furnace(selector: &str) -> bool {
    matches!(
        selector.split('[').next(),
        Some("minecraft:furnace" | "minecraft:smoker" | "minecraft:blast_furnace")
    )
}

/// Only a readable, nonempty simulation remainder proves a refusal.
/// A rejected transaction must leave the upper offer eligible for retry.
fn settle_furnace_offer(
    remainder: Option<&[u8]>,
    commit: impl FnOnce() -> bool,
) -> Result<bool, ()> {
    if !remainder.ok_or(())?.is_empty() {
        return Ok(false);
    }
    commit().then_some(true).ok_or(())
}

/// The Capsid requests the furnace's UP input, even though it sits below it.
/// Settle the entire marked stack and its source debit in one journal decision.
fn offer_furnace(
    world: World<'_>,
    (pos, lower, source): (Pos, &EntitySnapshot, &Capsid),
    (above, state): (Pos, u32),
) -> Result<bool, ()> {
    const UP: u8 = 1;
    let (Some(stack), Ok(containers), Ok(atomic)) = (
        source
            .stack
            .as_ref()
            .and_then(|n| fastnbt::to_bytes(n).ok()),
        containers::require(),
        containers::require_ticking_mixed_item_transfer(),
    ) else {
        return Err(());
    };
    let input = containers.at(world, above, UP).ok_or(())?;
    if input.slots() != Some(1) {
        return Err(());
    }
    let expected = input.stack(0).unwrap_or_default();
    settle_furnace_offer(input.insert(0, &stack, true).as_deref(), || {
        let cleared = Capsid {
            scare: source.scare,
            ..Capsid::default()
        };
        let Some(debit) = cleared.replacement(lower) else {
            return false;
        };
        atomic.compare(
            &input,
            0,
            state,
            &expected,
            &stack,
            true,
            &[Participant {
                position: pos,
                expected: lower,
                replacement: &debit,
            }],
        )
    })
}

pub fn tick(world: World<'_>, events: &[ContentEvent]) {
    let Ok(c) = content::require() else { return };
    tick_beaks(world, events, c);
    tick_decay(world, c);
    if events.is_empty() && !HAS_LOADED.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut positions = {
        let mut map = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        if events.is_empty() && !map.contains_key(&world.id()) {
            HAS_LOADED.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
            return;
        }
        let removed = map.remove(&world.id()).unwrap_or_default();
        HAS_LOADED.store(!map.is_empty(), std::sync::atomic::Ordering::Relaxed);
        removed
    };
    for event in events {
        if event.reason != content::UNLOADED && is_block(c, event.state, CAPSID) {
            positions.entry(event.position).or_default();
        } else {
            positions.remove(&event.position);
        }
    }
    for (&pos, track) in &mut positions {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            *track = CapsidTrack::default();
            continue;
        };
        if !is_block(c, snapshot.state, CAPSID) {
            *track = CapsidTrack::default();
            continue;
        }
        let Ok(mut data) = fastnbt::from_bytes::<Capsid>(&snapshot.nbt) else {
            *track = CapsidTrack::default();
            continue;
        };
        if data.item_id().is_none() {
            *track = CapsidTrack::default();
            continue;
        }
        let above = Pos {
            y: pos.y + 1,
            ..pos
        };
        let mut state = [0];
        if !world.read(&[above], &mut state) {
            *track = CapsidTrack::default();
            continue;
        }
        if eye_rod::tick(world, c, track, (pos, &snapshot, &data), (above, state[0])) {
            continue;
        }
        track.eye = eye_rod::Phase::default();
        let rise = &mut track.rise;
        if is_block(c, state[0], CAPSID) {
            tick_capsid_lift(world, rise, (pos, &snapshot, &data), (above, state[0]));
            // A successful lift already invalidated the original lower snapshot.
            if let Some(after) = data.interrupted_recipe(&snapshot) {
                world.compare_entity(pos, &snapshot, &after);
            }
            continue;
        }
        let migrating = data.capsid_recipe.is_none();
        if migrating {
            let legacy = data.stack.as_ref().and_then(legacy_capsid_recipe);
            if !data.bind_current_stack() {
                continue;
            }
            let planned = data
                .capsid_recipe
                .as_ref()
                .and_then(|binding| binding.recipe.as_ref())
                .map(|recipe| (recipe.result.as_str(), recipe.count, recipe.duration));
            if legacy.map(|(result, duration)| (result, 1, duration)) != planned {
                data.transform = 0;
            }
        }
        let selected = data
            .capsid_recipe
            .as_ref()
            .and_then(|binding| binding.recipe.as_ref())
            .filter(|recipe| {
                data.item_id()
                    .is_some_and(|item| recipe.still_matches(item))
            });
        let Some(recipe) = selected else {
            if migrating || data.transform != 0 {
                data.transform = 0;
                if let Some(after) = data.replacement(&snapshot) {
                    world.compare_entity(pos, &snapshot, &after);
                }
            } else if let Some(name) = c.describe_state(state[0]) {
                if is_furnace(&name) {
                    if rise.advance(snapshot.incarnation, UpperReceiver::Furnace) {
                        let _outcome =
                            offer_furnace(world, (pos, &snapshot, &data), (above, state[0]));
                    }
                    continue;
                }
                if passive_lift::single_inventory(&name) {
                    passive_lift::tick(world, rise, (pos, &snapshot, &data), (above, state[0]));
                    continue;
                }
            }
            *rise = CapsidRise::default();
            continue;
        };
        // Non-Capsid receivers cannot interrupt the source's active recipe.
        *rise = CapsidRise::default();
        // The source converts only when transformTime exceeds its effective duration.
        if !data.ready(recipe.duration) {
            let play_scare = data.advance_transform(
                || super::config::seasons().april_fools,
                || super::random(CAPSID_SCARE_ROLL),
            );
            if let Some(after) = data.replacement(&snapshot)
                && world.compare_entity(pos, &snapshot, &after)
                && play_scare
                && let Ok(fx) = effects::require()
            {
                // A stale cell edit must not publish a sound for a transition that did not commit.
                fx.play_sound(
                    world,
                    center(pos),
                    CAPSID_SCARE_SOUND,
                    effects::SOUND_BLOCKS,
                    1.,
                    1.,
                );
            }
            continue;
        }
        let Some((mut converted, remainder)) = data.conversion(&recipe.result, recipe.count) else {
            continue;
        };
        // Java assigns a new lastRecipe through setItem after replacing the contents.
        // Don't mutate the input cell or output item if the resource view isn't ready.
        if !converted.bind_current_stack() {
            continue;
        }
        let Some(raw_result) = converted
            .stack
            .as_ref()
            .and_then(|v| fastnbt::to_bytes(v).ok())
        else {
            continue;
        };
        if !stacks::require().is_ok_and(|items| {
            items.info(&raw_result).is_some_and(|output| {
                output.count == recipe.count as u32 && output.count <= output.max_count
            })
        }) {
            continue;
        }
        let Some(after) = converted.replacement(&snapshot) else {
            continue;
        };
        let output = if let Some(remainder) = remainder {
            let (Ok(output), Ok(stack)) = (
                block_output::require_positioned(),
                fastnbt::to_bytes(&remainder),
            ) else {
                continue;
            };
            Some((output, stack))
        } else {
            None
        };
        commit_capsid_conversion(
            output,
            || world.random_double(),
            || world.compare_entity(pos, &snapshot, &after),
            |(output, stack), motion| {
                // The exact cell and its tagged remainder share one durable decision.
                output.item(
                    world,
                    BlockEntityEdit {
                        position: pos,
                        expected: &snapshot,
                        replacement: &after,
                    },
                    &stack,
                    center(pos),
                    motion,
                )
            },
        );
    }
    if !positions.is_empty() {
        LOADED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(world.id(), positions);
        HAS_LOADED.store(true, std::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(test)]
mod capsid_conservation_tests {
    use super::*;

    fn input(count: i32) -> Capsid {
        Capsid {
            stack: Some(super::super::MobNbt::from([
                (
                    "id".into(),
                    Value::String("alexsmobs:mosquito_larva".into()),
                ),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(HashMap::from([(
                        "minecraft:custom_data".into(),
                        Value::Compound(HashMap::from([
                            ("CapsidProbe".into(), Value::Int(61)),
                            ("Nested".into(), Value::String("kept".into())),
                        ])),
                    )])),
                ),
            ])),
            transform: 121,
            ..Capsid::default()
        }
    }

    #[test]
    fn upper_capsid_interrupts_recipe_without_clearing_scare_or_selection() {
        let mut cell = input(2);
        cell.scare = true;
        cell.capsid_recipe = Some(Default::default());
        let before = EntitySnapshot {
            state: 1,
            incarnation: 7,
            nbt: fastnbt::to_bytes(&cell).unwrap(),
        };
        let after = cell.interrupted_recipe(&before).unwrap();
        let mut saved: Capsid = fastnbt::from_bytes(&after).unwrap();
        assert_eq!(saved.stack, input(2).stack);
        assert_eq!(saved.capsid_recipe, Some(Default::default()));
        assert!(saved.scare);
        assert_eq!(saved.transform, 0);
        assert!(saved.interrupted_recipe(&before).is_none());
        for _ in 0..160 {
            assert!(!saved.ready(120));
            saved.advance_transform(|| false, || 99);
        }
        assert!(!saved.ready(120));
        saved.advance_transform(|| false, || 99);
        assert!(saved.ready(120));
    }

    #[test]
    fn manual_growth_keeps_selection_and_progress_without_resource_lookup() {
        let selected = serde_json::from_value(serde_json::json!({
            "recipe": {
                "input": "alexsmobs:mosquito_larva", "tag": false,
                "result": "alexsmobs:mysterious_worm", "count": 1, "duration": 120
            }
        }))
        .unwrap();
        for binding in [Some(selected), Some(Default::default()), None] {
            let mut cell = input(1);
            cell.capsid_recipe = binding.clone();
            cell.scare = true;
            assert_eq!(cell.manual_insert(input(1).stack.unwrap(), 64), Some(true));
            assert_eq!(cell.stack, input(2).stack);
            assert_eq!(cell.capsid_recipe, binding);
            assert_eq!(cell.transform, 121);
            assert!(cell.scare);
        }
    }

    #[test]
    fn scare_gates_only_the_second_active_tick_and_preserves_the_long_recipe_deadline() {
        let mut short = Capsid::default();
        assert!(!short.advance_transform(|| panic!("first tick"), || panic!("first tick")));
        assert_eq!(short.transform, 1);
        assert!(short.advance_transform(|| true, || panic!("forced mode does not roll")));
        assert_eq!(short.transform, 2);
        assert!(!short.advance_transform(|| panic!("third tick"), || panic!("third tick")));
        for (tick, ready_short, ready_long) in [
            (121, false, false),
            (160, false, false),
            (161, true, false),
            (200, true, false),
            (201, true, true),
        ] {
            short.transform = tick;
            assert_eq!(short.ready(120), ready_short);
            assert_eq!(short.ready(200), ready_long);
        }
    }

    #[test]
    fn scare_random_control_and_saved_timer_compatibility() {
        let mut false_draw = input(2);
        false_draw.transform = 1;
        assert!(!false_draw.advance_transform(|| false, || 99));
        assert!(!false_draw.scare);
        let old_shape: super::super::MobNbt =
            fastnbt::from_bytes(&fastnbt::to_bytes(&false_draw).unwrap()).unwrap();
        assert!(!old_shape.contains_key("scare"));
        let mut one_in_a_hundred = input(2);
        one_in_a_hundred.transform = 1;
        assert!(one_in_a_hundred.advance_transform(|| false, || 0));
        let mut resumed: Capsid =
            fastnbt::from_bytes(&fastnbt::to_bytes(&one_in_a_hundred).unwrap()).unwrap();
        assert_eq!(resumed.transform, 2);
        assert!(resumed.scare);
        resumed.transform = 121;
        assert!(false_draw.ready(1));
        false_draw.transform = 121;
        assert!(false_draw.ready(120));
        assert!(!resumed.ready(120));
        let (converted, _remainder) = resumed.conversion("alexsmobs:mysterious_worm", 1).unwrap();
        assert!(!converted.scare);
        assert_eq!(converted.transform, 0);
    }

    #[test]
    fn automation_admits_the_last_matching_unit_without_changing_manual_rules() {
        let offered = input(1).stack.unwrap();
        let mut target = input(2);
        assert!(!target.insert(offered.clone(), 3));
        assert_eq!(target.stack, input(2).stack);
        let admitted = plan_capsid_intake(&target, offered.clone(), 3, |_| true).unwrap();
        assert_eq!(admitted.stack, input(3).stack);
        assert_eq!(admitted.transform, target.transform);
        assert!(plan_capsid_intake(&admitted, offered.clone(), 3, |_| true).is_none());
        assert!(plan_capsid_intake(&target, offered.clone(), 3, |_| false).is_none());

        let mut different = offered;
        different.insert("unmatched".into(), Value::Int(1));
        assert!(plan_capsid_intake(&target, different, 3, |_| true).is_none());
        assert!(plan_capsid_intake(&target, input(2).stack.unwrap(), 4, |_| true).is_none());
        assert_eq!(target.stack, input(2).stack);
    }

    #[test]
    fn stacked_offer_distinguishes_refusal_from_uncertain_settlement() {
        let inspect = |bytes: &[u8]| {
            let item = fastnbt::from_bytes::<super::super::MobNbt>(bytes).ok()?;
            let Value::Int(count) = item.get("count")? else {
                return None;
            };
            Some((u32::try_from(*count).ok()?, 3))
        };
        let source = input(2);
        let target = input(1);
        let never = |_: Capsid, _: Capsid| panic!("unexpected payment");
        let result = settle_capsid_offer(
            &source,
            &target,
            inspect,
            |_, _| Some(true),
            |cleared, received| {
                assert!(cleared.stack.is_none());
                assert_eq!(received.stack, input(3).stack);
                assert_eq!(received.transform, target.transform);
                true
            },
        );
        assert_eq!(result, Ok(true));
        assert_eq!(
            settle_capsid_offer(&source, &input(2), inspect, |_, _| Some(true), never),
            Ok(false)
        );
        let mut different = input(1);
        different
            .stack
            .as_mut()
            .unwrap()
            .insert("components".into(), Value::Compound(HashMap::new()));
        assert_eq!(
            settle_capsid_offer(&source, &different, inspect, |_, _| Some(false), never),
            Ok(false)
        );
        assert_eq!(
            settle_capsid_offer(&source, &different, inspect, |_, _| Some(true), never),
            Err(())
        );
        assert_eq!(
            settle_capsid_offer(&source, &target, inspect, |_, _| None, never),
            Err(())
        );
        assert_eq!(
            settle_capsid_offer(&source, &target, inspect, |_, _| Some(true), |_, _| false),
            Err(())
        );
        assert_eq!(
            settle_capsid_offer(&source, &input(0), inspect, |_, _| Some(true), never),
            Err(())
        );
        assert_eq!(
            settle_capsid_offer(&source, &target, |_| None, |_, _| Some(true), never),
            Err(())
        );
        assert_eq!(source.stack, input(2).stack);
        assert_eq!(target.stack, input(1).stack);
    }

    #[test]
    fn stacked_offer_moves_an_exact_marked_stack_to_an_empty_receiver() {
        let source = input(2);
        assert_eq!(
            settle_capsid_offer(
                &source,
                &Capsid::default(),
                |_| Some((2, 64)),
                |_, _| panic!("empty receiver"),
                |cleared, received| {
                    assert!(cleared.stack.is_none());
                    assert_eq!(received.stack, source.stack);
                    true
                },
            ),
            Ok(true)
        );
    }

    #[test]
    fn furnace_refusal_is_distinct_from_unavailable_or_stale_payment() {
        assert_eq!(settle_furnace_offer(None, || panic!("unreadable")), Err(()));
        assert_eq!(
            settle_furnace_offer(Some(&[1]), || panic!("partial fit")),
            Ok(false)
        );
        assert_eq!(settle_furnace_offer(Some(&[]), || false), Err(()));
        assert_eq!(settle_furnace_offer(Some(&[]), || true), Ok(true));
    }

    #[test]
    fn only_native_furnace_family_states_use_the_single_up_input() {
        assert!(is_furnace("minecraft:furnace[facing=north,lit=false]"));
        assert!(is_furnace("minecraft:blast_furnace[facing=east,lit=true]"));
        assert!(is_furnace("minecraft:smoker"));
        assert!(!is_furnace("example:furnace"));
        assert!(!is_furnace("minecraft:hopper"));
    }

    #[test]
    fn lift_attempts_after_twenty_full_rise_ticks_and_resets_after_a_refusal() {
        let mut rise = CapsidRise::default();
        let mut java_progress = 0.0_f32;
        for _ in 0..(CAPSID_LIFT_TICKS - 1) {
            assert!(java_progress < 1.0);
            assert!(!rise.attempt(11, 22));
            java_progress += 0.05;
        }
        assert!(java_progress >= 1.0);
        assert!(rise.attempt(11, 22));
        for _ in 0..(CAPSID_LIFT_TICKS - 1) {
            assert!(!rise.attempt(11, 22));
        }
        assert!(rise.attempt(11, 22));
    }

    #[test]
    fn switching_between_a_managed_capsid_and_a_furnace_starts_a_new_rise() {
        let mut rise = CapsidRise::default();
        for _ in 0..CAPSID_LIFT_TICKS - 1 {
            assert!(!rise.attempt(11, 22));
        }
        for _ in 0..CAPSID_LIFT_TICKS - 1 {
            assert!(!rise.advance(11, UpperReceiver::Furnace));
        }
        assert!(rise.advance(11, UpperReceiver::Furnace));
        assert!(!rise.attempt(11, 22));
    }

    #[test]
    fn a_new_cell_incarnation_or_invalid_pair_cannot_inherit_a_ready_lift() {
        for replacement in [(12, 22), (11, 23), (0, 22), (11, 0)] {
            let mut rise = CapsidRise::default();
            for _ in 0..(CAPSID_LIFT_TICKS - 1) {
                assert!(!rise.attempt(11, 22));
            }
            assert!(!rise.attempt(replacement.0, replacement.1));
            if replacement.0 == 0 || replacement.1 == 0 {
                assert!(!rise.attempt(11, 22));
            }
        }
    }

    #[test]
    fn empty_lift_moves_the_entire_tagged_stack_and_rejects_invalid_inputs() {
        let source = input(64);
        let (lower, upper) = source
            .lift_into(&Capsid::default(), 64, |_| {
                panic!("empty upper needs no comparison")
            })
            .unwrap();
        assert!(lower.stack.is_none());
        assert_eq!(lower.transform, 0);
        assert_eq!(upper.stack, source.stack);
        assert_eq!(upper.transform, 0);
        assert!(upper.capsid_recipe.is_none());
        assert!(source.lift_into(&Capsid::default(), 63, |_| true).is_none());
        assert!(
            input(65)
                .lift_into(&Capsid::default(), 127, |_| true)
                .is_none()
        );
        assert!(
            input(-1)
                .lift_into(&Capsid::default(), 64, |_| true)
                .is_none()
        );
        let mut malformed = input(2);
        malformed
            .stack
            .as_mut()
            .unwrap()
            .insert("count".into(), Value::Byte(2));
        assert!(
            malformed
                .lift_into(&Capsid::default(), 64, |_| true)
                .is_none()
        );
    }

    #[test]
    fn occupied_lift_fills_the_remaining_space_without_restarting_the_upper() {
        let source = input(2);
        let mut target = input(1);
        target.transform = 77;
        let (cleared, received) = source
            .lift_into(&target, 3, |existing| {
                Some(existing) == target.stack.as_ref()
            })
            .unwrap();
        assert!(cleared.stack.is_none());
        assert_eq!(received.stack, input(3).stack);
        assert_eq!(received.transform, 77);
        assert_eq!(source.stack, input(2).stack);
        assert_eq!(target.stack, input(1).stack);
        assert!(
            source
                .lift_into(&target, 2, |_| panic!("no partial transfer"))
                .is_none()
        );
        assert!(source.lift_into(&target, 3, |_| false).is_none());
    }

    #[test]
    fn occupied_lift_requires_same_item_and_complete_saved_payload() {
        let source = input(2);
        let mut different = input(1);
        different
            .stack
            .as_mut()
            .unwrap()
            .insert("components".into(), Value::Compound(HashMap::new()));
        assert!(
            source
                .lift_into(&different, 64, |_| panic!("different saved tags"))
                .is_none()
        );
        let mut other_item = input(1);
        other_item
            .stack
            .as_mut()
            .unwrap()
            .insert("id".into(), Value::String("minecraft:cod".into()));
        assert!(
            source
                .lift_into(&other_item, 64, |_| panic!("different item IDs"))
                .is_none()
        );
    }

    #[test]
    fn positioned_remainder_draws_x_then_z_with_the_java_constructor_bounds() {
        let highest = f64::from_bits(1.0_f64.to_bits() - 1);
        let mut samples = [0.0, highest].into_iter();
        assert!(commit_capsid_conversion(
            Some("unchanged-tagged-stack"),
            || samples.next(),
            || panic!("positioned output must not also write the cell independently"),
            |stack, [x, y, z]| {
                assert_eq!(stack, "unchanged-tagged-stack");
                assert_eq!(x.to_bits(), (-0.1_f64).to_bits());
                assert_eq!(y.to_bits(), 0.2_f64.to_bits());
                assert!((0.0..0.1).contains(&z));
                assert_eq!(z.to_bits(), (highest * 0.2 - 0.1).to_bits());
                true
            },
        ));
        assert!(samples.next().is_none());
    }

    #[test]
    fn one_item_conversion_writes_the_cell_without_drawing_or_publishing() {
        let (_converted, remainder) = input(1).conversion("alexsmobs:mysterious_worm", 1).unwrap();
        let writes = std::cell::Cell::new(0);
        assert!(commit_capsid_conversion(
            remainder,
            || panic!("no remainder must not consume random draws"),
            || {
                writes.set(writes.get() + 1);
                true
            },
            |_, _| panic!("no remainder must not request an item spawn"),
        ));
        assert_eq!(writes.get(), 1);
    }

    #[test]
    fn rejected_publication_does_not_fall_back_to_a_cell_write_or_retry_in_place() {
        let attempts = std::cell::Cell::new(0);
        let mut samples = [0.25, 0.75, 0.5].into_iter();
        assert!(!commit_capsid_conversion(
            Some(1),
            || samples.next(),
            || panic!("a rejected positioned output must not debit the slot separately"),
            |original_count, [x, y, z]| {
                attempts.set(attempts.get() + 1);
                assert_eq!(original_count, 1);
                assert!((-0.1..0.0).contains(&x));
                assert_eq!(y.to_bits(), 0.2_f64.to_bits());
                assert!((0.0..0.1).contains(&z));
                false
            },
        ));
        assert_eq!(attempts.get(), 1);
        assert_eq!(samples.next().map(f64::to_bits), Some(0.5_f64.to_bits()));
    }

    #[test]
    fn unavailable_randomness_leaves_both_outputs_unattempted() {
        let mut samples = [0.25].into_iter();
        assert!(!commit_capsid_conversion(
            Some(1),
            || samples.next(),
            || panic!("no valid motion must not debit the slot"),
            |_, _| panic!("no valid motion must not request an item spawn"),
        ));
    }

    #[test]
    fn conversion_keeps_all_components_on_the_original_remainder_only() {
        let original = input(3);
        let (converted, remainder) = original.conversion("alexsmobs:mysterious_worm", 1).unwrap();
        assert_eq!(converted.transform, 0);
        assert_eq!(
            converted.stack.unwrap(),
            super::super::MobNbt::from([
                (
                    "id".into(),
                    Value::String("alexsmobs:mysterious_worm".into())
                ),
                ("count".into(), Value::Int(1)),
            ])
        );
        let mut expected = original.stack.unwrap();
        expected.insert("count".into(), Value::Int(2));
        assert_eq!(remainder, Some(expected));
    }

    #[test]
    fn single_units_have_no_ground_output_and_malformed_counts_are_refused() {
        let (converted, remainder) = input(1).conversion("alexsmobs:mysterious_worm", 1).unwrap();
        assert_eq!(converted.stack.unwrap().get("count"), Some(&Value::Int(1)));
        assert!(remainder.is_none());
        assert!(
            input(0)
                .conversion("alexsmobs:mysterious_worm", 1)
                .is_none()
        );
        assert!(
            input(1)
                .conversion("alexsmobs:mysterious_worm", 2)
                .is_none()
        );
        let mut bad = input(1);
        bad.stack
            .as_mut()
            .unwrap()
            .insert("count".into(), Value::Byte(1));
        assert!(bad.conversion("alexsmobs:mysterious_worm", 1).is_none());
    }
}
