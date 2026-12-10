//! Liquid Blaze Burner, Create Crafts & Additions 1.7.2.
//! Source: LiquidBlazeBurnerBlock(Entity), GameEvents and CommonConfig.
use std::{
    collections::{HashMap, HashSet, hash_map::RandomState},
    hash::BuildHasher,
    sync::{Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, EntitySnapshot, ShapeBox, State, World},
    crafting::{self, Crafting},
    effects::{self, Effects, SOUND_BLOCKS},
    interaction::{self, BlockUseResult, InteractionExtension, UseBlock, UseOnBlock, UseResult},
    resources::{self, Resources},
    services::create_fluid_tanks::{self, Tanks},
    services::create_heat::{self, HeatSources},
    stacks::{self, ItemStacks, StacksExtension},
    tags::{self, Tags},
};
use serde_json::Value as Json;

mod arm_deposit;
mod particles;
mod shared_tank;
mod visuals;

pub const ID: &str = "createaddition:liquid_blaze_burner";
const BUCKET: i32 = 1000;
const FACES: [&str; 4] = ["north", "south", "west", "east"];
const HEATS: [Heat; 5] = [
    Heat::None,
    Heat::Smouldering,
    Heat::Fading,
    Heat::Kindled,
    Heat::Seething,
];
type Tag = HashMap<String, Value>;

