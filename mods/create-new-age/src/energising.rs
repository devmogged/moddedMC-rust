//! Energiser storage, kinetic consumer and standalone transported-stack recipes.
use crate::machines::{FACES, face_axis, look_face, orientation, relative};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, CollisionContext},
    block_displays::{self, BlockDisplay, BlockDisplays},
    block_physics::{self, BlockPhysics},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, Place, Placement, ShapeBox, State, World,
    },
    effects::{self, Effects},
    services::create_assembly::{self, Assemblies},
    services::create_kinetics::{self, Drive, Kinetics},
    services::create_transport::{self, Offer, Proposal, Transport},
    services::item_energy::{self, Energy, ItemEnergy},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};
type Tag = HashMap<String, Value>;
const IDS: [&str; 3] = [
    "basic_energiser",
    "advanced_energiser",
    "reinforced_energiser",
];
const NAMES: [&str; 3] = [
    "Basic Energiser",
    "Advanced Energiser",
    "Reinforced Energiser",
];
const CAPS: [i64; 3] = [10000, 100000, 1000000];
const IMPACTS: [f32; 3] = [4., 8., 32.];
// Create 6.0.10 AllShapes.CASING_14PX faces DOWN: two pixels of clearance below.
const PLAYER_SHAPE: CollisionBox = CollisionBox {
    min: [0., 2. / 16., 0.],
    max: [1., 1., 1.],
};
// MECHANICAL_PROCESSOR_SHAPE: full block minus the central 8x16x8 shaft.
const PROCESSOR_SHAPE: [CollisionBox; 4] = [
    CollisionBox {
        min: [0., 0., 0.],
        max: [0.25, 1., 1.],
    },
    CollisionBox {
        min: [0.75, 0., 0.],
        max: [1., 1., 1.],
    },
    CollisionBox {
        min: [0.25, 0., 0.],
        max: [0.75, 1., 0.25],
    },
    CollisionBox {
        min: [0.25, 0., 0.75],
        max: [0.75, 1., 1.],
    },
];

unsafe extern "C" fn energiser_collision(
    context: *const CollisionContext,
    out: *mut CollisionBox,
    capacity: usize,
) -> usize {
    // SAFETY: the host lends the context and a writable buffer for this callback.
    if capacity == 0
        || out.is_null()
        || !unsafe { context.as_ref() }.is_some_and(|ctx| ctx.is_player)
    {
        return usize::MAX;
    }
    // SAFETY: the host's output buffer is non-null and has room for one box.
    unsafe { out.write(PLAYER_SHAPE) };
    1
}
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();
static TRANSPORT: OnceLock<Transport> = OnceLock::new();
static ASSEMBLIES: OnceLock<Assemblies> = OnceLock::new();
const ASSEMBLY_PROCESSOR: &str = "create_new_age:energising";
static ADDITIONS_ENERGY: OnceLock<Option<ItemEnergy>> = OnceLock::new();
static RS_ENERGY: OnceLock<Option<ItemEnergy>> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static BLOCK_DISPLAYS: OnceLock<BlockDisplays> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
const HELD_INPUT: &str = "HeldRecipeInput";
const HELD_RECIPE: &str = "HeldRecipeId";
const HELD_REFRESH: &str = "HeldRecipeRefresh";
#[derive(Clone, Copy, PartialEq, Eq)]
struct Kind {
    tier: usize,
    face: u8,
}
impl Kind {
    fn selector(self) -> String {
        format!(
            "create_new_age:{}[facing={}]",
            IDS[self.tier], FACES[self.face as usize]
        )
    }
    fn drive(self) -> Drive {
        Drive::consumer(
            face_axis(self.face),
            (1 << self.face) | (1 << (self.face ^ 1)),
            IMPACTS[self.tier],
        )
    }
}
fn kind(content: Content, state: u32) -> Option<Kind> {
    static STATES: OnceLock<HashMap<u32, Kind>> = OnceLock::new();
    STATES
        .get_or_init(|| {
            (0..3)
                .flat_map(|tier| (2..6).map(move |face| Kind { tier, face }))
                .filter_map(|k| content.state(&k.selector()).map(|s| (s, k)))
                .collect()
        })
        .get(&state)
        .copied()
}
pub fn is_block(content: Content, state: u32) -> bool {
    kind(content, state).is_some()
}

