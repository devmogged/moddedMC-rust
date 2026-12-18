//! Installed furnace upgrades keep their inventory and remaining work on the
//! upgrade stack, so moving or packing the storage never loses a cooking job.
use std::{
    collections::HashMap,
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
#[derive(Clone, Copy, PartialEq, Eq)]
struct Bank {
    incarnation: u64,
    partner: Option<(Pos, u64)>,
}

impl Bank {
    fn read(container: &Container) -> Self {
        Self {
            incarnation: container.snapshot.incarnation,
            partner: container
                .other
                .as_ref()
                .map(|(pos, snapshot)| (*pos, snapshot.incarnation)),
        }
    }

    fn touches(self, primary: Pos, pos: Pos) -> bool {
        primary == pos || self.partner.is_some_and(|(other, _)| other == pos)
    }
}

struct Clock {
    bank: Bank,
    last: Option<u64>,
}

impl Clock {
    fn bind(&mut self, bank: Bank) {
        if self.bank != bank {
            self.bank = bank;
            self.last = None;
        }
    }

    fn advance(&mut self, now: u64) -> Option<u32> {
        let elapsed = self.last.map_or(1, |last| now.saturating_sub(last));
        if self.last.is_some() && elapsed < INTERVAL {
            return None;
        }
        self.last = Some(now);
        Some(elapsed.min(INTERVAL) as u32)
    }
}

type Schedule = HashMap<usize, HashMap<Pos, Clock>>;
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
    recipe_match: Option<Compound>,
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
            recipe_match: filters::compound(data, "recipe_match")
                .filter(|stamp| !stamp.is_empty())
                .cloned(),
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
        custom.insert(
            STATE.into(),
            Value::Compound(Compound::from([
                ("Items".into(), Value::List(items)),
                ("burn".into(), Value::Int(i32::try_from(self.burn).ok()?)),
                (
                    "progress".into(),
                    Value::Int(i32::try_from(self.progress).ok()?),
                ),
                ("xp".into(), Value::Float(self.xp)),
                ("recipe".into(), Value::String(self.recipe.clone())),
                (
                    "recipe_match".into(),
                    Value::Compound(self.recipe_match.clone().unwrap_or_default()),
                ),
                ("disabled".into(), Value::Byte(i8::from(self.disabled))),
            ])),
        );
        Some(())
    }

    pub(crate) fn reset_input(&mut self) {
        self.progress = 0;
        self.recipe.clear();
        self.recipe_match = None;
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
        recipe: impl Fn(&Compound) -> Option<CookingRecipe>,
        fuel: impl Fn(&Compound) -> Option<(u32, Vec<u8>)>,
        limit: impl Fn(&Compound) -> Option<u32>,
    ) {
        if self.disabled {
            return;
        }
        while ticks != 0 {
            let Some((input, recipe, result)) = self.slots[0].as_ref().and_then(|input| {
                let matched = recipe(input)?;
                let result = decode_stack(&matched.result)?;
                Some((input, matched, result))
            }) else {
                self.burn = self.burn.saturating_sub(ticks);
                self.reset_input();
                return;
            };
            // Datapack reload can preserve the ID while changing the cooking
            // result, effective duration or XP. Only bank progress for the
            // exact recipe and input resource under which it accrued.
            let duration = Value::Long(i64::from(recipe.ticks.max(1)));
            let experience = Value::Long(i64::from(recipe.experience.to_bits()));
            let matching = self.recipe_match.as_ref().is_some_and(|stamp| {
                filters::compound(stamp, "input")
                    .is_some_and(|previous| same_resource(previous, input))
                    && filters::compound(stamp, "result") == Some(&result)
                    && stamp.get("ticks") == Some(&duration)
                    && stamp.get("xp_bits") == Some(&experience)
            });
            if self.recipe != recipe.id || !matching {
                self.recipe.clone_from(&recipe.id);
                self.recipe_match = Some(Compound::from([
                    ("input".into(), Value::Compound(input.clone())),
                    ("result".into(), Value::Compound(result.clone())),
                    ("ticks".into(), duration),
                    ("xp_bits".into(), experience),
                ]));
                self.progress = 0;
            }
            let output = Some(result).and_then(|mut result| {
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
    let active = Container::load(world, pos).and_then(|container| {
        let inventory = container.inventory()?;
        let slots = stack_upgrades::read_slots(
            inventory.entity_data(),
            crate::upgrade_slots::count(container.storage, inventory.entity_data()),
        )?;
        Some((
            container.position,
            Bank::read(&container),
            slots.iter().flatten().any(|upgrade| {
                kind_for_upgrade(upgrade).is_some()
                    && State::read(upgrade).is_some_and(|state| {
                        state.active() || automatic(upgrade) && !state.disabled
                    })
            }),
        ))
    });
    if let Ok(mut schedule) = SCHEDULE.lock() {
        let positions = schedule.entry(world.id()).or_default();
        match active {
            Some((owner, bank, true)) => {
                if let Some((partner, _)) = bank.partner {
                    positions.remove(&partner);
                }
                positions
                    .entry(owner)
                    .or_insert(Clock { bank, last: None })
                    .bind(bank);
            }
            Some((owner, bank, false)) => {
                positions.remove(&owner);
                if let Some((partner, _)) = bank.partner {
                    positions.remove(&partner);
                }
            }
            None => {
                positions.retain(|owner, clock| !clock.bank.touches(*owner, pos));
            }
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
                    positions.retain(|owner, clock| !clock.bank.touches(*owner, event.position));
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
                    .filter_map(|(&pos, clock)| Some((pos, clock.bank, clock.advance(now)?)))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    for (pos, bank, elapsed) in due {
        process(world, pos, bank, elapsed);
    }
}

fn process(world: World<'_>, pos: Pos, bank: Bank, elapsed: u32) -> Option<()> {
    let container = Container::load(world, pos)?;
    if container.position != pos || Bank::read(&container) != bank {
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
        upgrade_menu::refresh(world, pos);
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
    fn cooker_clock_does_not_follow_a_replaced_partner() {
        let primary = Pos {
            x: 15,
            y: 100,
            z: 0,
        };
        let partner = Pos {
            x: 16,
            y: 100,
            z: 0,
        };
        let bank = Bank {
            incarnation: 71,
            partner: Some((partner, 72)),
        };
        let mut clock = Clock { bank, last: None };
        assert!(bank.touches(primary, primary));
        assert!(bank.touches(primary, partner));
        assert!(!bank.touches(primary, Pos { x: 17, ..partner }));
        assert_eq!(clock.advance(100), Some(1));
        clock.bind(bank);
        assert_eq!(clock.advance(102), None);
        assert_eq!(clock.advance(110), Some(10));
        clock.bind(Bank {
            partner: Some((partner, 73)),
            ..bank
        });
        assert_eq!(clock.advance(118), Some(1));
        assert_eq!(clock.advance(128), Some(10));
    }

    #[test]
    fn same_id_recipe_revision_cannot_spend_pre_reload_progress() {
        let item = |id: &str| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ])
        };
        let mut upgrade = item("sophisticatedstorage:smelting_upgrade");
        let mut state = State {
            slots: [Some(item("minecraft:raw_iron")), None, None],
            burn: 100,
            ..State::default()
        };
        let recipe = |result: &str, ticks| CookingRecipe {
            result: bytes(&item(result)).expect("encode result"),
            id: "test:same_recipe".into(),
            ticks,
            experience: 0.5,
        };
        state.advance(
            8,
            |_| Some(recipe("minecraft:iron_ingot", 10)),
            |_| None,
            |_| Some(64),
        );
        state.write(&mut upgrade).expect("save active recipe");
        let mut resumed = State::read(&upgrade).expect("read active recipe");
        assert_eq!(resumed.progress, 8);
        resumed.advance(
            1,
            |_| Some(recipe("minecraft:iron_ingot", 10)),
            |_| None,
            |_| Some(64),
        );
        assert_eq!(resumed.progress, 9);
        resumed.advance(
            1,
            |_| Some(recipe("minecraft:gold_ingot", 10)),
            |_| None,
            |_| Some(64),
        );
        assert_eq!(resumed.progress, 1);
        assert!(resumed.slots[0].is_some());
        assert!(resumed.slots[2].is_none());
        assert_eq!(resumed.burn, 90);
        assert_eq!(resumed.xp, 0.0);
        resumed.advance(
            9,
            |_| Some(recipe("minecraft:gold_ingot", 10)),
            |_| None,
            |_| Some(64),
        );
        assert!(resumed.slots[0].is_none());
        assert_eq!(
            resumed.slots[2].as_ref().and_then(filters::item_id),
            Some("minecraft:gold_ingot")
        );
        assert_eq!(resumed.xp, 0.5);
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