static CONTENT: OnceLock<Content> = OnceLock::new();
static STACKS: OnceLock<ItemStacks> = OnceLock::new();
static TAGS: OnceLock<Tags> = OnceLock::new();
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static HEAT_SOURCES: OnceLock<HeatSources> = OnceLock::new();
static FLUID_TANKS: OnceLock<Tanks> = OnceLock::new();
static EFFECTS: OnceLock<Effects> = OnceLock::new();
static STATES: OnceLock<HashMap<u32, Spec>> = OnceLock::new();
#[derive(Default)]
struct Live {
    positions: HashSet<Pos>,
    // The release deliberately omits the active clock when saving a creative
    // burner, but it keeps that clock in memory if there was fluid in its tank.
    creative: HashMap<Pos, (u64, Fuel, i32)>,
}
type RecipeBook = HashMap<String, Recipe>;
static LIVE: Mutex<Option<HashMap<usize, Live>>> = Mutex::new(None);
static RECIPES: Mutex<Option<(u64, RecipeBook)>> = Mutex::new(None);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Heat {
    None,
    Smouldering,
    Fading,
    Kindled,
    Seething,
}
impl Heat {
    fn name(self) -> &'static str {
        ["none", "smouldering", "fading", "kindled", "seething"][self as usize]
    }
    fn creative_next(self) -> Self {
        match self {
            Self::None | Self::Seething => Self::Smouldering,
            Self::Smouldering | Self::Fading => Self::Kindled,
            Self::Kindled => Self::Seething,
        }
    }
}
#[derive(Clone, Copy)]
struct Spec {
    heat: Heat,
    facing: usize,
}
impl Spec {
    fn properties(self) -> String {
        format!("blaze={},facing={}", self.heat.name(), FACES[self.facing])
    }
    fn state(self) -> Option<u32> {
        CONTENT
            .get()?
            .state(&format!("{ID}[{}]", self.properties()))
    }
}
fn states() -> &'static HashMap<u32, Spec> {
    STATES.get_or_init(|| {
        HEATS
            .into_iter()
            .flat_map(|heat| (0..4).map(move |facing| Spec { heat, facing }))
            .filter_map(|spec| Some((spec.state()?, spec)))
            .collect()
    })
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
enum Fuel {
    #[default]
    None,
    Normal,
    Special,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
struct Recipe {
    burn_time: i32,
    fuel: Fuel,
}
#[derive(Clone, Debug, Default, PartialEq)]
struct Burner {
    fuel: Fuel,
    remaining: i32,
    creative: bool,
    goggles: bool,
    fluid: Option<Tag>,
}
impl Burner {
    fn load(data: &Tag) -> Option<Self> {
        let fuel = match data.get("fuelLevel") {
            None | Some(Value::Int(0)) => Fuel::None,
            Some(Value::Int(1)) => Fuel::Normal,
            Some(Value::Int(2)) => Fuel::Special,
            _ => return None,
        };
        let remaining = match data.get("burnTimeRemaining") {
            None => 0,
            Some(Value::Int(n)) if *n >= 0 => *n,
            _ => return None,
        };
        let fluid = match data.get("TankContent") {
            None => None,
            Some(Value::Compound(tank)) => match tank.get("Fluid") {
                None => None,
                Some(Value::Compound(fluid))
                    if matches!(fluid.get("id"), Some(Value::String(id)) if !id.is_empty() && id != "minecraft:empty")
                        && matches!(fluid.get("amount"), Some(Value::Int(n)) if *n > 0) =>
                {
                    Some(fluid.clone())
                }
                _ => return None,
            },
            _ => return None,
        };
        Some(Self {
            fuel,
            remaining,
            creative: matches!(data.get("isCreative"), Some(Value::Byte(1))),
            goggles: data.contains_key("Goggles"),
            fluid,
        })
    }
    fn save(&self, data: &mut Tag) {
        for key in ["fuelLevel", "burnTimeRemaining", "isCreative", "Goggles"] {
            data.remove(key);
        }
        if self.creative {
            data.insert("isCreative".into(), Value::Byte(1));
        } else {
            data.insert("fuelLevel".into(), Value::Int(self.fuel as i32));
            data.insert("burnTimeRemaining".into(), Value::Int(self.remaining));
        }
        if self.goggles {
            data.insert("Goggles".into(), Value::Byte(1));
        }
        let tank = self.fluid.as_ref().map_or_else(Tag::new, |fluid| {
            Tag::from([("Fluid".into(), Value::Compound(fluid.clone()))])
        });
        data.insert("TankContent".into(), Value::Compound(tank));
    }
    fn fluid_id(&self) -> Option<&str> {
        match self.fluid.as_ref()?.get("id")? {
            Value::String(id) => Some(id),
            _ => None,
        }
    }
    fn amount(&self) -> i32 {
        self.fluid
            .as_ref()
            .and_then(|fluid| match fluid.get("amount") {
                Some(Value::Int(amount)) => Some(*amount),
                _ => None,
            })
            .unwrap_or(0)
    }
    fn heat(&self) -> Heat {
        match self.fuel {
            Fuel::None => Heat::Smouldering,
            Fuel::Normal
                if i64::from(self.remaining) * 80
                    < i64::from(crate::config::get().burner_max_heat) =>
            {
                Heat::Fading
            }
            Fuel::Normal => Heat::Kindled,
            Fuel::Special => Heat::Seething,
        }
    }
    fn fill_bucket(&mut self, id: &str) -> bool {
        self.fill_bucket_with_capacity(id, crate::config::get().burner_capacity)
    }
    fn fill_bucket_with_capacity(&mut self, id: &str, capacity: i32) -> bool {
        let amount = self.amount();
        if self.creative || capacity.saturating_sub(amount) < BUCKET {
            return false;
        }
        if let Some(fluid) = self.fluid.as_mut() {
            if fluid.get("id") != Some(&Value::String(id.into()))
                || !match fluid.get("components") {
                    None => true,
                    Some(Value::Compound(components)) => components.is_empty(),
                    _ => false,
                }
            {
                return false;
            }
            fluid.insert("amount".into(), Value::Int(amount + BUCKET));
        } else {
            self.fluid = Some(Tag::from([
                ("id".into(), Value::String(id.into())),
                ("amount".into(), Value::Int(BUCKET)),
            ]));
        }
        true
    }
    fn insert_fuel(&mut self, recipe: Recipe, force_overflow: bool) -> bool {
        let max_heat = crate::config::get().burner_max_heat;
        if self.creative
            || recipe.fuel == Fuel::None
            || (recipe.fuel as u8) < self.fuel as u8
            || (self.fuel == Fuel::Special && self.remaining > 20)
        {
            return false;
        }
        let mut duration = recipe.burn_time;
        if recipe.fuel == self.fuel {
            duration = self.remaining.saturating_add(duration);
            if duration > max_heat && !force_overflow {
                return false;
            }
            duration = duration.min(max_heat);
        }
        self.fuel = recipe.fuel;
        self.remaining = duration;
        true
    }
    // The released burner consumes 100 mB at a time. Its threshold is strictly
    // greater than MAX_HEAT, and liquid fuel can replace a different fuel type.
    // Normal heat does not fade on every tick: Java updates it on refuel/expiry.
    fn tick(&mut self, recipe: Option<Recipe>) -> (Option<Heat>, Option<Heat>) {
        let max_heat = crate::config::get().burner_max_heat;
        let mut heat = None;
        if self.amount() >= 100
            && self.remaining <= max_heat
            && let Some(recipe) = recipe
        {
            let duration = recipe.burn_time / 10;
            self.remaining = if self.fuel == recipe.fuel {
                self.remaining.saturating_add(duration)
            } else {
                duration
            };
            self.fuel = recipe.fuel;
            let amount = self.amount() - 100;
            if amount == 0 {
                self.fluid = None;
            } else if let Some(fluid) = self.fluid.as_mut() {
                fluid.insert("amount".into(), Value::Int(amount));
            }
            heat = Some(self.heat());
        }
        // The released burningTick emits refuel feedback before the ordinary
        // expiry step, which may change the heat a second time in this tick.
        let refueled = heat;
        if self.creative {
            return (heat, refueled);
        }
        if self.remaining > 0 {
            self.remaining -= 1;
        }
        if self.remaining == 0 {
            if self.fuel == Fuel::Special {
                self.fuel = Fuel::Normal;
                self.remaining = max_heat / 2;
            } else {
                self.fuel = Fuel::None;
            }
            heat = Some(self.heat());
        }
        (heat, refueled)
    }
}

fn recipe(id: &str) -> Option<Recipe> {
    let resources = *RESOURCES.get()?;
    let tags = *TAGS.get()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = RECIPES.lock().unwrap_or_else(PoisonError::into_inner);
    if cache.as_ref().is_none_or(|(g, _)| *g != generation) {
        let mut book = HashMap::new();
        for path in resources.list("recipe")? {
            if !path.contains("/liquid_burning/") {
                continue;
            }
            let Some(raw) = resources
                .read(&path)
                .and_then(|bytes| serde_json::from_slice::<Json>(&bytes).ok())
            else {
                continue;
            };
            if raw["type"] != "createaddition:liquid_burning" {
                continue;
            }
            if raw.get("neoforge:conditions").is_some_and(|conditions| {
                conditions.as_array().is_none_or(|conditions| {
                    conditions.iter().any(|condition| {
                        condition["type"] != "createaddition:has_fluid_tag"
                            || condition["fluidTag"].as_str().is_none_or(|tag| {
                                tags.values("fluid", tag)
                                    .is_none_or(|values| values.is_empty())
                            })
                    })
                })
            }) {
                // Optional Thermal recipes require their mod; it is not in BUJA.
                continue;
            }
            let Some(ingredient) = raw["ingredients"]
                .as_array()
                .filter(|items| items.len() == 1)
                .and_then(|items| items.first())
            else {
                continue;
            };
            if ingredient["amount"].as_u64() != Some(1000) {
                continue;
            }
            let Some(duration) = raw["burn_time"]
                .as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .filter(|n| *n > 0)
            else {
                continue;
            };
            let fuel = if raw["superheated"].as_bool() == Some(true) {
                Fuel::Special
            } else {
                Fuel::Normal
            };
            let Some(tag) = ingredient["tag"].as_str() else {
                continue;
            };
            for fluid in tags.values("fluid", tag).unwrap_or_default() {
                book.entry(fluid).or_insert(Recipe {
                    burn_time: duration,
                    fuel,
                });
            }
        }
        *cache = Some((generation, book));
    }
    cache.as_ref()?.1.get(id).copied()
}

pub fn require(api: Content) -> Result<(), InterfaceUnavailable> {
    api.require_block_itemless()?;
    api.require_extension(content::WorldExtension::CompareState)?;
    api.require_extension(content::WorldExtension::ContentEntityReplacement)?;
    api.require_comparator_output()?;
    let stacks = stacks::require()?;
    stacks.require_extension(StacksExtension::Fuel)?;
    interaction::require()?.require_extension(InteractionExtension::PreBlockUse)?;
    let _ = CONTENT.set(api);
    let _ = STACKS.set(stacks);
    let _ = TAGS.set(tags::require()?);
    let _ = CRAFTING.set(crafting::require()?);
    let _ = RESOURCES.set(resources::require()?);
    let _ = HEAT_SOURCES.set(create_heat::require()?);
    let _ = FLUID_TANKS.set(create_fluid_tanks::require()?);
    shared_tank::require()?;
    arm_deposit::require()?;
    let _ = EFFECTS.set(effects::require()?);
    visuals::require(api)?;
    particles::require(api)?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let api = CONTENT.get().ok_or(RegistrationError::InvalidDefinition)?;
    let specs: Vec<_> = HEATS
        .into_iter()
        .flat_map(|heat| (0..4).map(move |facing| Spec { heat, facing }))
        .collect();
    let properties: Vec<_> = specs.iter().map(|spec| spec.properties()).collect();
    let variants: Vec<_> = specs
        .iter()
        .zip(&properties)
        .map(|(spec, properties)| State {
            properties,
            physical: match spec.heat {
                Heat::None => "minecraft:copper_block",
                Heat::Smouldering => "minecraft:weathered_copper_bulb[lit=true,powered=false]",
                _ => "minecraft:redstone_lamp[lit=true]",
            },
            // The released blockstate uses the same cage for every heat and facing.
            model: "createaddition:block/liquid_burner/cage",
            // The separate head, hat and goggles are projected from the live BE.
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: &[ShapeBox {
                min: [1, 0, 1],
                max: [15, 14, 15],
            }],
        })
        .collect();
    api.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Liquid Blaze Burner",
            entity: ID,
            // The released burner is obtained by converting a Create burner with straw.
            item_model: "",
            states: &variants,
        },
        None,
    )?;
    // Java LiquidBlazeBurnerBlock.asItem() returns the ordinary Create burner.
    api.set_block_itemless(reg, ID, Some("create:blaze_burner"))?;
    api.set_block_material(
        reg,
        ID,
        &content::BlockMaterial {
            template: "minecraft:gold_block",
            hardness: None,
            map_color: Some("color_gray"),
        },
    )?;
    for spec in specs {
        let selector = format!("{ID}[{}]", spec.properties());
        let heat = match spec.heat {
            Heat::None => create_heat::Heat::None,
            Heat::Smouldering => create_heat::Heat::Smouldering,
            Heat::Fading => create_heat::Heat::Fading,
            Heat::Kindled => create_heat::Heat::Kindled,
            Heat::Seething => create_heat::Heat::Seething,
        };
        if !HEAT_SOURCES
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .declare_state(&selector, heat)
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        api.set_comparator_output(reg, &selector, (spec.heat as u8).saturating_sub(1))?;
        if !FLUID_TANKS
            .get()
            .ok_or(RegistrationError::InvalidDefinition)?
            .declare_state(
                &selector,
                crate::config::get().burner_capacity as u32,
                0x3f,
                "TankContent",
            )
        {
            return Err(RegistrationError::InvalidDefinition);
        }
        if !arm_deposit::declare(&selector) {
            return Err(RegistrationError::InvalidDefinition);
        }
    }
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_pre_use_on_block(reg, convert)?;
    shared_tank::publish(reg)?;
    Ok(())
}