/// HorizontalKineticBlock rotates only about the vertical axis.
pub fn wrench(content: Content, world: World<'_>, pos: Pos, face: u8) -> Option<bool> {
    let snapshot = world.entity_snapshot(pos)?;
    let mut k = kind(content, snapshot.state)?;
    if face >= 6 {
        return None;
    }
    if face >= 2 {
        return Some(false);
    }
    k.face = crate::thermal_model::wrench_facing(k.face, face)?;
    let state = content.state(&k.selector())?;
    if world.can_survive(pos, state) != Some(true) {
        return None;
    }
    world
        .compare_replace_entity(pos, &snapshot, state, Some(&snapshot.nbt))
        .then_some(true)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    content::require()?.require_state_shapes()?;
    let _ = KINETICS.set(create_kinetics::require()?);
    let _ = TRANSPORT.set(create_transport::require()?);
    let _ = ASSEMBLIES.set(create_assembly::require()?);
    let _ = EFFECTS.set(effects::require()?);
    let _ = BLOCK_DISPLAYS.set(block_displays::require()?);
    let _ = PHYSICS.set(block_physics::require()?);
    moddedmc_api::resources::require()?;
    moddedmc_api::tags::require()?;
    Ok(())
}
pub fn register(
    content: Content,
    registry: &mut Registry<'_>,
    placement: Place,
) -> Result<(), RegistrationError> {
    let _ = CONTENT.set(content);
    let transport = TRANSPORT
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let physics = PHYSICS.get().ok_or(RegistrationError::InvalidDefinition)?;
    if !ASSEMBLIES
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .declare(ASSEMBLY_PROCESSOR)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    for tier in 0..3 {
        let id = format!("create_new_age:{}", IDS[tier]);
        let model = format!("create_new_age:block/{}", IDS[tier]);
        let item = format!("create_new_age:item/{}", IDS[tier]);
        let props = [2, 3, 4, 5].map(|f| format!("facing={}", FACES[f]));
        let shape = [ShapeBox {
            min: [0, 2, 0],
            max: [16, 16, 16],
        }];
        let states: Vec<_> = props
            .iter()
            .enumerate()
            .map(|(i, p)| State {
                properties: p,
                physical: "minecraft:iron_block",
                model: &model,
                rotating_model: "create:block/shaft",
                x: 0,
                y: [0, 180, 270, 90][i],
                orientation: orientation(face_axis(i as u8 + 2)),
                shape: &shape,
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id: &id,
                display_name: NAMES[tier],
                entity: &id,
                item_model: &item,
                states: &states,
            },
            Some(placement),
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: Some(2.5),
                map_color: None,
            },
        )?;
        // Released EnergiserBlock uses strength(2.5F, 1.0F).
        physics.set(registry, &id, 2.5, 1.0, true, "minecraft:iron_block")?;
        for face in 2..6 {
            let selector = Kind { tier, face }.selector();
            content.set_state_shapes(
                registry,
                &selector,
                &PROCESSOR_SHAPE,
                &PROCESSOR_SHAPE,
                Some(energiser_collision),
            )?;
            if !transport.declare_state(&selector, process_transport) {
                return Err(RegistrationError::InvalidDefinition);
            }
        }
    }
    Ok(())
}
pub fn place(content: Content, context: Placement<'_>) -> Option<u32> {
    let kinetics = *KINETICS.get()?;
    let mut k = kind(content, context.state)?;
    let mut preferred = None;
    for f in 2..6 {
        if kinetics.shaft_faces(context.world, relative(context.position, f)) & (1 << (f ^ 1)) == 0
        {
            continue;
        }
        if preferred.is_some_and(|p| face_axis(p) != face_axis(f)) {
            preferred = None;
            break;
        }
        preferred = Some(f);
    }
    k.face = preferred.unwrap_or_else(|| look_face(context.yaw, 0.) ^ 1);
    content.state(&k.selector())
}
fn long(tag: &Tag, key: &str) -> i64 {
    match tag.get(key) {
        Some(Value::Long(n)) => *n,
        _ => 0,
    }
}

fn take_completion(tag: &mut Tag) -> bool {
    let pending = matches!(tag.get("shouldCreateParticles"), Some(Value::Byte(n)) if *n != 0);
    if pending {
        tag.insert("shouldCreateParticles".into(), Value::Byte(0));
    }
    pending
}

