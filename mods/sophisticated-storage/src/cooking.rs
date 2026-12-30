//! Installed furnace upgrades keep their inventory and remaining work on the
//! upgrade stack, so moving or packing the storage never loses a cooking job.
use std::{
    collections::{BTreeMap, HashMap},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos,
    content::World,
    crafting::{self, CookingKind, CookingRecipe},
};

use crate::{
    API, auto_cooking,
    double_chests::Container,
    filters,
    inventory::{Compound, decode_stack},
    pages, release_settings as release, stack_upgrades, upgrade_menu,
};

const DATA: &str = "minecraft:custom_data";
const STATE: &str = "sophisticatedstorage:cooking";
const INTERVAL: u64 = 10;
const MAX_RECIPE_IDS: usize = 4096;
const MANUAL: [(&str, &str, CookingKind); 3] = [
    (
        "sophisticatedstorage:smelting_upgrade",
        "Smelting Upgrade",
        CookingKind::Smelting,
    ),
    (
        "sophisticatedstorage:smoking_upgrade",
        "Smoking Upgrade",
        CookingKind::Smoking,
    ),
    (
        "sophisticatedstorage:blasting_upgrade",
        "Blasting Upgrade",
        CookingKind::Blasting,
    ),
];
const AUTO: [(&str, &str, CookingKind); 3] = [
    (
        "sophisticatedstorage:auto_smelting_upgrade",
        "Auto-Smelting Upgrade",
        CookingKind::Smelting,
    ),
    (
        "sophisticatedstorage:auto_smoking_upgrade",
        "Auto-Smoking Upgrade",
        CookingKind::Smoking,
    ),
    (
        "sophisticatedstorage:auto_blasting_upgrade",
        "Auto-Blasting Upgrade",
        CookingKind::Blasting,
    ),
];

#[derive(Clone, Copy)]
struct Config {
    speed: f64,
    efficiency: f64,
    filter_slots: [usize; 2],
}

fn release_configs() -> [Config; 6] {
    let manual = |(speed, efficiency)| Config {
        speed,
        efficiency,
        filter_slots: [0; 2],
    };
    // Row widths describe the source screen, not the fixed stock menu.
    let auto = |(speed, efficiency, input, _, fuel, _)| Config {
        speed,
        efficiency,
        filter_slots: [input, fuel],
    };
    [
        manual(release::SMELTING_UPGRADE),
        manual(release::SMOKING_UPGRADE),
        manual(release::BLASTING_UPGRADE),
        auto(release::AUTO_SMELTING_UPGRADE),
        auto(release::AUTO_SMOKING_UPGRADE),
        auto(release::AUTO_BLASTING_UPGRADE),
    ]
}

static CONFIG: OnceLock<[Config; 6]> = OnceLock::new();
type Schedule = HashMap<usize, HashMap<Pos, Option<u64>>>;
static SCHEDULE: LazyLock<Mutex<Schedule>> = LazyLock::new(Mutex::default);
static HAS_SCHEDULE: AtomicBool = AtomicBool::new(false);

fn parse_config(bytes: &[u8]) -> Option<[Config; 6]> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let root = json.as_object()?;
    let mut configs = release_configs();
    for (config, key) in configs.iter_mut().zip([
        "smeltingUpgrade",
        "smokingUpgrade",
        "blastingUpgrade",
        "autoSmeltingUpgrade",
        "autoSmokingUpgrade",
        "autoBlastingUpgrade",
    ]) {
        let Some(section) = root.get(key) else {
            continue;
        };
        let section = section.as_object()?;
        let get = |key, fallback| {
            let value = section
                .get(key)
                .map_or(Some(fallback), serde_json::Value::as_f64)?;
            (0.25..=4.0).contains(&value).then_some(value)
        };
        config.speed = get("smeltingSpeedMultiplier", config.speed)?;
        config.efficiency = get("fuelEfficiencyMultiplier", config.efficiency)?;
        for (index, key) in ["inputFilterSlots", "fuelFilterSlots"]
            .into_iter()
            .enumerate()
        {
            if let Some(value) = section.get(key) {
                let count = usize::try_from(value.as_u64()?).ok()?;
                if !(1..=filters::MAX_FILTER_SLOTS).contains(&count) {
                    return None;
                }
                config.filter_slots[index] = count;
            }
        }
    }
    Some(configs)
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    crafting::require()?.require_cooking()?;
    CONFIG.get_or_init(
        || match std::fs::read(moddedmc_api::data_dir().join("cooking.json")) {
            Ok(bytes) => parse_config(&bytes).unwrap_or_else(|| {
                moddedmc_api::warn("Storage: invalid cooking.json; using release defaults");
                release_configs()
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => release_configs(),
            Err(_) => {
                moddedmc_api::warn("Storage: cannot read cooking.json; using release defaults");
                release_configs()
            }
        },
    );
    Ok(())
}

pub(crate) fn kind(id: &str) -> Option<CookingKind> {
    MANUAL
        .iter()
        .chain(&AUTO)
        .find_map(|&(item, _, kind)| (item == id).then_some(kind))
}

pub(crate) fn title(kind: CookingKind, automatic: bool) -> &'static str {
    if automatic {
        AUTO[kind as usize].1
    } else {
        MANUAL[kind as usize].1
    }
}