fn convert(args: &mut UseOnBlock<'_>) -> UseResult {
    if args.item != "createaddition:straw" || args.stack.count() == 0 {
        return UseResult::Pass;
    }
    let Some(snapshot) = args.world.entity_snapshot(args.position) else {
        return UseResult::Pass;
    };
    let Some(api) = CONTENT.get() else {
        return UseResult::Pass;
    };
    let Some(facing) = FACES.iter().position(|facing| {
        HEATS.iter().any(|heat| {
            api.state(&format!(
                "create:blaze_burner[blaze={},facing={facing}]",
                heat.name()
            )) == Some(snapshot.state)
        })
    }) else {
        return UseResult::Pass;
    };
    let Some(state) = (Spec {
        heat: Heat::Smouldering,
        facing,
    })
    .state() else {
        return UseResult::Fail;
    };
    // Cross-block replacement takes a complete destination entity, including
    // the Java saved identity and coordinates (unlike a custom-fields update).
    let mut data = Tag::from([
        ("id".into(), Value::String(ID.into())),
        ("x".into(), Value::Int(args.position.x)),
        ("y".into(), Value::Int(args.position.y)),
        ("z".into(), Value::Int(args.position.z)),
    ]);
    Burner::default().save(&mut data);
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return UseResult::Fail;
    };
    if !args
        .world
        .compare_replace_entity(args.position, &snapshot, state, Some(&bytes))
    {
        return UseResult::Fail;
    }
    if !args.creative {
        args.stack.shrink(1);
    }
    UseResult::Success
}