fn completion(world: World<'_>, pos: Pos) {
    let Some(&effects) = EFFECTS.get() else {
        return;
    };
    let center = [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) - 1.4,
        f64::from(pos.z) + 0.5,
    ];
    for _ in 0..6 {
        let p = [
            center[0] + (rand::random::<f64>() - 0.5) * 0.4,
            center[1] + (rand::random::<f64>() - 0.5) * 0.4,
            center[2] + (rand::random::<f64>() - 0.5) * 0.4,
        ];
        // A zero-count vanilla packet describes a single directed particle.
        effects.particles(world, "minecraft:glow", p, [0.0, 0.5, 0.0], 1.0, 0);
    }
    effects.play_sound(
        world,
        center,
        "minecraft:entity.ender_eye.death",
        effects::SOUND_BLOCKS,
        0.3,
        2.0,
    );
}
pub(crate) fn transfer_energy(
    content: Content,
    world: World<'_>,
    pos: Pos,
    amount: i64,
    receive: bool,
    simulate: bool,
) -> i64 {
    let Some(s) = world.entity_snapshot(pos) else {
        return 0;
    };
    let Some(k) = kind(content, s.state) else {
        return 0;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&s.nbt) else {
        return 0;
    };
    let stored = long(&tag, "Energy").clamp(0, CAPS[k.tier]);
    let n = amount.clamp(
        0,
        if receive {
            CAPS[k.tier] - stored
        } else {
            stored
        },
    );
    if n == 0 || simulate {
        return n;
    }
    tag.insert(
        "Energy".into(),
        Value::Long(if receive { stored + n } else { stored - n }),
    );
    if fastnbt::to_bytes(&tag).is_ok_and(|b| world.compare_entity(pos, &s, &b)) {
        n
    } else {
        0
    }
}
// Source converts the configured strength to int before multiplying truncated RPM/10.
fn rate(tier: usize, rpm: f32, multiplier: f64) -> i64 {
    let strength = (4_f64.powi(tier as i32 + 1) * multiplier) as i32;
    i64::from(strength).saturating_mul((f64::from(rpm) * 0.1).abs() as i64)
}
#[derive(Default, Clone, Copy)]
struct HeldTimeout(u8);

impl HeldTimeout {
    fn tick(&mut self, needed: i64) -> bool {
        if needed <= 0 {
            return false;
        }
        self.0 = self.0.saturating_sub(1);
        self.0 == 0
    }
}

fn progress(
    stored: i64,
    charged: i64,
    needed: i64,
    budget: i64,
    cap: i64,
    held: bool,
    capacitor_mode: bool,
) -> (i64, i64, i64) {
    if needed <= 0 {
        return (stored, charged, needed);
    }
    if !held {
        // In capacitor mode, charged describes energy already inside the
        // transported item, not a reservation owned by this block.
        let refund = if capacitor_mode { 0 } else { charged };
        return (stored.saturating_add(refund).clamp(0, cap), 0, 0);
    }
    // The release's tick skips extraction in capacitor mode: only the held
    // item callback may move energy into that item's storage.
    if capacitor_mode {
        return (stored, charged, needed);
    }
    let used = stored
        .max(0)
        .min(budget.max(0))
        .min(needed.saturating_sub(charged).max(0));
    (stored - used, charged + used, needed)
}

/// The transport provider commits the complete machine preimage before changing
/// the item. A new arrival cannot inherit energy reserved for a previous stack.
fn reset_reservation(tag: &mut Tag, cap: i64) {
    let capacitor = matches!(tag.get("capacitorMode"), Some(Value::Byte(v)) if *v != 0);
    let (stored, _, _) = progress(
        long(tag, "Energy"),
        long(tag, "charged"),
        long(tag, "needed"),
        0,
        cap,
        false,
        capacitor,
    );
    tag.insert("Energy".into(), Value::Long(stored));
    tag.insert("charged".into(), Value::Long(0));
    tag.insert("needed".into(), Value::Long(0));
    tag.insert("capacitorMode".into(), Value::Byte(0));
    tag.remove(HELD_INPUT);
    tag.remove(HELD_RECIPE);
    tag.remove(HELD_REFRESH);
    tag.remove("LastCharged");
}

fn item_energy_provider(id: &str) -> Option<ItemEnergy> {
    // Resolve the registered v1 provider by the exact item owner. Do not
    // probe a foreign provider with another owner's stack. Optional services
    // are looked up after all modules have registered, at first processing.
    let (cache, service) = match id.split_once(':')?.0 {
        "createaddition" => (&ADDITIONS_ENERGY, "createaddition:item_energy"),
        "refinedstorage" => (&RS_ENERGY, "refinedstorage:item_energy"),
        _ => return None,
    };
    *cache.get_or_init(|| item_energy::require(service).ok())
}

