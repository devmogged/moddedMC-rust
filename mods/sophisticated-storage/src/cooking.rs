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
    content::{self, ContentEvent, World},
    crafting::{self, CookingKind, CookingRecipe},
};

use crate::{
    API, auto_cooking,
    blocks::storage,
    double_chests::Container,
    filters,
    inventory::{Compound, decode_stack},
    pages, release_settings as release, stack_upgrades, upgrade_menu,
};

const DATA: &str = "minecraft:custom_data";
const STATE: &str = "sophisticatedstorage:cooking";
const USED_RECIPES: &str = "used_recipes";
const MAX_USED_RECIPES: usize = 4096;
const INTERVAL: u64 = 10;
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
    used_recipes: BTreeMap<String, u32>,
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
            disabled: filters::flag(data, "disabled"),
            ..Self::default()
        };
        // Invalid recipe proof must not discard otherwise valid saved cargo or XP.
        // Decode the entire bounded field or retain no award candidates; never
        // accept a valid-looking prefix of a malformed ledger.
        state.used_recipes = data
            .get(USED_RECIPES)
            .and_then(read_used_recipes)
            .unwrap_or_default();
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
        let manual = !automatic(upgrade);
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
        if manual && !self.used_recipes.is_empty() {
            let recipes = self
                .used_recipes
                .iter()
                .map(|(id, count)| Some((id.clone(), Value::Int(i32::try_from(*count).ok()?))))
                .collect::<Option<Compound>>()?;
            data.insert(USED_RECIPES.into(), Value::Compound(recipes));
        }
        custom.insert(STATE.into(), Value::Compound(data));
        Some(())
    }

    pub(crate) fn reset_input(&mut self) {
        self.progress = 0;
        self.recipe.clear();
    }

    /// A real result take settles the entire accumulated recipe ledger once,
    /// independently of the output count and the stored experience balance.
    pub(crate) fn take_used_recipe_ids(&mut self) -> Vec<String> {
        std::mem::take(&mut self.used_recipes).into_keys().collect()
    }

    fn next_used_recipe(&self, id: &str) -> Option<u32> {
        if !valid_recipe_id(id)
            || !self.used_recipes.contains_key(id) && self.used_recipes.len() >= MAX_USED_RECIPES
        {
            return None;
        }
        let next = self
            .used_recipes
            .get(id)
            .copied()
            .unwrap_or_default()
            .checked_add(1)?;
        i32::try_from(next).ok().map(|_| next)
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
        record_used: bool,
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
            let next_used = if record_used {
                self.next_used_recipe(&recipe.id)
            } else {
                None
            };
            let output = decode_stack(&recipe.result).and_then(|mut result| {
                if record_used && next_used.is_none() {
                    return None;
                }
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
                    if let Some(next) = next_used {
                        self.used_recipes.insert(recipe.id, next);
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

fn read_used_recipes(value: &Value) -> Option<BTreeMap<String, u32>> {
    let Value::Compound(recipes) = value else {
        return None;
    };
    if recipes.len() > MAX_USED_RECIPES {
        return None;
    }
    recipes
        .iter()
        .map(|(id, value)| {
            let Value::Int(count) = value else {
                return None;
            };
            if !valid_recipe_id(id) || *count <= 0 {
                return None;
            }
            Some((id.clone(), u32::try_from(*count).ok()?))
        })
        .collect()
}

fn valid_recipe_id(id: &str) -> bool {
    id.len() <= 256 && crate::resource_id(id)
}

pub(crate) fn changed(world: World<'_>, pos: Pos) {
    let Some(container) = Container::load(world, pos) else {
        set_active(world, pos, false);
        return;
    };
    if container.is_tick_owner() {
        update_active(world, &container);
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
    let active = container.inventory().is_some_and(|inventory| {
        let data = inventory.entity_data();
        stack_upgrades::read_slots(data, crate::upgrade_slots::count(container.storage, data))
            .is_some_and(|slots| {
                slots.iter().flatten().any(|upgrade| {
                    kind_for_upgrade(upgrade).is_some()
                        && State::read(upgrade).is_some_and(|state| {
                            state.active() || automatic(upgrade) && !state.disabled
                        })
                })
            })
    });
    set_active(world, container.position, active);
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
pub(crate) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if HAS_SCHEDULE.load(Ordering::Acquire)
                && let Ok(mut schedule) = SCHEDULE.lock()
            {
                if let Some(positions) = schedule.get_mut(&world.id()) {
                    positions.remove(&event.position);
                }
                HAS_SCHEDULE.store(
                    schedule.values().any(|positions| !positions.is_empty()),
                    Ordering::Release,
                );
            }
        } else if storage(event.state).is_some() || storage(event.previous).is_some() {
            changed(world, event.position);
        }
    }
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
    fn manual_completed_recipe_ledger_roundtrips_and_settles_once() -> Result<(), &'static str> {
        let stack = |id: &str, count| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let result = bytes(&stack("minecraft:gold_ingot", 1)).ok_or("result")?;
        let recipe = |input: &Compound| {
            let (id, experience) = match filters::item_id(input)? {
                "minecraft:potato" => ("fixture:live", 1.0),
                "minecraft:carrot" => ("fixture:retired", 128.0),
                _ => return None,
            };
            Some(CookingRecipe {
                id: id.into(),
                result: result.clone(),
                ticks: 1,
                experience,
            })
        };
        let mut state = State {
            burn: 3,
            ..State::default()
        };
        state.slots[0] = Some(stack("minecraft:potato", 2));
        state.advance(2, true, recipe, |_| None, |_| Some(64));
        assert_eq!(state.used_recipes.get("fixture:live"), Some(&2));
        assert_eq!(state.slots[0], None);
        state.reset_input();
        state.slots[0] = Some(stack("minecraft:carrot", 1));
        state.advance(1, true, recipe, |_| None, |_| Some(64));
        assert_eq!(state.used_recipes.get("fixture:retired"), Some(&1));
        assert_eq!(state.slots[2], Some(stack("minecraft:gold_ingot", 3)));
        assert_eq!(state.xp, 130.0);
        let mut upgrade = stack("sophisticatedstorage:blasting_upgrade", 1);
        assert!(State::read(&upgrade).ok_or("legacy")?.used_recipes.is_empty());
        state.write(&mut upgrade).ok_or("write")?;
        let mut state = State::read(&upgrade).ok_or("read")?;
        assert_eq!(
            state.take_used_recipe_ids(),
            ["fixture:live".to_owned(), "fixture:retired".to_owned()]
        );
        assert!(state.take_used_recipe_ids().is_empty());
        assert_eq!(state.xp, 130.0);
        state.write(&mut upgrade).ok_or("settled write")?;
        assert!(State::read(&upgrade).ok_or("settled read")?.used_recipes.is_empty());
        let mut auto = State {
            burn: 1,
            ..State::default()
        };
        auto.slots[0] = Some(stack("minecraft:potato", 1));
        auto.advance(1, false, recipe, |_| None, |_| Some(64));
        assert_eq!(auto.slots[2], Some(stack("minecraft:gold_ingot", 1)));
        assert_eq!(auto.xp, 1.0);
        assert!(auto.used_recipes.is_empty());
        assert!(auto.next_used_recipe("bad id").is_none());
        auto.used_recipes.insert("fixture:live".into(), 1);
        let mut automated = stack("sophisticatedstorage:auto_blasting_upgrade", 1);
        auto.write(&mut automated).ok_or("automation write")?;
        assert!(State::read(&automated).ok_or("automation read")?.used_recipes.is_empty());
        let settled = State::read(&upgrade).ok_or("settled preimage")?;
        assert_eq!(settled.slots[2], Some(stack("minecraft:gold_ingot", 3)));
        assert_eq!(settled.xp, 130.0);
        let malformed = [
            Value::String("not a recipe map".into()),
            Value::Compound(Compound::from([("fixture:live".into(), Value::Int(0))])),
            Value::Compound(Compound::from([
                ("fixture:live".into(), Value::Int(2)),
                ("fixture:retired".into(), Value::Int(-1)),
            ])),
            Value::Compound(Compound::from([("bad id".into(), Value::Int(2))])),
            Value::Compound(Compound::from([(
                "fixture:live".into(),
                Value::String("2".into()),
            )])),
            Value::Compound(
                (0..=MAX_USED_RECIPES)
                    .map(|index| (format!("fixture:record_{index}"), Value::Int(1)))
                    .collect(),
            ),
        ];
        for value in malformed {
            let mut damaged = upgrade.clone();
            let custom = filters::make_compound(
                filters::make_compound(&mut damaged, "components").ok_or("components")?,
                DATA,
            )
            .ok_or("custom data")?;
            let Some(Value::Compound(data)) = custom.get_mut(STATE) else {
                return Err("state data");
            };
            data.insert(USED_RECIPES.into(), value);
            let read = State::read(&damaged).ok_or("valid saved cargo and XP")?;
            assert_eq!(read, settled);
            assert!(read.used_recipes.is_empty());
        }
        for field in ["Items", "xp"] {
            let mut damaged = upgrade.clone();
            let custom = filters::make_compound(
                filters::make_compound(&mut damaged, "components").ok_or("components")?,
                DATA,
            )
            .ok_or("custom data")?;
            let Some(Value::Compound(data)) = custom.get_mut(STATE) else {
                return Err("state data");
            };
            data.insert(field.into(), Value::String("invalid unrelated field".into()));
            assert!(State::read(&damaged).is_none());
        }
        Ok(())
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