pub(crate) fn automatic(stack: &Compound) -> bool {
    filters::item_id(stack).is_some_and(|id| AUTO.iter().any(|entry| entry.0 == id))
}

pub(crate) fn kind_for_upgrade(stack: &Compound) -> Option<CookingKind> {
    kind(filters::item_id(stack)?)
}

fn config(kind: CookingKind, automatic: bool) -> Config {
    CONFIG.get_or_init(release_configs)[kind as usize + usize::from(automatic) * 3]
}

pub(crate) fn filter_slots(upgrade: &Compound, fuel: bool) -> Option<usize> {
    automatic(upgrade).then_some(())?;
    Some(config(kind_for_upgrade(upgrade)?, true).filter_slots[usize::from(fuel)])
}

fn int(data: &Compound, key: &str) -> Option<u32> {
    match data.get(key) {
        None => Some(0),
        Some(Value::Int(value)) => u32::try_from(*value).ok(),
        _ => None,
    }
}

pub(crate) fn count(stack: &Compound) -> Option<u32> {
    int(stack, "count").filter(|&n| n != 0)
}

pub(crate) fn bytes(stack: &Compound) -> Option<Vec<u8>> {
    fastnbt::to_bytes(stack).ok()
}

fn same_resource(a: &Compound, b: &Compound) -> bool {
    a.len() == b.len()
        && a.iter()
            .all(|(key, value)| key == "count" || b.get(key) == Some(value))
}

pub(crate) fn different_input(before: &Option<Compound>, after: &Option<Compound>) -> bool {
    match (before, after) {
        (Some(before), Some(after)) => !same_resource(before, after),
        (None, None) => false,
        _ => true,
    }
}

fn remove_one(slot: &mut Option<Compound>) -> Option<()> {
    let stack = slot.as_mut()?;
    let count = count(stack)?;
    if count == 1 {
        *slot = None;
    } else {
        stack.insert("count".into(), Value::Int((count - 1) as i32));
    }
    Some(())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    pub(crate) slots: [Option<Compound>; 3],
    pub(crate) burn: u32,
    pub(crate) progress: u32,
    pub(crate) xp: f32,
    recipe: String,
    recipes_used: BTreeMap<String, i32>,
    pub(crate) disabled: bool,
}

impl State {
    pub(crate) fn read(upgrade: &Compound) -> Option<Self> {
        let Some(custom) = filters::compound(upgrade, "components")
            .and_then(|components| filters::compound(components, DATA))
        else {
            return Some(Self::default());
        };
        let Some(value) = custom.get(STATE) else {
            return Some(Self::default());
        };
        let Value::Compound(data) = value else {
            return None;
        };
        let mut state = Self {
            burn: int(data, "burn")?,
            progress: int(data, "progress")?,
            xp: match data.get("xp") {
                Some(Value::Float(xp)) if xp.is_finite() && *xp >= 0.0 => *xp,
                None => 0.0,
                _ => return None,
            },
            recipe: filters::string(data, "recipe", "").to_owned(),
            recipes_used: if automatic(upgrade) {
                BTreeMap::new()
            } else {
                read_recipes_used(data).unwrap_or_default()
            },
            disabled: filters::flag(data, "disabled"),
            ..Self::default()
        };
        if let Some(value) = data.get("Items") {
            let Value::List(items) = value else {
                return None;
            };
            for item in items {
                let Value::Compound(mut stack) = item.clone() else {
                    return None;
                };
                let Some(Value::Byte(slot)) = stack.remove("Slot") else {
                    return None;
                };
                crate::inventory::normalize(&mut stack);
                count(&stack)?;
                filters::item_id(&stack)?;
                if state
                    .slots
                    .get_mut(usize::from(slot.cast_unsigned()))?
                    .replace(stack)
                    .is_some()
                {
                    return None;
                }
            }
        }
        Some(state)
    }