fn process_transport(offer: Offer<'_>) -> Proposal {
    if offer.rpm == 0. {
        return Proposal::Pass;
    }
    let Some(k) = CONTENT.get().and_then(|&c| kind(c, offer.state)) else {
        return Proposal::Pass;
    };
    let (Ok(tag), Ok(stack)) = (
        fastnbt::from_bytes::<Tag>(offer.entity),
        fastnbt::from_bytes::<Tag>(offer.stack),
    ) else {
        return Proposal::Pass;
    };
    let Some(Value::String(id)) = stack.get("id") else {
        return Proposal::Pass;
    };
    // The release checks chargeable item storage before normal recipes.
    // New Age remains usable without either optional provider installed.
    if let Some(service) = item_energy_provider(id)
        && let Some(energy) = service.inspect(offer.stack)
        && energy.can_receive
        && energy.stored < energy.capacity
    {
        return capacitor_proposal(
            offer.held,
            k.tier,
            tag,
            &stack,
            energy,
            rate(k.tier, offer.rpm, crate::config::get().energiser_speed),
            |budget| service.transfer(offer.stack, budget, true, false),
        );
    }
    // As in the release, a matching assembly stage precedes ordinary recipes.
    if let Some(service) = ASSEMBLIES.get()
        && let Some((metadata, _)) = service.query(ASSEMBLY_PROCESSOR, offer.stack, false)
    {
        let Ok(stage) = serde_json::from_str::<serde_json::Value>(&metadata) else {
            return Proposal::Pass;
        };
        let energy = match stage.get("parameters").and_then(|p| p.get("energy_needed")) {
            None => 0, // Released codec defaults an omitted energy_needed to zero.
            Some(value) => match value.as_i64().and_then(|e| i32::try_from(e).ok()) {
                Some(energy) => energy,
                None => return Proposal::Pass,
            },
        };
        return paid_recipe(offer.held, k.tier, tag, stack, &metadata, energy, |count| {
            let (actual, output) = service.query(ASSEMBLY_PROCESSOR, offer.stack, true)?;
            if actual != metadata {
                return None;
            }
            let mut output: Tag = fastnbt::from_bytes(&output?).ok()?;
            let Value::Int(result_count) = output.get_mut("count")? else {
                return None;
            };
            *result_count = result_count.checked_mul(count)?;
            Some(vec![fastnbt::to_bytes(&output).ok()?])
        });
    }
    let Some(book) = crate::energising_recipes::current() else {
        return Proposal::Pass;
    };
    let Some(recipe) = book.matching(id) else {
        return Proposal::Pass;
    };
    recipe_proposal(offer.held, k.tier, tag, stack, recipe)
}

/// A capacitor is charged in-place, not consumed or converted into a new item.
/// Its displayed progress belongs to the item and must never be refunded to
/// the machine when the belt releases it, including after a restart.
fn capacitor_proposal(
    held: bool,
    tier: usize,
    mut tag: Tag,
    stack: &Tag,
    energy: Energy,
    budget: i64,
    transfer: impl FnOnce(i32) -> Option<(i32, Option<Vec<u8>>)>,
) -> Proposal {
    if !energy.can_receive || !(0..energy.capacity).contains(&energy.stored) {
        return Proposal::Pass;
    }
    if !held || !matches!(tag.get("capacitorMode"), Some(Value::Byte(v)) if *v != 0) {
        reset_reservation(&mut tag, CAPS[tier]);
    }
    tag.insert("capacitorMode".into(), Value::Byte(1));
    tag.insert("charged".into(), Value::Long(i64::from(energy.stored)));
    tag.insert("needed".into(), Value::Long(i64::from(energy.capacity)));
    tag.insert(HELD_REFRESH.into(), Value::Byte(1));
    if !held {
        tag.remove("LastCharged");
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    }
    let stored = long(&tag, "Energy").clamp(0, CAPS[tier]);
    let budget = stored
        .min(budget.max(0))
        .min(i64::from(energy.capacity - energy.stored)) as i32;
    tag.insert("LastCharged".into(), Value::Long(0));
    if budget == 0 {
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    }
    let Some((moved, replacement)) = transfer(budget) else {
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    };
    if moved == 0 && replacement.is_none() {
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    }
    let Some(replacement) = replacement.filter(|_| (1..=budget).contains(&moved)) else {
        return Proposal::Pass;
    };
    let Ok(next) = fastnbt::from_bytes::<Tag>(&replacement) else {
        return Proposal::Pass;
    };
    if next.get("id") != stack.get("id") || next.get("count") != stack.get("count") {
        return Proposal::Pass;
    }
    tag.insert("Energy".into(), Value::Long(stored - i64::from(moved)));
    let charged = energy.stored + moved;
    if charged == energy.capacity {
        // Commit the last increment with the replacement, then release on
        // the next callback. Unlike the Java early-return transaction bug,
        // the last increment cannot escape its matching machine debit.
        reset_reservation(&mut tag, CAPS[tier]);
        tag.insert("shouldCreateParticles".into(), Value::Byte(1));
    } else {
        tag.insert("charged".into(), Value::Long(i64::from(charged)));
    }
    tag.insert("LastCharged".into(), Value::Long(i64::from(moved)));
    let Ok(entity) = fastnbt::to_bytes(&tag) else {
        return Proposal::Pass;
    };
    Proposal::Replace {
        entity,
        stack: replacement,
    }
}

