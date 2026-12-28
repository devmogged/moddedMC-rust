//! Energiser storage, kinetic consumer and standalone transported-stack recipes.
use crate::machines::{FACES, face_axis, look_face, orientation, relative};
use crate::release_saved_fields::energiser::SavedFields as Charge;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::{CollisionBox, CollisionContext},
    block_displays::{self, BlockDisplay, BlockDisplays},
    block_physics::{self, BlockPhysics, StatePredicates},
    content::{
        self, Block, BlockMaterial, Content, ContentEvent, EntitySnapshot, Place, Placement,
        ShapeBox, State, World,
    },
    effects::{self, Effects},
    services::create_assembly::{self, Assemblies, Completion},
    services::create_kinetics::{self, Drive, Kinetics},
    services::create_transport::{self, Offer, Proposal, Transport},
    services::item_energy::{self, Energy},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};
type Tag = HashMap<String, Value>;
const IDS: [&str; 3] = crate::release_machine_owners::ENERGISER;

fn block_stem(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, path)| path)
}
const NAMES: [&str; 3] = [
    "Basic Energiser",
    "Advanced Energiser",
    "Reinforced Energiser",
];
const CAPS: [i64; 3] = [10000, 100000, 1000000];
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
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static BLOCK_DISPLAYS: OnceLock<BlockDisplays> = OnceLock::new();
static PHYSICS: OnceLock<BlockPhysics> = OnceLock::new();
const HELD_INPUT: &str = "HeldRecipeInput";
const HELD_RECIPE: &str = "HeldRecipeId";
const HELD_QUOTE: &str = "HeldRecipeQuote";
const REFUND: &str = "HeldEnergyRefund";
const HELD_REFRESH: &str = "HeldRecipeRefresh";
#[derive(Clone, Copy, PartialEq, Eq)]
struct Kind {
    tier: usize,
    face: u8,
}
impl Kind {
    fn selector(self) -> String {
        format!("{}[facing={}]", IDS[self.tier], FACES[self.face as usize])
    }
    fn drive(self) -> Drive {
        use crate::release_stress as r;
        let (axis, mask) = [
            r::BASIC_ENERGISER_SHAFT,
            r::ADVANCED_ENERGISER_SHAFT,
            r::REINFORCED_ENERGISER_SHAFT,
        ][self.tier][usize::from(self.face)];
        Drive::consumer(
            axis,
            mask,
            crate::release_stress::impact(block_stem(IDS[self.tier])),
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
    let physics = block_physics::require()?;
    physics.require_state_predicates()?;
    let _ = PHYSICS.set(physics);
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
        .declare_with_empty_completion(ASSEMBLY_PROCESSOR)
    {
        return Err(RegistrationError::InvalidDefinition);
    }
    for tier in 0..3 {
        let id = IDS[tier];
        let path = block_stem(id);
        let model = format!("create_new_age:block/{path}");
        let item = format!("create_new_age:item/{path}");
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
                id,
                display_name: NAMES[tier],
                entity: id,
                item_model: &item,
                states: &states,
            },
            Some(placement),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:iron_block",
                hardness: Some(2.5),
                map_color: None,
            },
        )?;
        // Released EnergiserBlock uses strength(2.5F, 1.0F).
        physics.set(registry, id, 2.5, 1.0, true, "minecraft:iron_block")?;
        for face in 2..6 {
            let selector = Kind { tier, face }.selector();
            // CNABlocks applies noOcclusion to all three tiers. The shaft through
            // the processor shape also lets skylight through on initial chunk load.
            physics.set_state_predicates(
                registry,
                &selector,
                StatePredicates {
                    opacity: Some(0),
                    solid_render: Some(false),
                    can_occlude: Some(false),
                    ..StatePredicates::default()
                },
            )?;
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
    let preferred = moddedmc_api::services::create_kinetics::preferred_horizontal_shaft(|face| {
        kinetics.shaft_faces(context.world, relative(context.position, face)) & (1 << (face ^ 1))
            != 0
    });
    k.face = preferred.unwrap_or_else(|| look_face(context.yaw, 0.) ^ 1);
    content.state(&k.selector())
}
fn long(tag: &Tag, key: &str) -> i64 {
    match tag.get(key) {
        Some(Value::Long(n)) => *n,
        _ => 0,
    }
}

// An interrupted recipe may own more FE than one tank: external input can
// refill the liquid store while the recipe is still reserving energy. Keep
// overflow as saved owner-local credit, not a new externally refillable tank.
fn restore_energy(tag: &mut Tag, cap: i64, returned: i64) -> i64 {
    let stored = Charge::read(tag).charge.clamp(0, cap);
    let credit = long(tag, REFUND).max(0).saturating_add(returned.max(0));
    let restored = credit.min(cap - stored);
    if credit == restored {
        tag.remove(REFUND);
    } else {
        tag.insert(REFUND.into(), Value::Long(credit - restored));
    }
    Charge {
        charge: stored + restored,
    }
    .write_to(tag);
    stored + restored
}

fn settle_idle_refund(tag: &mut Tag, cap: i64) -> bool {
    if long(tag, REFUND) <= 0 || Charge::read(tag).charge.clamp(0, cap) >= cap {
        return false;
    }
    restore_energy(tag, cap, 0);
    true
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
    write: crate::stationary::Write<'_>,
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
    let stored = restore_energy(&mut tag, CAPS[k.tier], 0);
    let n = amount.clamp(
        0,
        if receive {
            CAPS[k.tier] - stored
        } else {
            stored
        },
    );
    write.apply(world, pos, &s, n, || {
        tag.insert(
            "Energy".into(),
            Value::Long(if receive { stored + n } else { stored - n }),
        );
        restore_energy(&mut tag, CAPS[k.tier], 0);
        fastnbt::to_bytes(&tag).ok()
    })
}
/// A rejected delivery is not a new energy admission. Return its existing
/// custody to the exact same owner even if deferred credit already filled
/// the room that the reservation temporarily opened.
pub(crate) fn refund_delivery(
    content: Content,
    world: World<'_>,
    pos: Pos,
    owner: &EntitySnapshot,
    amount: i64,
) -> bool {
    let Some(now) = world
        .entity_snapshot(pos)
        .filter(|now| now.state == owner.state && now.incarnation == owner.incarnation)
    else {
        return false;
    };
    let Some(k) = kind(content, now.state) else {
        return false;
    };
    let Ok(mut tag) = fastnbt::from_bytes::<Tag>(&now.nbt) else {
        return false;
    };
    restore_energy(&mut tag, CAPS[k.tier], amount);
    fastnbt::to_bytes(&tag).is_ok_and(|bytes| world.compare_entity(pos, &now, &bytes))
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
    capacitor_mode: bool,
) -> (i64, i64, i64) {
    if needed <= 0 {
        return (stored, charged, needed);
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
    // Capacitor progress already belongs to the transported item's store.
    let returned = if capacitor { 0 } else { long(tag, "charged") };
    restore_energy(tag, cap, returned);
    tag.insert("charged".into(), Value::Long(0));
    tag.insert("needed".into(), Value::Long(0));
    tag.insert("capacitorMode".into(), Value::Byte(0));
    tag.remove(HELD_INPUT);
    tag.remove(HELD_RECIPE);
    tag.remove(HELD_QUOTE);
    tag.remove(HELD_REFRESH);
    tag.remove("LastCharged");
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
    if offer.held
        && matches!(tag.get(HELD_INPUT), Some(Value::Compound(input)) if input == &stack)
        && let Some(quote) = tag.get(HELD_QUOTE).cloned()
    {
        if let Some(recipe) = crate::energising_recipes::Recipe::from_reservation(&quote)
            && tag.get(HELD_RECIPE) == Some(&Value::String(recipe.id.clone()))
        {
            return recipe_proposal(true, k.tier, tag, stack, &recipe);
        }
        let mut tag = tag;
        reset_reservation(&mut tag, CAPS[k.tier]);
        return Proposal::Hold {
            entity: fastnbt::to_bytes(&tag).ok(),
        };
    }
    let Some(Value::String(id)) = stack.get("id") else {
        return Proposal::Pass;
    };
    // Released itemEnter resolves the stack capability before looking up a recipe;
    // a partially filled store is held even if it later declines a charge.
    if let Some(service) = item_energy::for_item(id)
        && let Some(energy) = service.inspect(offer.stack)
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
        let Some(energy) = crate::release_machine_recipes::RecipeEnvelope::assembly(&stage)
            .and_then(|parameters| parameters.energy())
        else {
            return Proposal::Pass;
        };
        return paid_recipe(
            offer.held,
            k.tier,
            tag,
            stack,
            HeldContract {
                id: &metadata,
                energy,
                quote: None,
            },
            |count| {
                let (actual, completion) = service.finish(ASSEMBLY_PROCESSOR, offer.stack)?;
                if actual != metadata {
                    return None;
                }
                let Completion::Product(output) = completion else {
                    return Some(Vec::new());
                };
                let mut output: Tag = fastnbt::from_bytes(&output).ok()?;
                let Value::Int(result_count) = output.get_mut("count")? else {
                    return None;
                };
                *result_count = result_count.checked_mul(count)?;
                Some(vec![fastnbt::to_bytes(&output).ok()?])
            },
        );
    }
    let Some(book) = crate::energising_recipes::current() else {
        return Proposal::Pass;
    };
    let Some(recipe) = book.matching(id, offer.stack) else {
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
    if !(0..energy.capacity).contains(&energy.stored) {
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
    let stored = restore_energy(&mut tag, CAPS[tier], 0);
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
    Charge {
        charge: stored - i64::from(moved),
    }
    .write_to(&mut tag);
    restore_energy(&mut tag, CAPS[tier], 0);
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
    paid_recipe(
        held,
        tier,
        tag,
        stack,
        HeldContract {
            id: &recipe.id,
            energy: recipe.energy,
            quote: Some(recipe.reservation()),
        },
        |count| recipe.roll_stack(count, rand::random::<f32>),
    )
}

struct HeldContract<'a> {
    id: &'a str,
    energy: i32,
    quote: Option<Value>,
}

fn paid_recipe(
    held: bool,
    tier: usize,
    mut tag: Tag,
    stack: Tag,
    contract: HeldContract<'_>,
    outputs: impl FnOnce(i32) -> Option<Vec<Vec<u8>>>,
) -> Proposal {
    let HeldContract { id, energy, quote } = contract;
    let Some(Value::Int(count)) = stack.get("count") else {
        return Proposal::Pass;
    };
    let count = *count;
    if count <= 0 || energy < 0 {
        return Proposal::Pass;
    }
    let input = Value::Compound(stack);
    let recipe_id = Value::String(id.to_owned());
    if !held
        || tag.get(HELD_INPUT) != Some(&input)
        || tag.get(HELD_RECIPE) != Some(&recipe_id)
        || tag.get(HELD_QUOTE) != quote.as_ref()
    {
        reset_reservation(&mut tag, CAPS[tier]);
        tag.insert(HELD_INPUT.into(), input);
        tag.insert(HELD_RECIPE.into(), recipe_id);
        if let Some(quote) = quote {
            tag.insert(HELD_QUOTE.into(), quote);
        }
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
        restore_energy(&mut tag, CAPS[tier], charged - needed);
        tag.insert("charged".into(), Value::Long(0));
        tag.insert("needed".into(), Value::Long(0));
        tag.remove(HELD_INPUT);
        tag.remove(HELD_RECIPE);
        tag.remove(HELD_QUOTE);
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
static HAS_WORLDS: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
pub fn tick(content: Content, world: World<'_>, events: &[ContentEvent]) {
    if events.is_empty() && !HAS_WORLDS.load(std::sync::atomic::Ordering::Acquire) {
        return;
    }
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
            let credited = settle_idle_refund(&mut tag, CAPS[l.kind.tier]);
            if (feedback || cleared || credited)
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
        let cap = CAPS[l.kind.tier];
        if expired {
            reset_reservation(&mut tag, cap);
        } else {
            let before = restore_energy(&mut tag, cap, 0);
            let capacitor = matches!(tag.get("capacitorMode"), Some(Value::Byte(v)) if *v != 0);
            let (stored, charged, needed) = progress(
                before,
                long(&tag, "charged"),
                needed,
                rate(l.kind.tier, rpm, crate::config::get().energiser_speed),
                capacitor,
            );
            Charge { charge: stored }.write_to(&mut tag);
            for (key, v) in [("charged", charged), ("needed", needed)] {
                tag.insert(key.into(), Value::Long(v));
            }
            restore_energy(&mut tag, cap, 0);
            if !capacitor {
                tag.insert("LastCharged".into(), Value::Long(before - stored));
            }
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
    HAS_WORLDS.store(
        worlds.values().any(|entries| !entries.is_empty()),
        std::sync::atomic::Ordering::Release,
    );
}

#[cfg(test)]
mod held_custody_tests {
    use super::*;

    #[test]
    fn cancellation_preserves_overflow_credit_across_saved_roundtrip() {
        let mut machine = Tag::from([
            ("Energy".into(), Value::Long(10_000)),
            ("charged".into(), Value::Long(1_500)),
            ("needed".into(), Value::Long(2_000)),
        ]);
        reset_reservation(&mut machine, 10_000);
        assert_eq!(long(&machine, "Energy"), 10_000);
        assert_eq!(long(&machine, REFUND), 1_500);
        assert_eq!(long(&machine, "charged"), 0);
        let mut restarted: Tag =
            fastnbt::from_bytes(&fastnbt::to_bytes(&machine).unwrap()).unwrap();
        assert_eq!(restore_energy(&mut restarted, 10_000, 0), 10_000);
        restarted.insert("Energy".into(), Value::Long(9_000));
        assert_eq!(restore_energy(&mut restarted, 10_000, 0), 10_000);
        assert_eq!(long(&restarted, REFUND), 500);
        restarted.insert("Energy".into(), Value::Long(9_000));
        assert_eq!(restore_energy(&mut restarted, 10_000, 0), 9_500);
        assert!(!restarted.contains_key(REFUND));
        reset_reservation(&mut restarted, 10_000);
        assert_eq!(long(&restarted, "Energy"), 9_500);
    }

    #[test]
    fn idle_credit_waits_for_room_and_retires_only_once() {
        let mut tag = Tag::from([
            ("Energy".into(), Value::Long(10_000)),
            (REFUND.into(), Value::Long(1_000)),
        ]);
        assert!(!settle_idle_refund(&mut tag, 10_000));
        assert_eq!(long(&tag, REFUND), 1_000);
        tag.insert("Energy".into(), Value::Long(9_250));
        assert!(settle_idle_refund(&mut tag, 10_000));
        assert_eq!(long(&tag, "Energy"), 10_000);
        assert_eq!(long(&tag, REFUND), 250);
        tag.insert("Energy".into(), Value::Long(9_000));
        assert!(settle_idle_refund(&mut tag, 10_000));
        assert_eq!(long(&tag, "Energy"), 9_250);
        assert!(!tag.contains_key(REFUND));
        assert!(!settle_idle_refund(&mut tag, 10_000));
    }

    #[test]
    fn rejected_external_delivery_restores_credit_even_after_tank_refills() {
        let mut machine = Tag::from([
            ("Energy".into(), Value::Long(10_000)),
            (REFUND.into(), Value::Long(1_500)),
        ]);
        // Reserve 500; old credit fills the gap in that same transaction.
        machine.insert("Energy".into(), Value::Long(9_500));
        assert_eq!(restore_energy(&mut machine, 10_000, 0), 10_000);
        assert_eq!(long(&machine, REFUND), 1_000);
        // Target consumed 125 and refused the other 375.
        assert_eq!(restore_energy(&mut machine, 10_000, 375), 10_000);
        assert_eq!(long(&machine, REFUND), 1_375);
    }

    #[test]
    fn partial_store_that_declines_input_stays_held_without_spending_machine_fe() {
        let machine = Tag::from([
            ("Energy".into(), Value::Long(90)),
            ("capacitorMode".into(), Value::Byte(1)),
        ]);
        let energy = Energy {
            stored: 40,
            capacity: 100,
            can_receive: false,
            can_extract: true,
        };
        let Proposal::Hold {
            entity: Some(bytes),
        } = capacitor_proposal(true, 0, machine, &Tag::new(), energy, 32, |offer| {
            assert_eq!(offer, 32);
            Some((0, None))
        })
        else {
            panic!("partial recognized store left the capacitor hold")
        };
        let saved: Tag = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(
            (long(&saved, "Energy"), long(&saved, "LastCharged")),
            (90, 0)
        );
        assert_eq!((long(&saved, "charged"), long(&saved, "needed")), (40, 100));
    }

    #[test]
    fn capacitor_progress_is_never_refundable_machine_credit() {
        let mut machine = Tag::from([
            ("Energy".into(), Value::Long(10_000)),
            ("charged".into(), Value::Long(1_500)),
            ("needed".into(), Value::Long(2_000)),
            ("capacitorMode".into(), Value::Byte(1)),
        ]);
        reset_reservation(&mut machine, 10_000);
        assert_eq!(long(&machine, "Energy"), 10_000);
        assert_eq!(long(&machine, "charged"), 0);
        assert!(!machine.contains_key(REFUND));
    }
}