fn snapshot(world: World<'_>, pos: Pos) -> Option<(EntitySnapshot, Spec, Tag, Burner)> {
    let snapshot = world.entity_snapshot(pos)?;
    let spec = *states().get(&snapshot.state)?;
    let data = fastnbt::from_bytes::<Tag>(&snapshot.nbt).ok()?;
    let burner = Burner::load(&data)?;
    Some((snapshot, spec, data, burner))
}

pub(crate) struct DisplayTank {
    pub fluid: Option<String>,
    pub amount: i32,
    pub capacity: i32,
    pub remaining: i32,
}

pub(crate) fn display_tank(world: World<'_>, pos: Pos) -> Option<DisplayTank> {
    let (old, _, _, burner) = snapshot(world, pos)?;
    let remaining = if burner.creative {
        let worlds = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        worlds
            .as_ref()
            .and_then(|all| all.get(&world.id()))
            .and_then(|live| live.creative.get(&pos))
            .filter(|clock| clock.0 == old.incarnation)
            .map_or(0, |clock| clock.2)
    } else {
        burner.remaining
    };
    Some(DisplayTank {
        fluid: burner.fluid_id().map(str::to_owned),
        amount: burner.amount(),
        capacity: crate::config::get().burner_capacity,
        remaining,
    })
}
fn commit(
    world: World<'_>,
    pos: Pos,
    old: &EntitySnapshot,
    mut data: Tag,
    burner: &Burner,
    spec: Spec,
) -> bool {
    let Some(state) = spec.state() else {
        return false;
    };
    burner.save(&mut data);
    let Ok(bytes) = fastnbt::to_bytes(&data) else {
        return false;
    };
    if !world.compare_entity(pos, old, &bytes) {
        return false;
    }
    if state != old.state && !world.compare_state(pos, old.state, state) {
        // The state transition failed; restore the old data if the same entity is still live.
        if let Some(current) = world.entity_snapshot(pos)
            && current.incarnation == old.incarnation
            && current.state == old.state
            && fastnbt::from_bytes::<Tag>(&current.nbt).ok().as_ref() == Some(&data)
        {
            world.compare_entity(pos, &current, &old.nbt);
        }
        return false;
    }
    true
}

