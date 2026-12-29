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
    inventory_menu,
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
const INTERVAL: u64 = 10;
const MAX_RECIPE_CLAIMS: usize = 4096;
const MAX_RECIPE_ID_BYTES: usize = 256;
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
static MANUAL_RECIPE_AWARDS: OnceLock<bool> = OnceLock::new();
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
    let crafting = crafting::require()?;
    crafting.require_cooking()?;
    MANUAL_RECIPE_AWARDS.get_or_init(|| {
        inventory_menu::managed_cooking_awards_prepare_available()
            && inventory_menu::require_managed_content_experience().is_ok()
    });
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

pub(crate) fn recipe_awards_enabled() -> bool {
    MANUAL_RECIPE_AWARDS.get().copied().unwrap_or(false)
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

fn valid_recipe_claim_id(id: &str) -> bool {
    let ns_char =
        |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'_' | b'-' | b'.');
    id.len() <= MAX_RECIPE_ID_BYTES
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && namespace.bytes().all(ns_char)
                && !path.is_empty()
                && path.bytes().all(|c| ns_char(c) || c == b'/')
        })
}

fn recipe_claims(data: &Compound) -> Option<BTreeMap<String, u32>> {
    match data.get("recipes_used") {
        None => Some(BTreeMap::new()),
        Some(Value::Compound(entries)) if entries.len() <= MAX_RECIPE_CLAIMS => entries
            .iter()
            .map(|(id, count)| {
                let Value::Int(count) = *count else {
                    return None;
                };
                let count = u32::try_from(count).ok().filter(|&count| count != 0)?;
                valid_recipe_claim_id(id).then_some((id.clone(), count))
            })
            .collect(),
        _ => None,
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct State {
    pub(crate) slots: [Option<Compound>; 3],
    pub(crate) burn: u32,
    pub(crate) progress: u32,
    pub(crate) xp: f32,
    recipe: String,
    // Paid, completed recipe invocations, independent of progress and XP.
    recipes_used: BTreeMap<String, u32>,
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
            recipes_used: recipe_claims(data)?,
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
            let claims = self
                .recipes_used
                .iter()
                .map(|(id, count)| Some((id.clone(), Value::Int(i32::try_from(*count).ok()?))))
                .collect::<Option<Compound>>()?;
            data.insert("recipes_used".into(), Value::Compound(claims));
        }
        custom.insert(STATE.into(), Value::Compound(data));
        Some(())
    }

    fn next_recipe_count(&self, id: &str) -> Option<u32> {
        if !valid_recipe_claim_id(id) {
            return None;
        }
        match self.recipes_used.get(id) {
            Some(&count) => count
                .checked_add(1)
                .filter(|&count| count <= i32::MAX as u32),
            None if self.recipes_used.len() < MAX_RECIPE_CLAIMS => Some(1),
            None => None,
        }
    }

    fn has_recipe_claims(&self) -> bool {
        !self.recipes_used.is_empty()
    }

    // A released manual result take claims all accumulated completed IDs.
    // The V2 Host alone resolves the entire paid history against one stable
    // catalog revision. Retired IDs are still sent; only the private candidate
    // is cleared, and an unsuccessful preparation or commit discards it.
    pub(crate) fn prepare_used_recipes(&mut self, available: bool) -> Option<Option<Vec<String>>> {
        if !available {
            // An older Host without negotiated recipe awards
            // must not erase a history that has already been physically paid.
            return (!self.has_recipe_claims()).then_some(None);
        }
        Some(Some(
            std::mem::take(&mut self.recipes_used).into_keys().collect(),
        ))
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
            let claim = if record_recipes {
                // Never spend input for a completed invocation we cannot represent.
                let Some(count) = self.next_recipe_count(&recipe.id) else {
                    return;
                };
                Some(count)
            } else {
                None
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
                    if let Some(count) = claim {
                        self.recipes_used.insert(recipe.id, count);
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
            !automatic && recipe_awards_enabled(),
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
    fn only_completed_manual_recipes_persist_and_a_paid_claim_drains_exact_ids() {
        let item = |id: &str, count: i32| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
            ])
        };
        let recipe = |input: &Compound| {
            let id = match filters::item_id(input)? {
                "minecraft:raw_gold" => "minecraft:gold_ingot_from_smelting_raw_gold",
                "minecraft:feather" => "fixture:live",
                "minecraft:string" => "fixture:retired",
                _ => return None,
            };
            Some(CookingRecipe {
                result: bytes(&item("minecraft:gold_ingot", 1))?,
                id: id.into(),
                ticks: 2,
                experience: 1.0,
            })
        };
        let mut state = State {
            slots: [Some(item("minecraft:raw_gold", 2)), None, None],
            burn: 20,
            ..State::default()
        };
        state.advance(3, true, recipe, |_| None, |_| Some(64));
        assert_eq!(
            state
                .recipes_used
                .get("minecraft:gold_ingot_from_smelting_raw_gold"),
            Some(&1)
        );
        assert_eq!(state.slots[0].as_ref().and_then(count), Some(1));
        state.advance(1, true, recipe, |_| None, |_| Some(64));
        assert_eq!(
            state
                .recipes_used
                .get("minecraft:gold_ingot_from_smelting_raw_gold"),
            Some(&2)
        );
        for input in ["minecraft:feather", "minecraft:string"] {
            state.slots[0] = Some(item(input, 1));
            state.reset_input();
            state.advance(2, true, recipe, |_| None, |_| Some(64));
        }
        assert_eq!(state.slots[2].as_ref().and_then(count), Some(4));
        assert_eq!(state.xp, 4.0);
        assert_eq!(state.recipes_used.get("fixture:live"), Some(&1));
        assert_eq!(state.recipes_used.get("fixture:retired"), Some(&1));

        let mut wrapper = item("sophisticatedstorage:smelting_upgrade", 1);
        state.write(&mut wrapper).unwrap();
        let restored = State::read(&wrapper).unwrap();
        assert_eq!(restored, state);
        let mut paid = restored.clone();
        assert_eq!(
            paid.prepare_used_recipes(true),
            Some(Some(vec![
                String::from("fixture:live"),
                String::from("fixture:retired"),
                String::from("minecraft:gold_ingot_from_smelting_raw_gold"),
            ]))
        );
        assert_eq!(
            paid.prepare_used_recipes(true),
            Some(Some(Vec::<String>::new()))
        );
        let mut unavailable = restored.clone();
        assert!(unavailable.prepare_used_recipes(false).is_none());
        assert_eq!(unavailable, restored);
        assert!(restored.has_recipe_claims());
        paid.write(&mut wrapper).unwrap();
        assert!(!State::read(&wrapper).unwrap().has_recipe_claims());

        // Existing old snapshots only contain current in-progress recipe and
        // aggregate XP. Neither is evidence of any completed recipe ID.
        let custom = filters::make_compound(
            filters::make_compound(&mut wrapper, "components").unwrap(),
            DATA,
        )
        .unwrap();
        let legacy = filters::make_compound(custom, STATE).unwrap();
        legacy.insert("recipe".into(), Value::String("fixture:live".into()));
        assert!(!State::read(&wrapper).unwrap().has_recipe_claims());

        let mut automatic = State {
            slots: [Some(item("minecraft:feather", 1)), None, None],
            burn: 10,
            ..State::default()
        };
        automatic.advance(2, false, recipe, |_| None, |_| Some(64));
        assert_eq!(automatic.slots[2].as_ref().and_then(count), Some(1));
        assert_eq!(automatic.xp, 1.0);
        assert!(!automatic.has_recipe_claims());
        assert_eq!(automatic.prepare_used_recipes(false), Some(None));

        let mut blocked = State {
            slots: [
                Some(item("minecraft:raw_gold", 1)),
                None,
                Some(item("minecraft:gold_ingot", 64)),
            ],
            burn: 10,
            ..State::default()
        };
        blocked.advance(4, true, recipe, |_| None, |_| Some(64));
        assert_eq!(blocked.slots[0].as_ref().and_then(count), Some(1));
        assert_eq!(blocked.slots[2].as_ref().and_then(count), Some(64));
        assert!(!blocked.has_recipe_claims());
    }

    #[test]
    fn saved_recipe_claims_refuse_malformed_or_unbounded_values() {
        let data = |id: &str, count: Value| {
            Compound::from([(
                "recipes_used".into(),
                Value::Compound(Compound::from([(id.into(), count)])),
            )])
        };
        assert_eq!(
            recipe_claims(&data(
                "minecraft:gold_ingot_from_smelting_raw_gold",
                Value::Int(2)
            ))
            .unwrap()
            .values()
            .copied()
            .collect::<Vec<_>>(),
            [2]
        );
        for (id, count) in [
            ("missing_namespace", Value::Int(1)),
            ("Bad:recipe", Value::Int(1)),
            ("fixture:recipe", Value::Int(0)),
            ("fixture:recipe", Value::Int(-1)),
            ("fixture:recipe", Value::String("1".into())),
        ] {
            assert!(recipe_claims(&data(id, count)).is_none());
        }
        assert!(!valid_recipe_claim_id(&format!(
            "fixture:{}",
            "a".repeat(256)
        )));
        let mut state = State::default();
        state
            .recipes_used
            .insert("fixture:maximum".into(), i32::MAX as u32);
        assert!(state.next_recipe_count("fixture:maximum").is_none());
        let claims = (0..MAX_RECIPE_CLAIMS)
            .map(|index| (format!("fixture:recipe_{index}"), 1))
            .collect();
        let state = State {
            recipes_used: claims,
            ..State::default()
        };
        assert_eq!(state.next_recipe_count("fixture:recipe_0"), Some(2));
        assert!(state.next_recipe_count("fixture:new").is_none());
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