fn recipe_proposal(
    held: bool,
    tier: usize,
    tag: Tag,
    stack: Tag,
    recipe: &crate::energising_recipes::Recipe,
) -> Proposal {
    // All six released standalone recipes use plain output stacks.
    // Fail closed on a custom component format that we cannot decode.
    if recipe.results.iter().any(|r| r.get("components").is_some()) {
        return Proposal::Pass;
    }
    paid_recipe(held, tier, tag, stack, &recipe.id, recipe.energy, |count| {
        recipe
            .roll_stack(count, rand::random::<f32>)?
            .into_iter()
            .map(|result| {
                let id = result.get("id")?.as_str()?;
                let count = i32::try_from(result.get("count")?.as_i64()?).ok()?;
                fastnbt::to_bytes(&fastnbt::nbt!({"id": id, "count": count})).ok()
            })
            .collect()
    })
}

fn paid_recipe(
    held: bool,
    tier: usize,
    mut tag: Tag,
    stack: Tag,
    identity: &str,
    energy: i32,
    outputs: impl FnOnce(i32) -> Option<Vec<Vec<u8>>>,
) -> Proposal {
    let Some(Value::Int(count)) = stack.get("count") else {
        return Proposal::Pass;
    };
    let count = *count;
    if count <= 0 || energy < 0 {
        return Proposal::Pass;
    }
    let input = Value::Compound(stack);
    let recipe_id = Value::String(identity.to_owned());
    if !held || tag.get(HELD_INPUT) != Some(&input) || tag.get(HELD_RECIPE) != Some(&recipe_id) {
        reset_reservation(&mut tag, CAPS[tier]);
        tag.insert(HELD_INPUT.into(), input);
        tag.insert(HELD_RECIPE.into(), recipe_id);
    }
    if !held {
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    }
    let needed = crate::energising_recipes::required_energy(energy, count);
    let charged = long(&tag, "charged");
    if charged >= needed {
        let Some(outputs) = outputs(count) else {
            return Proposal::Pass;
        };
        // Only surplus reserved energy is returned on successful conversion.
        let stored = long(&tag, "Energy")
            .saturating_add(charged - needed)
            .clamp(0, CAPS[tier]);
        tag.insert("Energy".into(), Value::Long(stored));
        tag.insert("charged".into(), Value::Long(0));
        tag.insert("needed".into(), Value::Long(0));
        tag.remove(HELD_INPUT);
        tag.remove(HELD_RECIPE);
        tag.remove(HELD_REFRESH);
        tag.remove("LastCharged");
        tag.insert("shouldCreateParticles".into(), Value::Byte(1));
        let Ok(entity) = fastnbt::to_bytes(&tag) else {
            return Proposal::Pass;
        };
        return Proposal::Convert {
            entity,
            consumed: count as u32,
            outputs,
        };
    }
    tag.insert("needed".into(), Value::Long(needed));
    tag.insert(HELD_REFRESH.into(), Value::Byte(1));
    Proposal::Hold {
        entity: fastnbt::to_bytes(&tag).ok(),
    }
}
struct Loaded {
    kind: Kind,
    incarnation: u64,
    registered: bool,
    restore: bool,
    timeout: HeldTimeout,
    beam: Beam,
}

/// The release decreases size by 0.15 per tick and then interpolates
/// toward the current charge fraction with weight 0.6.
fn beam_size(previous: f32, charged: i64, needed: i64) -> f32 {
    let size = (previous - 0.15).clamp(0.0, 1.0);
    if needed > 0 && charged > 0 {
        size + 0.6 * ((charged as f32 / needed as f32).clamp(0.0, 1.0) - size)
    } else {
        size
    }
}

#[derive(Default)]
struct Beam {
    id: Option<i32>,
    size: f32,
}
impl Beam {
    fn clear(&mut self, world: World<'_>) {
        if let Some((id, displays)) = self.id.take().zip(BLOCK_DISPLAYS.get()) {
            displays.remove(world, id);
        }
        self.size = 0.0;
    }