    pub(crate) fn write(&self, upgrade: &mut Compound) -> Option<()> {
        let custom = filters::make_compound(filters::make_compound(upgrade, "components")?, DATA)?;
        let items = self
            .slots
            .iter()
            .enumerate()
            .filter_map(|(slot, stack)| {
                let mut stack = stack.clone()?;
                stack.insert("Slot".into(), Value::Byte(slot as i8));
                Some(Value::Compound(stack))
            })
            .collect();
        let mut data = Compound::from([
            ("Items".into(), Value::List(items)),
            ("burn".into(), Value::Int(i32::try_from(self.burn).ok()?)),
            (
                "progress".into(),
                Value::Int(i32::try_from(self.progress).ok()?),
            ),
            ("xp".into(), Value::Float(self.xp)),
            ("recipe".into(), Value::String(self.recipe.clone())),
            ("disabled".into(), Value::Byte(i8::from(self.disabled))),
        ]);
        if !self.recipes_used.is_empty() {
            data.insert(
                "recipesUsed".into(),
                Value::Compound(
                    self.recipes_used
                        .iter()
                        .map(|(id, count)| (id.clone(), Value::Int(*count)))
                        .collect(),
                ),
            );
        }
        custom.insert(STATE.into(), Value::Compound(data));
        Some(())
    }

    pub(crate) fn take_recipe_ids(&mut self) -> Vec<String> {
        std::mem::take(&mut self.recipes_used).into_keys().collect()
    }

    fn next_recipe_use(&self, id: &str) -> Option<i32> {
        if !valid_recipe_id(id) {
            return None;
        }
        match self.recipes_used.get(id) {
            Some(uses) => uses.checked_add(1),
            None if self.recipes_used.len() < MAX_RECIPE_IDS => Some(1),
            None => None,
        }
    }

    pub(crate) fn reset_input(&mut self) {
        self.progress = 0;
        self.recipe.clear();
    }

    fn active(&self) -> bool {
        !self.disabled
            && (self.burn != 0
                || self.progress != 0
                || self.slots[0].is_some() && self.slots[1].is_some())
    }

    fn advance(
        &mut self,
        mut ticks: u32,
        record_recipes: bool,
        recipe: impl Fn(&Compound) -> Option<CookingRecipe>,
        fuel: impl Fn(&Compound) -> Option<(u32, Vec<u8>)>,
        limit: impl Fn(&Compound) -> Option<u32>,
    ) {
        if self.disabled {
            return;
        }
        while ticks != 0 {
            let Some(recipe) = self.slots[0].as_ref().and_then(&recipe) else {
                self.burn = self.burn.saturating_sub(ticks);
                self.reset_input();
                return;
            };
            if self.recipe != recipe.id {
                self.recipe.clone_from(&recipe.id);
                self.progress = 0;
            }
            let output = decode_stack(&recipe.result).and_then(|mut result| {
                let n = count(&result)?;
                let n = if let Some(old) = &self.slots[2] {
                    if !same_resource(old, &result) {
                        return None;
                    }
                    n.checked_add(count(old)?)?
                } else {
                    n
                };
                if n > limit(&result)? {
                    return None;
                }
                result.insert("count".into(), Value::Int(i32::try_from(n).ok()?));
                Some(result)
            });
            if self.burn == 0
                && output.is_some()
                && let Some(fuel_stack) = self.slots[1].as_ref()
                && let Some((burn, remainder)) = fuel(fuel_stack)
                && burn != 0
            {
                if remainder.is_empty() {
                    if remove_one(&mut self.slots[1]).is_none() {
                        return;
                    }
                } else if count(fuel_stack) == Some(1) {
                    let Some(remainder) = decode_stack(&remainder) else {
                        return;
                    };
                    self.slots[1] = Some(remainder);
                } else {
                    // A returned container cannot overwrite other fuel.
                    return;
                }
                self.burn = burn;
            }
            if self.burn == 0 {
                self.progress = self.progress.saturating_sub(ticks.saturating_mul(2));
                return;
            }
            let elapsed = ticks.min(self.burn);
            if let Some(output) = output {
                let elapsed = elapsed.min(recipe.ticks.max(1).saturating_sub(self.progress).max(1));
                self.burn -= elapsed;
                ticks -= elapsed;
                self.progress = self.progress.saturating_add(elapsed);
                if self.progress >= recipe.ticks.max(1) {
                    // Award proof bounds never prevent an otherwise valid
                    // recipe from completing its existing input/output and XP.
                    let next_use = if record_recipes {
                        self.next_recipe_use(&recipe.id)
                    } else {
                        None
                    };
                    if self.slots[0].as_ref().and_then(filters::item_id)
                        == Some("minecraft:wet_sponge")
                        && self.slots[1].as_ref().and_then(filters::item_id)
                            == Some("minecraft:bucket")
                        && self.slots[1].as_ref().and_then(count) == Some(1)
                    {
                        self.slots[1] = Some(Compound::from([
                            ("id".into(), Value::String("minecraft:water_bucket".into())),
                            ("count".into(), Value::Int(1)),
                        ]));
                    }
                    if remove_one(&mut self.slots[0]).is_none() {
                        return;
                    }
                    self.slots[2] = Some(output);
                    if let Some(uses) = next_use {
                        self.recipes_used.insert(recipe.id, uses);
                    }
                    self.xp += recipe.experience;
                    self.progress = 0;
                }
            } else {
                self.burn -= elapsed;
                ticks -= elapsed;
            }
        }
    }
}