fn fuel_sound(world: World<'_>, pos: Pos, sound: &str, base_pitch: f32) {
    if let Some(effects) = EFFECTS.get() {
        let bits = RandomState::new().hash_one(pos);
        let volume = ((bits >> 48) as u16) as f32 / 65536.0;
        let pitch = ((bits >> 32) as u16) as f32 / 65536.0;
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|v| f64::from(v) + 0.5),
            sound,
            SOUND_BLOCKS,
            0.125 + volume * 0.125,
            base_pitch - pitch * 0.25,
        );
    }
}

fn refuel_sound(world: World<'_>, pos: Pos, heat_changed: bool) {
    fuel_sound(world, pos, "minecraft:entity.blaze.shoot", 0.75);
    if heat_changed {
        fuel_sound(world, pos, "minecraft:entity.blaze.ambient", 1.15);
    }
}

// Source tryInsert queries the crafting remainder independently of fuel origin.
// In particular, a datapack-tagged non-furnace fuel can have a remainder.
fn solid_recipe(id: &str, stack: &[u8]) -> Option<Recipe> {
    let tags = TAGS.get()?;
    if tags.contains("item", "create:blaze_burner_fuel/special", id) {
        Some(Recipe {
            burn_time: 3200,
            fuel: Fuel::Special,
        })
    } else if let Some((duration, _)) = STACKS.get()?.fuel(stack) {
        Some(Recipe {
            burn_time: duration.min(i32::MAX as u32) as i32,
            fuel: Fuel::Normal,
        })
    } else if tags.contains("item", "create:blaze_burner_fuel/regular", id) {
        Some(Recipe {
            burn_time: 1600,
            fuel: Fuel::Normal,
        })
    } else {
        None
    }
}