    fn tick(&mut self, content: Content, world: World<'_>, pos: Pos, charged: i64, needed: i64) {
        let size = beam_size(self.size, charged, needed);
        if size <= 0.0 {
            self.clear(world);
            return;
        }
        let Some(displays) = BLOCK_DISPLAYS.get() else {
            return;
        };
        // Stock protocol has no lightning render type. Use a full-bright
        // translucent light-blue glass cuboid with the released dimensions.
        let width = size * 0.12;
        let shown = BlockDisplay {
            position: [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)],
            translation: [(1.0 - width) * 0.5, -1.2, (1.0 - width) * 0.5],
            rotation: [0.0, 0.0, 0.0, 1.0],
            scale: [width, 1.3, width],
            transform_interpolation: 1,
            position_interpolation: 0,
            brightness: (15 << 4) | (15 << 20),
        };
        // Avoid resending unchanged transforms; periodically revalidate
        // stationary displays in case the host removed one on chunk unload.
        if self.id.is_none_or(|id| {
            if (self.size - size).abs() < 0.0001 && !moddedmc_api::tick_count().is_multiple_of(20) {
                false
            } else {
                !displays.update(world, id, &shown)
            }
        }) {
            self.id = content
                .state("minecraft:light_blue_stained_glass")
                .and_then(|state| displays.spawn(world, state, &shown));
        }
        self.size = size;
    }
}
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Loaded>>>> =
    LazyLock::new(Mutex::default);