fn valid_recipe_id(id: &str) -> bool {
    let simple =
        |byte: u8| byte.is_ascii_lowercase() || byte.is_ascii_digit() || b"_.-".contains(&byte);
    id.len() <= 256
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && namespace.bytes().all(simple)
                && !path.is_empty()
                && path.bytes().all(|byte| simple(byte) || byte == b'/')
        })
}

fn read_recipes_used(data: &Compound) -> Option<BTreeMap<String, i32>> {
    match data.get("recipesUsed") {
        None => Some(BTreeMap::new()),
        Some(Value::Compound(entries)) if entries.len() <= MAX_RECIPE_IDS => entries
            .iter()
            .map(|(id, value)| match value {
                Value::Int(uses) if *uses > 0 && valid_recipe_id(id) => Some((id.clone(), *uses)),
                _ => None,
            })
            .collect(),
        _ => None,
    }
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let container = Container::load(world, pos);
    let data = container
        .as_ref()
        .filter(|c| c.is_tick_owner())
        .and_then(|c| fastnbt::from_bytes::<Compound>(c.data()).ok());
    let slots = container.as_ref().zip(data.as_ref()).and_then(|(c, data)| {
        stack_upgrades::read_slots(data, crate::upgrade_slots::count(c.storage, data))
    });
    reconcile_loaded(world, pos, container.as_ref(), slots.as_deref());
}

pub(crate) fn unload(world: World<'_>, pos: Pos) {
    if !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    if let Ok(mut schedule) = SCHEDULE.lock() {
        if let Some(positions) = schedule.get_mut(&world.id()) {
            positions.remove(&pos);
        }
        HAS_SCHEDULE.store(
            schedule.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
    }
}

pub(crate) fn reconcile_loaded(
    world: World<'_>,
    pos: Pos,
    container: Option<&Container>,
    slots: Option<&[Option<Compound>]>,
) {
    let Some(container) = container else {
        set_active(world, pos, false);
        return;
    };
    if container.is_tick_owner() {
        update_active_slots(world, container.position, slots);
        return;
    }

    // Menus on a secondary can edit the shared job. Only the loaded
    // physical primary is allowed to schedule it, regardless of the editor.
    set_active(world, container.position, false);
    let Some(bank) = container.shared_bank() else {
        return;
    };
    let Some((dimension, primary_pos)) = bank.primary_address() else {
        return;
    };
    let update = |primary_world: World<'_>| {
        let Some(primary) = Container::load(primary_world, primary_pos) else {
            return;
        };
        if primary.position == primary_pos
            && primary.is_tick_owner()
            && primary.shared_bank_id() == Some(bank.id())
        {
            update_active(primary_world, &primary);
        }
    };
    if world.dimension_id() == Some(dimension) {
        update(world);
    } else if let Ok(worlds) = moddedmc_api::content::loaded_worlds::require() {
        worlds.with_world(dimension, update);
    }
}