pub fn use_block(args: &mut UseBlock<'_>) -> BlockUseResult {
    if !states().contains_key(&args.state) {
        return BlockUseResult::Pass;
    }
    let Some((old, mut spec, data, mut burner)) = snapshot(args.world, args.position) else {
        return BlockUseResult::Fail;
    };
    let held = args.stack.read();
    let item = held
        .as_ref()
        .and_then(|bytes| fastnbt::from_bytes::<Tag>(bytes).ok());
    let id = item
        .as_ref()
        .and_then(|item| match item.get("id") {
            Some(Value::String(id)) => Some(id.as_str()),
            _ => None,
        })
        .unwrap_or("minecraft:air");
    let mut consume = false;
    let mut remainder = Vec::new();
    let previous_heat = spec.heat;
    let mut filled_bucket = false;
    let mut solid_fuel = false;
    if spec.heat != Heat::None && id == "create:goggles" && !burner.goggles {
        burner.goggles = true;
    } else if spec.heat != Heat::None && id == "minecraft:air" && burner.goggles {
        burner.goggles = false;
    } else if id == "create:creative_blaze_cake" {
        burner.fuel = Fuel::None;
        burner.remaining = 0;
        burner.creative = true;
        spec.heat = spec.heat.creative_next();
    } else {
        let fluid = match id {
            "minecraft:lava_bucket" => Some("minecraft:lava"),
            "createaddition:seed_oil_bucket" => Some("createaddition:seed_oil"),
            "createaddition:bioethanol_bucket" => Some("createaddition:bioethanol"),
            _ => None,
        };
        if fluid.is_some_and(|fluid| recipe(fluid).is_some() && burner.fill_bucket(fluid)) {
            let Ok(bytes) = fastnbt::to_bytes(&Tag::from([
                ("id".into(), Value::String("minecraft:bucket".into())),
                ("count".into(), Value::Int(1)),
            ])) else {
                return BlockUseResult::Fail;
            };
            remainder = bytes;
            consume = true;
            filled_bucket = true;
        } else {
            let Some(held) = held else {
                return BlockUseResult::Pass;
            };
            let Some(fuel) = solid_recipe(id, &held) else {
                return BlockUseResult::Pass;
            };
            if !burner.insert_fuel(fuel, true) {
                return BlockUseResult::Pass;
            }
            remainder = CRAFTING
                .get()
                .and_then(|api| api.remainder(&held))
                .unwrap_or_default();
            spec.heat = burner.heat();
            consume = true;
            solid_fuel = true;
        }
    }
    let mut expected = data.clone();
    burner.save(&mut expected);
    if !commit(args.world, args.position, &old, data, &burner, spec) {
        return BlockUseResult::Fail;
    }
    if consume && !args.creative {
        let spent = if remainder.is_empty() {
            args.stack.shrink(1);
            true
        } else if args.stack.count() == 1 {
            args.stack.write(&remainder)
        } else if args.give(&remainder) {
            args.stack.shrink(1);
            true
        } else {
            false
        };
        if !spent {
            if let Some(current) = args.world.entity_snapshot(args.position)
                && current.incarnation == old.incarnation
                && Some(current.state) == spec.state()
                && fastnbt::from_bytes::<Tag>(&current.nbt).ok().as_ref() == Some(&expected)
                && args.world.compare_entity(args.position, &current, &old.nbt)
            {
                args.world
                    .compare_state(args.position, current.state, old.state);
            }
            return BlockUseResult::Fail;
        }
    }
    if id == "create:creative_blaze_cake" {
        let mut worlds = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(live) = worlds
            .as_mut()
            .and_then(|all| all.get_mut(&args.world.id()))
        {
            live.creative.remove(&args.position);
        }
        refuel_sound(args.world, args.position, false);
        particles::burst(args.world, args.position, spec.heat == Heat::Seething);
    } else if filled_bucket {
        fuel_sound(
            args.world,
            args.position,
            "minecraft:item.bucket.empty",
            0.75,
        );
    } else if solid_fuel {
        refuel_sound(args.world, args.position, previous_heat != spec.heat);
        particles::burst(args.world, args.position, burner.fuel == Fuel::Special);
    }
    BlockUseResult::Success
}