pub fn tick(content: Content, world: World<'_>, events: &[ContentEvent]) {
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for e in events {
        if !matches!(
            e.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = e.position;
        if !loaded.contains_key(&pos) && !is_block(content, e.state) {
            continue;
        }
        if e.reason == content::UNLOADED {
            if let Some(mut old) = loaded.remove(&pos) {
                old.beam.clear(world);
                kinetics.unload(world, pos);
            }
            continue;
        }
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).map(|k| (s, k)));
        if let Some((s, k)) = current {
            if loaded
                .get(&pos)
                .is_some_and(|l| l.kind == k && l.incarnation == s.incarnation)
            {
                continue;
            }
            if let Some(mut old) = loaded.remove(&pos) {
                old.beam.clear(world);
                kinetics.remove(world, pos);
            }
            loaded.insert(
                pos,
                Loaded {
                    kind: k,
                    incarnation: s.incarnation,
                    registered: false,
                    restore: e.reason == content::LOADED,
                    timeout: HeldTimeout::default(),
                    beam: Beam::default(),
                },
            );
        } else if let Some(mut old) = loaded.remove(&pos) {
            old.beam.clear(world);
            kinetics.remove(world, pos);
        }
    }
    loaded.retain(|&pos, l| {
        let Some((s, k)) = world
            .entity_snapshot(pos)
            .and_then(|s| kind(content, s.state).map(|k| (s, k)))
        else {
            l.beam.clear(world);
            kinetics.remove(world, pos);
            return false;
        };
        if l.incarnation != s.incarnation || l.kind != k {
            l.beam.clear(world);
            kinetics.remove(world, pos);
            *l = Loaded {
                kind: k,
                incarnation: s.incarnation,
                registered: false,
                restore: false,
                timeout: HeldTimeout::default(),
                beam: Beam::default(),
            };
        }
        if !l.registered {
            l.registered = kinetics.register(world, pos, l.kind.drive(), l.restore);
            return true;
        }
        let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&s.nbt) else {
            l.beam.clear(world);
            return true;
        };
        let feedback = take_completion(&mut tag);
        let needed = long(&tag, "needed");
        l.beam
            .tick(content, world, pos, long(&tag, "charged"), needed);
        if needed <= 0 {
            let cleared = tag.remove("LastCharged").is_some();
            if (feedback || cleared)
                && let Ok(bytes) = fastnbt::to_bytes(&tag)
                && world.compare_entity(pos, &s, &bytes)
                && feedback
            {
                completion(world, pos);
            }
            return true;
        }
        // Source resets its non-persistent timeout on load. The transport
        // callback must refresh it to ten ticks while holding a valid stack.
        let mut timeout = l.timeout;
        // This pulse is part of the guarded machine proposal, so a rejected
        // transport callback cannot extend a reservation.
        if tag.remove(HELD_REFRESH).is_some() {
            timeout = HeldTimeout(10);
        }
        let expired = timeout.tick(needed);
        let rpm = kinetics.read(world, pos).map_or(0., |r| r.rpm);
        let before = long(&tag, "Energy");
        let capacitor = matches!(tag.get("capacitorMode"), Some(Value::Byte(v)) if *v != 0);
        let (stored, charged, needed) = progress(
            long(&tag, "Energy"),
            long(&tag, "charged"),
            needed,
            rate(l.kind.tier, rpm, crate::config::get().energiser_speed),
            CAPS[l.kind.tier],
            !expired,
            capacitor,
        );
        for (key, v) in [("Energy", stored), ("charged", charged), ("needed", needed)] {
            tag.insert(key.into(), Value::Long(v));
        }
        if expired {
            tag.insert("capacitorMode".into(), Value::Byte(0));
            tag.remove("LastCharged");
            tag.remove(HELD_INPUT);
            tag.remove(HELD_RECIPE);
        } else if !capacitor {
            tag.insert(
                "LastCharged".into(),
                Value::Long(before.saturating_sub(stored).max(0)),
            );
        }
        if let Ok(b) = fastnbt::to_bytes(&tag)
            && world.compare_entity(pos, &s, &b)
        {
            l.timeout = timeout;
            if feedback {
                completion(world, pos);
            }
        }
        true
    });
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn energiser_player_and_processor_collision_follow_release() {
        let mut context = CollisionContext {
            world: std::ptr::null(),
            entity: std::ptr::null(),
            position: Pos { x: 0, y: 0, z: 0 },
            state: 0,
            feet_y: 0.,
            sneaking: false,
            is_player: true,
        };
        let mut out = [CollisionBox::default(); 1];
        // SAFETY: the callback reads only the context flag and writes one box.
        assert_eq!(
            unsafe { energiser_collision(&raw const context, out.as_mut_ptr(), 1) },
            1
        );
        assert_eq!(out[0], PLAYER_SHAPE);
        context.is_player = false;
        // SAFETY: the flag is read from the live context and the buffer holds one box.
        assert_eq!(
            unsafe { energiser_collision(&raw const context, out.as_mut_ptr(), 1) },
            usize::MAX
        );
        // SAFETY: zero capacity takes the early return before any pointer access.
        assert_eq!(
            unsafe { energiser_collision(&raw const context, std::ptr::null_mut(), 0) },
            usize::MAX
        );
        assert!(
            PROCESSOR_SHAPE
                .iter()
                .all(|bounds| !(0..3).all(|axis| bounds.min[axis] < 0.5 && bounds.max[axis] > 0.5))
        );
        let volume: f64 = PROCESSOR_SHAPE
            .iter()
            .map(|bounds| {
                (0..3)
                    .map(|axis| bounds.max[axis] - bounds.min[axis])
                    .product::<f64>()
            })
            .sum();
        assert_eq!(volume, 0.75);
    }
    #[test]
    fn beam_interpolates_and_fades_using_release_tick_arithmetic() {
        let first = beam_size(0.0, 500, 1000);
        assert!((first - 0.3).abs() < 0.00001);
        assert!((beam_size(first, 500, 1000) - 0.36).abs() < 0.00001);
        assert_eq!(beam_size(0.1, 0, 0), 0.0);
        assert_eq!(beam_size(0.0, 0, 1000), 0.0);
    }
    #[test]
    fn completion_flag_is_consumed_once_and_preserves_storage() {
        let mut tag = Tag::from([
            ("Energy".into(), Value::Long(1)),
            ("shouldCreateParticles".into(), Value::Byte(1)),
        ]);
        assert!(take_completion(&mut tag));
        assert!(!take_completion(&mut tag));
        assert_eq!(long(&tag, "Energy"), 1);
        assert_eq!(tag["shouldCreateParticles"], Value::Byte(0));
    }
    #[test]
    fn standalone_conversion_reserves_for_exact_stack_and_consumes_whole_count() {
        let recipe = crate::energising_recipes::Recipe {
            id: "iron".into(),
            energy: 1000,
            results: vec![serde_json::json!({"id":"create_new_age:overcharged_iron"})],
        };
        let input = Tag::from([
            ("id".into(), Value::String("minecraft:iron_ingot".into())),
            ("count".into(), Value::Int(2)),
        ]);
        let tag = Tag::from([
            ("Energy".into(), Value::Long(3001)),
            ("charged".into(), Value::Long(900)),
            ("needed".into(), Value::Long(1000)),
        ]);
        let Proposal::Hold {
            entity: Some(bytes),
        } = recipe_proposal(false, 0, tag, input.clone(), &recipe)
        else {
            panic!("arrival must hold")
        };
        let tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(long(&tag, "Energy"), 3901);
        assert_eq!(long(&tag, "charged"), 0);
        let Proposal::Hold {
            entity: Some(bytes),
        } = recipe_proposal(true, 0, tag, input.clone(), &recipe)
        else {
            panic!("unpaid input must hold")
        };
        let mut tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(long(&tag, "needed"), 2000);
        assert_eq!(tag[HELD_REFRESH], Value::Byte(1));
        tag.insert("charged".into(), Value::Long(2000));
        tag.insert("Energy".into(), Value::Long(1901));
        let Proposal::Convert {
            entity,
            consumed,
            outputs,
        } = recipe_proposal(true, 0, tag, input, &recipe)
        else {
            panic!("paid input must convert")
        };
        assert_eq!(consumed, 2);
        assert_eq!(outputs.len(), 1);
        let output: Tag = fastnbt::from_bytes(&outputs[0]).unwrap();
        assert_eq!(
            output["id"],
            Value::String("create_new_age:overcharged_iron".into())
        );
        assert_eq!(output["count"], Value::Int(2));
        let tag: Tag = fastnbt::from_bytes(&entity).unwrap();
        assert_eq!(long(&tag, "Energy"), 1901);
        assert_eq!(long(&tag, "charged"), 0);
        assert_eq!(long(&tag, "needed"), 0);
        assert!(!tag.contains_key(HELD_INPUT));
    }
    #[test]
    fn release_held_timeout_and_restart() {
        let mut timeout = HeldTimeout(10);
        for _ in 0..9 {
            assert!(!timeout.tick(1000));
        }
        assert!(timeout.tick(1000));
        assert!(HeldTimeout::default().tick(1000));
        assert!(!HeldTimeout(10).tick(0));
    }
    #[test]
    fn release_rates_and_refund() {
        assert_eq!(rate(0, 19., 1.), 4);
        assert_eq!(rate(2, -64., 1.), 384);
        assert_eq!(rate(1, 9., 1.), 0);
        assert_eq!(rate(0, 20., 0.3), 2);
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, true, false),
            (50, 1000, 1000)
        );
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, false, false),
            (1050, 0, 0)
        );
        assert_eq!(
            progress(9900, 950, 1000, 64, 10000, false, false),
            (10000, 0, 0)
        );
    }

    #[test]
    fn capacitor_progress_belongs_to_the_transported_item() {
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, true, true),
            (100, 950, 1000)
        );
        assert_eq!(
            progress(100, 950, 1000, 64, 10000, false, true),
            (100, 0, 0)
        );
    }

    #[test]
    fn capacitor_proposal_charges_only_accepted_energy_and_commits_last_increment() {
        let mut stack = Tag::from([
            (
                "id".into(),
                Value::String("createaddition:capacitor".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        let tag = Tag::from([
            ("Energy".into(), Value::Long(1001)),
            ("charged".into(), Value::Long(50)),
            ("needed".into(), Value::Long(100)),
        ]);
        let mut energy = Energy {
            stored: 4500,
            capacity: 5000,
            can_receive: true,
            can_extract: true,
        };
        let Proposal::Hold {
            entity: Some(bytes),
        } = capacitor_proposal(false, 0, tag, &stack, energy, 768, |_| {
            panic!("arrival cannot transfer")
        })
        else {
            panic!("arrival must hold")
        };
        let tag: Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(long(&tag, "Energy"), 1051);
        assert_eq!(long(&tag, "charged"), 4500);
        assert!(!tag.contains_key("LastCharged"));
        let mut updated = stack.clone();
        updated.insert("test_marker".into(), Value::Int(4800));
        let Proposal::Replace {
            entity,
            stack: bytes,
        } = capacitor_proposal(true, 0, tag, &stack, energy, 768, |budget| {
            assert_eq!(budget, 500);
            Some((300, Some(fastnbt::to_bytes(&updated).unwrap())))
        })
        else {
            panic!("partial charge must replace held stack")
        };
        let tag: Tag = fastnbt::from_bytes(&entity).unwrap();
        stack = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(long(&tag, "Energy"), 751);
        assert_eq!(long(&tag, "charged"), 4800);
        assert_eq!(long(&tag, "LastCharged"), 300);
        energy.stored = 4800;
        updated.insert("test_marker".into(), Value::Int(5000));
        let Proposal::Replace { entity, .. } =
            capacitor_proposal(true, 0, tag, &stack, energy, 768, |budget| {
                assert_eq!(budget, 200);
                Some((200, Some(fastnbt::to_bytes(&updated).unwrap())))
            })
        else {
            panic!("last charge must replace held stack")
        };
        let tag: Tag = fastnbt::from_bytes(&entity).unwrap();
        assert_eq!(long(&tag, "Energy"), 551);
        assert_eq!(long(&tag, "charged"), 0);
        assert_eq!(long(&tag, "needed"), 0);
        assert_eq!(tag["capacitorMode"], Value::Byte(0));
        assert_eq!(long(&tag, "LastCharged"), 200);
    }
}