fn update_active(world: World<'_>, container: &Container) {
    let slots = fastnbt::from_bytes::<Compound>(container.data())
        .ok()
        .and_then(|data| {
            stack_upgrades::read_slots(&data, crate::upgrade_slots::count(container.storage, &data))
        });
    update_active_slots(world, container.position, slots.as_deref());
}

fn update_active_slots(world: World<'_>, pos: Pos, slots: Option<&[Option<Compound>]>) {
    let active = slots.is_some_and(|slots| {
        slots.iter().flatten().any(|upgrade| {
            kind_for_upgrade(upgrade).is_some()
                && State::read(upgrade)
                    .is_some_and(|state| state.active() || automatic(upgrade) && !state.disabled)
        })
    });
    set_active(world, pos, active);
}

fn set_active(world: World<'_>, pos: Pos, active: bool) {
    if let Ok(mut schedule) = SCHEDULE.lock() {
        if active {
            schedule
                .entry(world.id())
                .or_default()
                .entry(pos)
                .or_insert(None);
        } else if let Some(positions) = schedule.get_mut(&world.id()) {
            positions.remove(&pos);
        }
        HAS_SCHEDULE.store(
            schedule.values().any(|positions| !positions.is_empty()),
            Ordering::Release,
        );
    }
}
pub(crate) fn tick_scheduled(world: World<'_>, now: u64) {
    if !HAS_SCHEDULE.load(Ordering::Acquire) {
        return;
    }
    let due = SCHEDULE
        .lock()
        .ok()
        .and_then(|mut schedule| {
            let positions = schedule.get_mut(&world.id())?;
            Some(
                positions
                    .iter_mut()
                    .filter_map(|(&pos, last)| {
                        let elapsed = last.map_or(1, |last| now.saturating_sub(last));
                        if last.is_some() && elapsed < INTERVAL {
                            return None;
                        }
                        *last = Some(now);
                        Some((pos, elapsed.min(INTERVAL) as u32))
                    })
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    for (pos, elapsed) in due {
        process(world, pos, elapsed);
    }
}

fn process(world: World<'_>, pos: Pos, elapsed: u32) -> Option<()> {
    let Some(container) = Container::load(world, pos) else {
        set_active(world, pos, false);
        return None;
    };
    if container.position != pos || !container.is_tick_owner() {
        set_active(world, pos, false);
        return None;
    }
    let mut inventory = container.inventory()?;
    let mut upgrades = stack_upgrades::read_slots(
        inventory.entity_data(),
        crate::upgrade_slots::count(container.storage, inventory.entity_data()),
    )?;
    let craft = crafting::require().ok()?;
    let stacks = API.get()?.stacks;
    let mut updated = false;
    let mut active = false;
    for upgrade in upgrades.iter_mut().flatten() {
        let Some(kind) = kind_for_upgrade(upgrade) else {
            continue;
        };
        let Some(mut state) = State::read(upgrade) else {
            continue;
        };
        let before = state.clone();
        let automatic = automatic(upgrade);
        let config = config(kind, automatic);
        if automatic && !state.disabled {
            auto_cooking::transfer(
                world,
                kind,
                upgrade,
                container.storage,
                &mut inventory,
                &mut state,
            );
        }
        state.advance(
            elapsed,
            !automatic,
            |input| {
                let mut recipe = craft.cooking_recipe(world, kind, &bytes(input)?)?;
                let modifier = if kind == CookingKind::Smelting {
                    1.0
                } else {
                    0.5
                };
                recipe.ticks = (f64::from(recipe.ticks) * modifier / config.speed).max(1.0) as u32;
                Some(recipe)
            },
            |input| {
                let (ticks, remainder) = craft.cooking_fuel(kind, &bytes(input)?)?;
                Some((
                    (f64::from(ticks) * config.efficiency / config.speed) as u32,
                    remainder,
                ))
            },
            |item| Some(stacks.info(&bytes(item)?)?.max_count),
        );
        active |= state.active() || automatic && !state.disabled;
        if state != before {
            state.write(upgrade)?;
            updated = true;
        }
    }
    if updated {
        stack_upgrades::write_slots(inventory.entity_data_mut(), upgrades);
        if !container.commit(world, inventory) {
            return None;
        }
        container.update_comparators(world);
        if container.storage.is_limited() {
            crate::limited_visual::changed(world, pos);
        }
        pages::schedule_refresh(world, pos);
        upgrade_menu::refresh_cooking(world, pos, container.shared_bank_id());
    }
    if !active {
        changed(world, pos);
    }
    Some(())
}

pub(crate) fn accepts_slot(
    world: World<'_>,
    kind: CookingKind,
    index: usize,
    item: &Compound,
) -> bool {
    let Some(raw) = bytes(item) else { return false };
    let Ok(craft) = crafting::require() else {
        return false;
    };
    match index {
        0 => craft.cooking_recipe(world, kind, &raw).is_some(),
        1 => craft.cooking_fuel(kind, &raw).is_some(),
        _ => false,
    }
}

pub(crate) fn valid_replacement(
    world: World<'_>,
    kind: CookingKind,
    index: usize,
    before: &Option<Compound>,
    after: &Option<Compound>,
) -> bool {
    let Some(after) = after else { return true };
    let Some(raw) = bytes(after) else {
        return false;
    };
    if !API
        .get()
        .and_then(|api| api.stacks.info(&raw))
        .is_some_and(|info| count(after).is_some_and(|n| n <= info.max_count))
    {
        return false;
    }
    before.as_ref().is_some_and(|before| {
        same_resource(before, after) && (index != 2 || count(after) <= count(before))
    }) || accepts_slot(world, kind, index, after)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn manual_recipe_history_follows_completed_same_output_recipes_across_save_and_take() {
        let stack = |id: &str, count| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let a = "minecraft:iron_ingot_from_smelting_raw_iron";
        let b = "minecraft:iron_ingot_from_smelting_iron_ore";
        let output = bytes(&stack("minecraft:iron_ingot", 1)).unwrap();
        let recipe = |id: &str| CookingRecipe {
            id: id.into(),
            result: output.clone(),
            ticks: 1,
            experience: 0.7,
        };
        let mut state = State::default();
        let mut upgrade = stack("sophisticatedstorage:smelting_upgrade", 1);
        state.slots[0] = Some(stack("minecraft:raw_iron", 2));
        state.slots[1] = Some(stack("minecraft:coal", 1));
        state.advance(
            2,
            true,
            |_| Some(recipe(a)),
            |_| Some((100, vec![])),
            |_| Some(64),
        );
        assert_eq!(state.recipes_used, BTreeMap::from([(a.to_owned(), 2)]));
        state.write(&mut upgrade).unwrap();
        let mut state = State::read(&upgrade).unwrap();
        state.slots[0] = Some(stack("minecraft:iron_ore", 1));
        state.reset_input();
        state.advance(1, true, |_| Some(recipe(b)), |_| None, |_| Some(64));
        assert_eq!(state.slots[2].as_ref().and_then(count), Some(3));
        state.write(&mut upgrade).unwrap();
        let mut state = State::read(&upgrade).unwrap();
        assert_eq!(
            state.recipes_used,
            BTreeMap::from([(b.to_owned(), 1), (a.to_owned(), 2)])
        );
        assert_eq!(state.take_recipe_ids(), vec![b.to_owned(), a.to_owned()]);
        assert!(state.take_recipe_ids().is_empty());
        state.write(&mut upgrade).unwrap();
        assert!(State::read(&upgrade).unwrap().recipes_used.is_empty());

        let mut automatic = State::default();
        automatic.slots[0] = Some(stack("minecraft:raw_iron", 1));
        automatic.slots[1] = Some(stack("minecraft:coal", 1));
        automatic.advance(
            1,
            false,
            |_| Some(recipe(a)),
            |_| Some((100, vec![])),
            |_| Some(64),
        );
        assert_eq!(automatic.slots[2].as_ref().and_then(count), Some(1));
        assert!(automatic.recipes_used.is_empty());
    }

    #[test]
    fn malformed_manual_recipe_history_is_not_treated_as_a_valid_claim() {
        let mut upgrade = Compound::from([(
            "id".into(),
            Value::String("sophisticatedstorage:smelting_upgrade".into()),
        )]);
        State::default().write(&mut upgrade).unwrap();
        let state = filters::compound(&upgrade, "components")
            .and_then(|components| filters::compound(components, DATA))
            .and_then(|custom| filters::compound(custom, STATE))
            .unwrap();
        assert!(!state.contains_key("recipesUsed"));
        let original = State::read(&upgrade).unwrap();
        for (id, count) in [
            ("minecraft:recipe", Value::Int(0)),
            ("minecraft:recipe", Value::Byte(1)),
            ("not_a_resource", Value::Int(1)),
        ] {
            let mut invalid = upgrade.clone();
            let custom = filters::make_compound(
                filters::make_compound(&mut invalid, "components").unwrap(),
                DATA,
            )
            .unwrap();
            filters::make_compound(custom, STATE).unwrap().insert(
                "recipesUsed".into(),
                Value::Compound(Compound::from([(id.to_owned(), count)])),
            );
            assert_eq!(State::read(&invalid), Some(original.clone()));
        }
    }

    #[test]
    fn unrecordable_recipe_ids_never_block_completed_output_or_xp() {
        let stack = |id: &str| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ])
        };
        let output = bytes(&stack("minecraft:iron_ingot")).unwrap();
        let long_id = format!("fixture:{}", "a".repeat(249));
        let mut state = State::default();
        state.slots[0] = Some(stack("minecraft:raw_iron"));
        state.slots[1] = Some(stack("minecraft:coal"));
        state.advance(
            1,
            true,
            |_| {
                Some(CookingRecipe {
                    id: long_id.clone(),
                    result: output.clone(),
                    ticks: 1,
                    experience: 1.0,
                })
            },
            |_| Some((100, vec![])),
            |_| Some(64),
        );
        assert!(state.slots[0].is_none());
        assert_eq!(state.slots[2].as_ref().and_then(count), Some(1));
        assert_eq!(state.xp.to_bits(), 1.0f32.to_bits());
        assert!(state.take_recipe_ids().is_empty());

        state.recipes_used = (0..MAX_RECIPE_IDS)
            .map(|index| (format!("fixture:recipe_{index}"), 1))
            .collect();
        assert_eq!(state.next_recipe_use("fixture:new"), None);
        assert_eq!(state.next_recipe_use("fixture:recipe_0"), Some(2));
        state
            .recipes_used
            .insert("fixture:recipe_0".into(), i32::MAX);
        assert_eq!(state.next_recipe_use("fixture:recipe_0"), None);
        let claims = state.recipes_used.clone();
        state.slots[0] = Some(stack("minecraft:raw_iron"));
        state.reset_input();
        state.advance(
            1,
            true,
            |_| {
                Some(CookingRecipe {
                    id: "fixture:new".into(),
                    result: output.clone(),
                    ticks: 1,
                    experience: 1.0,
                })
            },
            |_| None,
            |_| Some(64),
        );
        assert!(state.slots[0].is_none());
        assert_eq!(state.slots[2].as_ref().and_then(count), Some(2));
        assert_eq!(state.xp.to_bits(), 2.0f32.to_bits());
        assert_eq!(state.recipes_used, claims);
    }

    #[test]
    fn cooking_overrides_keep_unspecified_release_fields_and_other_tiers() {
        let defaults = release_configs();
        let configs = parse_config(
            br#"{"smeltingUpgrade":{"smeltingSpeedMultiplier":4.0},
                 "autoSmokingUpgrade":{"fuelEfficiencyMultiplier":0.25,"inputFilterSlots":20}}"#,
        )
        .unwrap();
        assert_eq!(configs[0].speed, 4.0);
        assert_eq!(configs[0].efficiency, defaults[0].efficiency);
        assert_eq!(configs[3].filter_slots, defaults[3].filter_slots);
        assert_eq!(configs[4].speed, defaults[4].speed);
        assert_eq!(configs[4].efficiency, 0.25);
        assert_eq!(configs[4].filter_slots, [20, defaults[4].filter_slots[1]]);
        assert_eq!(configs[5].filter_slots, defaults[5].filter_slots);
    }

    #[test]
    fn invalid_cooking_overrides_cannot_apply_a_partial_profile() {
        for source in [
            r#"{"smokingUpgrade":{"smeltingSpeedMultiplier":4.1}}"#,
            r#"{"autoBlastingUpgrade":{"fuelEfficiencyMultiplier":0.24}}"#,
            r#"{"autoSmeltingUpgrade":{"inputFilterSlots":0}}"#,
            r#"{"smeltingUpgrade":{"smeltingSpeedMultiplier":2},"autoSmokingUpgrade":{"fuelFilterSlots":21}}"#,
        ] {
            assert!(parse_config(source.as_bytes()).is_none());
        }
    }
}