pub fn tick(world: World<'_>, tick: u64, events: &[ContentEvent]) {
    let positions = {
        let mut worlds = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
        let all = worlds.get_or_insert_with(HashMap::new);
        let live = if events.is_empty() {
            let Some(live) = all.get_mut(&world.id()) else {
                return;
            };
            if live.positions.is_empty() {
                return;
            }
            live
        } else {
            all.entry(world.id()).or_default()
        };
        for event in events {
            if !matches!(
                event.reason,
                content::LOADED
                    | content::UNLOADED
                    | content::STATE_CHANGED
                    | content::MOVED_STATE_CHANGED
            ) {
                continue;
            }
            if event.reason == content::UNLOADED {
                live.positions.remove(&event.position);
                live.creative.remove(&event.position);
            } else if states().contains_key(&event.state) {
                live.positions.insert(event.position);
            } else if states().contains_key(&event.previous) {
                live.positions.remove(&event.position);
                live.creative.remove(&event.position);
            }
        }
        live.positions.iter().copied().collect::<Vec<_>>()
    };
    let mut visible = Vec::with_capacity(positions.len());
    for pos in positions {
        let Some((old, mut spec, data, mut burner)) = snapshot(world, pos) else {
            continue;
        };
        visible.push((pos, spec, burner.goggles));
        if burner.creative {
            let worlds = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
            if let Some(&(_, fuel, remaining)) = worlds
                .as_ref()
                .and_then(|all| all.get(&world.id()))
                .and_then(|live| live.creative.get(&pos))
                .filter(|clock| clock.0 == old.incarnation)
            {
                burner.fuel = fuel;
                burner.remaining = remaining;
            }
        }
        if burner.amount() == 0
            && (burner.creative || burner.remaining == 0)
            && burner.fuel == Fuel::None
            && (burner.creative || spec.heat == Heat::Smouldering)
        {
            continue;
        }
        let before = burner.clone();
        let previous_heat = spec.heat;
        let fuel = burner.fluid_id().and_then(recipe);
        let (heat, refueled) = burner.tick(fuel);
        if let Some(heat) = heat {
            spec.heat = heat;
        }
        if (before != burner || spec.state() != Some(old.state))
            && commit(world, pos, &old, data, &burner, spec)
        {
            if let Some(refuel_heat) = refueled {
                refuel_sound(world, pos, previous_heat != refuel_heat);
                if previous_heat != refuel_heat {
                    particles::burst(world, pos, refuel_heat == Heat::Seething);
                }
            }
            if burner.creative {
                let mut worlds = LIVE.lock().unwrap_or_else(PoisonError::into_inner);
                if let Some(live) = worlds.as_mut().and_then(|all| all.get_mut(&world.id())) {
                    live.creative
                        .insert(pos, (old.incarnation, burner.fuel, burner.remaining));
                }
            }
        }
    }
    visuals::tick(world, tick, &visible);
    particles::tick(world, tick, &visible);
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn liquid_lava_consumes_exactly_100_mb_and_preserves_threshold() {
        let mut burner = Burner::default();
        assert!(burner.fill_bucket("minecraft:lava"));
        assert!(!burner.fill_bucket("minecraft:lava"));
        let lava = Recipe {
            burn_time: 20_000,
            fuel: Fuel::Normal,
        };
        for i in 1..=6 {
            assert_eq!(
                burner.tick(Some(lava)),
                (Some(Heat::Kindled), Some(Heat::Kindled))
            );
            assert_eq!(burner.amount(), 1000 - 100 * i);
            assert_eq!(burner.remaining, 1999 * i);
        }
        assert_eq!(burner.tick(Some(lava)), (None, None));
        assert_eq!(burner.amount(), 400);
        assert_eq!(burner.remaining, 11_993);
    }

    #[test]
    fn configured_capacity_accepts_only_whole_matching_buckets() {
        let mut burner = Burner::default();
        assert!(burner.fill_bucket_with_capacity("minecraft:lava", 2500));
        assert!(burner.fill_bucket_with_capacity("minecraft:lava", 2500));
        assert_eq!(burner.amount(), 2000);
        assert!(!burner.fill_bucket_with_capacity("minecraft:lava", 2500));
        assert!(!burner.fill_bucket_with_capacity("createaddition:seed_oil", 2500));
        assert_eq!(burner.amount(), 2000);

        let mut small = Burner::default();
        assert!(!small.fill_bucket_with_capacity("minecraft:lava", 999));
        assert_eq!(small.amount(), 0);
    }

    #[test]
    fn saved_fluid_survives_a_lowered_capacity_setting() {
        let fluid = Tag::from([
            ("id".into(), Value::String("minecraft:lava".into())),
            ("amount".into(), Value::Int(1500)),
        ]);
        let tank = Tag::from([("Fluid".into(), Value::Compound(fluid))]);
        let data = Tag::from([("TankContent".into(), Value::Compound(tank))]);

        let burner = Burner::load(&data).unwrap();
        assert_eq!(burner.amount(), 1500);
    }

    #[test]
    fn special_expiry_and_solid_fuel_rules_match_source() {
        let mut burner = Burner {
            fuel: Fuel::Special,
            remaining: 21,
            ..Default::default()
        };
        let coal = Recipe {
            burn_time: 1600,
            fuel: Fuel::Normal,
        };
        assert!(!burner.insert_fuel(coal, true));
        assert!(!burner.insert_fuel(
            Recipe {
                burn_time: 3200,
                fuel: Fuel::Special
            },
            true
        ));
        burner.remaining = 1;
        assert_eq!(burner.tick(None), (Some(Heat::Kindled), None));
        assert_eq!(burner.remaining, 5000);
        burner.remaining = 9900;
        assert!(!burner.insert_fuel(coal, false));
        assert!(burner.insert_fuel(coal, true));
        assert_eq!(burner.remaining, 10_000);
        burner.remaining = 1;
        assert_eq!(burner.tick(None), (Some(Heat::Smouldering), None));
    }
    #[test]
    fn persisted_tank_keeps_exact_amount_and_unrelated_fields() {
        let mut burner = Burner::default();
        burner.fill_bucket("minecraft:lava");
        burner.tick(Some(Recipe {
            burn_time: 20_000,
            fuel: Fuel::Normal,
        }));
        let mut data = Tag::from([("TrainHat".into(), Value::Byte(1))]);
        burner.save(&mut data);
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let saved = fastnbt::from_bytes::<Tag>(&bytes).unwrap();
        assert_eq!(Burner::load(&saved), Some(burner));
        assert_eq!(saved["TrainHat"], Value::Byte(1));
    }

    #[test]
    fn creative_tank_retains_transient_clock_without_saving_it() {
        let mut burner = Burner::default();
        assert!(burner.fill_bucket("minecraft:lava"));
        burner.creative = true;
        let lava = Recipe {
            burn_time: 20_000,
            fuel: Fuel::Normal,
        };
        for _ in 0..6 {
            burner.tick(Some(lava));
        }
        assert_eq!(burner.remaining, 12_000);
        assert_eq!(burner.amount(), 400);
        assert_eq!(burner.tick(Some(lava)), (None, None));
        assert_eq!(burner.amount(), 400);
        let mut data = Tag::new();
        burner.save(&mut data);
        assert!(!data.contains_key("burnTimeRemaining"));
        let restored = Burner::load(&data).unwrap();
        assert!(restored.creative);
        assert_eq!(restored.remaining, 0);
        assert_eq!(restored.amount(), 400);
    }
}
