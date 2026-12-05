//! Fabric 2.5.4 Classic Blaze Enchanter. Unlike modern enchanting, the
//! ghost template selects one weighted, compatible upgrade at a time.
use crate::{
    blaze_enchanting, effective_enchantments as registry, enchanting::LegacyRandom, experience,
};
use fastnbt::Value;
use moddedmc_api::interaction::{BlockUseResult, UseBlock};
use std::{
    collections::{HashMap, hash_map::RandomState},
    hash::{BuildHasher, Hasher},
    sync::OnceLock,
};

type Tag = HashMap<String, Value>;
const HELD: &str = "HeldItem";
const FILTER: &str = "Filter";
const ACTIVE: &str = "ActiveEnchanting";
const TIME: &str = "ProcessingTime";
const NORMAL: &str = "create_enchantment_industry:enchanting_template";
const SUPER: &str = "create_enchantment_industry:super_enchanting_template";
const APPLIED: &str = "minecraft:enchantments";
const STORED: &str = "minecraft:stored_enchantments";

#[derive(Clone, Copy)]
struct Settings {
    enabled: bool,
    capacity: u32,
    normal_cost: f64,
    special_cost: f64,
    curse_rate: f64,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            capacity: 4000,
            normal_cost: 1.,
            special_cost: 1.,
            curse_rate: 0.25,
        }
    }
}
impl Settings {
    fn parse(value: &serde_json::Value) -> Self {
        let defaults = Self::default();
        let number = |key: &str, default: f64| {
            value[key]
                .as_f64()
                .filter(|n| n.is_finite() && *n >= 0.01)
                .unwrap_or(default)
        };
        Self {
            enabled: value["classicBlazeEnchanter"]
                .as_bool()
                .unwrap_or(defaults.enabled),
            capacity: value["classicBlazeEnchanterFluidCapacity"]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .filter(|n| (1000..=i32::MAX as u32).contains(n))
                .unwrap_or(defaults.capacity),
            normal_cost: number(
                "classicBlazeEnchanterNormalEnchantingCostCoefficient",
                defaults.normal_cost,
            ),
            special_cost: number(
                "classicBlazeEnchanterSuperEnchantingCostCoefficient",
                defaults.special_cost,
            ),
            curse_rate: number(
                "classicBlazeEnchanterSuperEnchantingCurseLevelDroppingRate",
                defaults.curse_rate,
            ),
        }
    }
}
static SETTINGS: OnceLock<Settings> = OnceLock::new();
pub(super) fn load_settings() {
    let path = moddedmc_api::data_dir().join("classic.json");
    let settings = match std::fs::read(&path) {
        Ok(bytes) => match serde_json::from_slice(&bytes) {
            Ok(value) => Settings::parse(&value),
            Err(error) => {
                moddedmc_api::warn(&format!("Invalid Classic Blaze Enchanter config: {error}"));
                Settings::default()
            }
        },
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Settings::default(),
        Err(error) => {
            moddedmc_api::warn(&format!(
                "Cannot read Classic Blaze Enchanter config: {error}"
            ));
            Settings::default()
        }
    };
    let _ = SETTINGS.set(settings);
}
fn settings() -> Settings {
    SETTINGS.get().copied().unwrap_or_default()
}
pub(super) fn enabled() -> bool {
    settings().enabled
}
pub(super) fn capacity() -> u32 {
    settings().capacity
}

#[repr(C)]
struct OutputTable {
    size: usize,
    declare: unsafe extern "C" fn(
        moddedmc_api::abi::Str,
        moddedmc_api::services::create_arm_io::ExtractCallback,
    ) -> bool,
    track: unsafe extern "C" fn(moddedmc_api::abi::WorldRef, moddedmc_api::Pos, u64, bool) -> bool,
}

static OUTPUT_TABLE: OnceLock<&'static OutputTable> = OnceLock::new();

pub(super) fn declare_direct_output(selector: &str) -> bool {
    // SAFETY: matches the versioned, immutable Create service table.
    let Ok(table) = (unsafe {
        moddedmc_api::services::require::<OutputTable>("create:stationary_item_output", 1)
    }) else {
        return false;
    };
    let _ = OUTPUT_TABLE.set(table);
    // SAFETY: selector is borrowed for this synchronous registration.
    unsafe { (table.declare)(moddedmc_api::abi::Str::from(selector), output) }
}

pub(super) fn track_output(
    world: moddedmc_api::content::World<'_>,
    pos: moddedmc_api::Pos,
    incarnation: Option<u64>,
) {
    if let Some(table) = OUTPUT_TABLE.get() {
        // SAFETY: world is borrowed only for the synchronous lifecycle update.
        unsafe {
            (table.track)(
                world.as_raw(),
                pos,
                incarnation.unwrap_or(0),
                incarnation.is_some(),
            )
        };
    }
}

unsafe extern "C" fn output(
    state: u32,
    saved: moddedmc_api::abi::Str,
    sink: moddedmc_api::abi::Sink,
) -> bool {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Some((crate::blaze_automation::Machine::Classic, _, heat)) =
            crate::blaze_fuel::kind(state)
        else {
            return false;
        };
        // SAFETY: the snapshot is borrowed for this synchronous proposal.
        let Some((item, replacement)) = crate::blaze_automation::propose_extract(
            crate::blaze_automation::Machine::Classic,
            heat == 3,
            unsafe { saved.bytes() },
        ) else {
            return false;
        };
        // SAFETY: both output buffers remain valid through each sink call.
        unsafe {
            (sink.put)(sink.ctx, 0, moddedmc_api::abi::Str::new(&replacement));
            (sink.put)(sink.ctx, 1, moddedmc_api::abi::Str::new(&item));
        }
        true
    }))
    .unwrap_or(false)
}

fn compound(value: Option<&Value>) -> Option<&Tag> {
    match value? {
        Value::Compound(tag) => Some(tag),
        _ => None,
    }
}
fn id(stack: &Tag) -> Option<&str> {
    match stack.get("id")? {
        Value::String(id) => Some(id),
        _ => None,
    }
}
fn int(tag: &Tag, key: &str) -> Option<i32> {
    match tag.get(key)? {
        Value::Int(n) => Some(*n),
        _ => None,
    }
}
fn enchantments(stack: &Tag, key: &str) -> Option<Tag> {
    let Some(components) = stack.get("components") else {
        return Some(Tag::new());
    };
    let Some(value) = compound(Some(components))?.get(key) else {
        return Some(Tag::new());
    };
    let map = compound(Some(value))?;
    map.iter()
        .all(|(id, value)| id.contains(':') && matches!(value, Value::Int(1..=255)))
        .then(|| map.clone())
}
fn valid_filter(stack: &Tag) -> bool {
    matches!(id(stack), Some(NORMAL | SUPER))
        && enchantments(stack, STORED).is_some_and(|map| {
            !map.is_empty()
                && registry::entries().is_some_and(|entries| {
                    map.keys().all(|id| registry::get(&entries, id).is_some())
                })
        })
}
#[derive(Clone, Copy)]
struct Choice<'a> {
    id: &'a str,
    template_level: i32,
    proposed: i32,
    weight: i32,
    cost: i32,
}
fn choices<'a>(filter: &'a Tag, input: &Tag, special: bool) -> Option<Vec<Choice<'a>>> {
    let entries = registry::for_item(id(input)?)?;
    choices_with_registry(filter, input, special, &entries)
}

fn choices_with_registry<'a>(
    filter: &'a Tag,
    input: &Tag,
    special: bool,
    entries: &[moddedmc_api::enchantments::Entry],
) -> Option<Vec<Choice<'a>>> {
    if id(filter)? != if special { SUPER } else { NORMAL }
        || matches!(
            id(input)?,
            "minecraft:book" | "minecraft:enchanted_book" | NORMAL | SUPER
        )
    {
        return None;
    }
    let current = enchantments(input, APPLIED)?;
    let template = compound(compound(filter.get("components"))?.get(STORED))?;
    if current
        .keys()
        .chain(template.keys())
        .any(|id| registry::get(entries, id).is_none())
    {
        return None;
    }
    let level = if special { 60 } else { 30 };
    let base: i32 = (0..(level + 19) / 20)
        .map(|i| experience::get_experience_for_next_level(level - i))
        .sum();
    let mut choices = Vec::new();
    let rules = crate::data_maps::processing_rules()?;
    for entry in entries {
        let Some((name, value)) = template.get_key_value(&entry.id) else {
            continue;
        };
        let Value::Int(template_level) = value else {
            return None;
        };
        if !(1..=255).contains(template_level) {
            return None;
        }
        let maximum = entry.metadata.max_level;
        let min_cost = registry::minimum_cost(entry, *template_level);
        let max_cost = entry.metadata.max_cost_base.wrapping_add(
            entry
                .metadata
                .max_cost_per_level
                .wrapping_mul(template_level - 1),
        );
        let previous = int(&current, name).unwrap_or(0);
        let proposed = if special && previous == *template_level {
            previous + 1
        } else {
            *template_level
        };
        let extension = if special {
            rules
                .extension(
                    name,
                    false,
                    crate::processing_config::settings().default_extension(false),
                )
                .min(255 - maximum)
        } else {
            0
        };
        if proposed <= previous || proposed > maximum + extension || !entry.supported() {
            continue;
        }
        if current.keys().any(|other| {
            other != name
                && (entry.exclusive.contains(other)
                    || registry::get(entries, other)
                        .is_some_and(|other| other.exclusive.contains(name)))
        }) {
            continue;
        }
        choices.push(Choice {
            id: name,
            template_level: *template_level,
            proposed,
            weight: entry.metadata.weight,
            cost: base + if special { min_cost } else { max_cost },
        });
    }
    (!choices.is_empty()).then_some(choices)
}
fn can_process(data: &Tag, input: &Tag, special: bool) -> bool {
    compound(data.get(FILTER))
        .and_then(|filter| choices(filter, input, special))
        .is_some()
}
fn result(
    data: &Tag,
    input: &Tag,
    special: bool,
    cursed: bool,
    settings: Settings,
    rng: &mut LegacyRandom,
) -> Option<(u32, Tag)> {
    let pool = choices(compound(data.get(FILTER))?, input, special)?;
    let cost = (f64::from(pool.iter().map(|c| c.cost).max()?)
        * if special {
            settings.special_cost
        } else {
            settings.normal_cost
        })
    .ceil() as i32 as u32;
    let mut roll = rng.bounded(pool.iter().map(|c| c.weight).sum());
    let choice = pool.iter().find(|candidate| {
        roll -= candidate.weight;
        roll < 0
    })?;
    let level = if special && cursed && f64::from(rng.float()) < settings.curse_rate {
        (choice.template_level - 1).max(1)
    } else {
        choice.proposed
    };
    let mut output = input.clone();
    let mut map = enchantments(input, APPLIED)?;
    map.insert(choice.id.into(), Value::Int(level));
    let Value::Compound(components) = output
        .entry("components".into())
        .or_insert_with(|| Value::Compound(Tag::new()))
    else {
        return None;
    };
    components.insert(APPLIED.into(), Value::Compound(map));
    (cost > 0 && output != *input).then_some((cost, output))
}
fn cancel(data: &mut Tag) {
    data.remove(ACTIVE);
    data.insert(TIME.into(), Value::Int(-1));
}
fn admit(data: &mut Tag, mut item: Tag, special: bool) -> bool {
    if data.contains_key(HELD)
        || !int(&item, "count").is_some_and(|n| n > 0)
        || !can_process(data, &item, special)
    {
        return false;
    }
    item.insert("count".into(), Value::Int(1));
    data.insert(HELD.into(), Value::Compound(item));
    cancel(data);
    true
}
pub(super) fn automation_insert(data: &mut Tag, item: Tag, special: bool) -> bool {
    enabled() && admit(data, item, special)
}

// The v1 direct input service resolves the callback by exact block state.
// Distinct callbacks preserve the selected heat without guessing from tank NBT.
pub(super) unsafe extern "C" fn direct_input<const SPECIAL: bool>(
    saved: moddedmc_api::abi::Str,
    item: moddedmc_api::abi::Str,
    _face: u8,
    sink: moddedmc_api::abi::Sink,
) -> u32 {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        // SAFETY: both buffers are borrowed for the synchronous proposal.
        let (Ok(mut data), Ok(item)) = (
            fastnbt::from_bytes(unsafe { saved.bytes() }),
            fastnbt::from_bytes(unsafe { item.bytes() }),
        ) else {
            return 0;
        };
        if !automation_insert(&mut data, item, SPECIAL) {
            return 0;
        }
        let Ok(next) = fastnbt::to_bytes(&data) else {
            return 0;
        };
        // SAFETY: the sink and proposed bytes are live until the callback returns.
        unsafe { (sink.put)(sink.ctx, 0, moddedmc_api::abi::Str::new(&next)) };
        1
    }))
    .unwrap_or(0)
}
fn take(data: &mut Tag, special: bool, force: bool) -> Option<Tag> {
    let held = compound(data.get(HELD))?;
    if int(held, "count") != Some(1)
        || (!force
            && (data.contains_key(ACTIVE)
                || int(data, TIME).unwrap_or(-1) > 0
                || can_process(data, held, special)))
    {
        return None;
    }
    let held = held.clone();
    data.remove(HELD);
    cancel(data);
    Some(held)
}
pub(super) fn automation_extract(data: &mut Tag, special: bool) -> Option<Tag> {
    enabled().then(|| take(data, special, false)).flatten()
}
pub(super) fn interact(ctx: &mut UseBlock<'_>, heat: usize) -> BlockUseResult {
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return BlockUseResult::Pass;
    };
    if !enabled() || !ctx.main_hand {
        return BlockUseResult::Pass;
    }
    let Some(old) = ctx
        .world
        .entity_snapshot(ctx.position)
        .filter(|old| old.state == ctx.state)
    else {
        return BlockUseResult::Fail;
    };
    let Ok(mut data) = fastnbt::from_bytes::<Tag>(&old.nbt) else {
        return BlockUseResult::Fail;
    };
    let Some(slot) = player.player_selected_slot() else {
        return BlockUseResult::Fail;
    };
    let before = match player.player_inventory_stack(slot) {
        Some(bytes) => bytes,
        None if ctx.stack.count() == 0 => Vec::new(),
        None => return BlockUseResult::Fail,
    };
    if !ctx.sneaking && blaze_enchanting::plate_hit(ctx.face, ctx.hit) {
        if ctx.stack.count() == 0 {
            data.remove(FILTER);
        } else {
            let Ok(mut filter) = fastnbt::from_bytes::<Tag>(&before) else {
                return BlockUseResult::Pass;
            };
            if matches!(
                id(&filter),
                Some("create:wrench" | "create:mechanical_arm" | "create:clipboard")
            ) {
                return BlockUseResult::Pass;
            }
            if !valid_filter(&filter) {
                return BlockUseResult::Fail;
            }
            filter.insert("count".into(), Value::Int(1));
            data.insert(FILTER.into(), Value::Compound(filter));
        }
        return if fastnbt::to_bytes(&data)
            .is_ok_and(|bytes| ctx.world.compare_entity(ctx.position, &old, &bytes))
        {
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }
    let after = if ctx.stack.count() == 0 {
        let Some(held) = take(&mut data, heat == 3, true) else {
            return BlockUseResult::Pass;
        };
        let Ok(bytes) = fastnbt::to_bytes(&held) else {
            return BlockUseResult::Fail;
        };
        bytes
    } else {
        let Ok(mut item) = fastnbt::from_bytes::<Tag>(&before) else {
            return BlockUseResult::Pass;
        };
        let Some(count) = int(&item, "count").filter(|n| *n > 0) else {
            return BlockUseResult::Pass;
        };
        if !admit(&mut data, item.clone(), heat == 3) {
            return BlockUseResult::Pass;
        }
        if count == 1 {
            Vec::new()
        } else {
            item.insert("count".into(), Value::Int(count - 1));
            let Ok(bytes) = fastnbt::to_bytes(&item) else {
                return BlockUseResult::Fail;
            };
            bytes
        }
    };
    if blaze_enchanting::transfer(ctx, &old, &data, slot, &before, &after) {
        BlockUseResult::Success
    } else {
        BlockUseResult::Fail
    }
}

fn tick_with_settings(
    data: &mut Tag,
    amounts: &mut [u32; 2],
    heat: usize,
    creative: bool,
    blocked: bool,
    settings: Settings,
    rng: &mut LegacyRandom,
) -> crate::blaze_cues::TickOutcome {
    use crate::blaze_cues::TickOutcome::*;
    if !settings.enabled {
        return Idle;
    }
    let Some(input) = compound(data.get(HELD)).cloned() else {
        if data.contains_key(ACTIVE) || int(data, TIME).is_some_and(|n| n >= 0) {
            cancel(data);
            return Changed;
        }
        return Idle;
    };
    if let Some(active) = compound(data.get(ACTIVE)).cloned() {
        if active.get("Input") != Some(&Value::Compound(input)) {
            cancel(data);
            return Changed;
        }
        let tank = match active.get("Special") {
            Some(Value::Byte(0)) => 0,
            Some(Value::Byte(1)) => 1,
            _ => return Idle,
        };
        let strike = match active.get("StrikeLightning") {
            Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return Idle,
        };
        let Some(cost) = int(&active, "Cost")
            .and_then(|n| u32::try_from(n).ok())
            .filter(|n| *n > 0)
        else {
            return Idle;
        };
        let unlimited = creative
            && if tank == 1 {
                heat == 3
            } else {
                heat == 2 || (heat == 3 && data.get("CreativeNormal") == Some(&Value::Byte(1)))
            };
        if !unlimited && amounts[tank] < cost {
            return Idle;
        }
        let time = int(data, TIME).unwrap_or(-1);
        if time > 0 {
            data.insert(TIME.into(), Value::Int(time - 1));
        } else {
            let Some(output) = compound(active.get("Result")).cloned() else {
                return Idle;
            };
            if !unlimited {
                amounts[tank] -= cost;
            }
            data.insert(HELD.into(), Value::Compound(output));
            cancel(data);
            return if strike { Strike } else { Completed };
        }
        return Changed;
    }
    let special = heat == 3;
    let Some((cost, output)) = result(data, &input, special, special && blocked, settings, rng)
    else {
        return Idle;
    };
    if !(creative && (heat == 2 || special)) && amounts[usize::from(special)] < cost {
        return Idle;
    }
    let transcendent = is_transcendent(&input, &output);
    data.insert(ACTIVE.into(), fastnbt::nbt!({"Input":Value::Compound(input),"Result":Value::Compound(output),"Cost":cost as i32,"Special":i8::from(special),"StrikeLightning":i8::from(special && !blocked),"Transcendent":i8::from(transcendent)}));
    data.insert(TIME.into(), Value::Int(200));
    Changed
}

fn is_transcendent(input: &Tag, output: &Tag) -> bool {
    let (Some(before), Some(after), Some(entries)) = (
        enchantments(input, APPLIED),
        enchantments(output, APPLIED),
        registry::for_item(id(output).unwrap_or_default()),
    ) else {
        return false;
    };
    after.iter().any(|(id, value)| {
        matches!(value, Value::Int(level) if *level > int(&before, id).unwrap_or(0)
            && registry::get(&entries, id).is_some_and(|entry| *level > entry.metadata.max_level))
    })
}
pub(super) fn tick(
    data: &mut Tag,
    amounts: &mut [u32; 2],
    heat: usize,
    creative: bool,
    blocked: bool,
) -> crate::blaze_cues::TickOutcome {
    if !enabled() {
        return crate::blaze_cues::TickOutcome::Idle;
    }
    // A random selection is only needed when a new operation is eligible.
    let seed = if !data.contains_key(ACTIVE)
        && compound(data.get(HELD)).is_some_and(|item| can_process(data, item, heat == 3))
        && (amounts[usize::from(heat == 3)] > 0 || creative)
    {
        RandomState::new().build_hasher().finish() as i64
    } else {
        0
    };
    let mut rng = LegacyRandom::new(seed);
    tick_with_settings(data, amounts, heat, creative, blocked, settings(), &mut rng)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn stack(id: &str, count: i32) -> Tag {
        Tag::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ])
    }
    fn filter(special: bool, enchant: &str, level: i32) -> Tag {
        let mut stack = stack(if special { SUPER } else { NORMAL }, 1);
        stack.insert(
            "components".into(),
            Value::Compound(Tag::from([(
                STORED.into(),
                Value::Compound(Tag::from([(enchant.into(), Value::Int(level))])),
            )])),
        );
        stack
    }
    fn machine(filter: Tag) -> Tag {
        Tag::from([(FILTER.into(), Value::Compound(filter))])
    }
    fn enabled_settings() -> Settings {
        Settings {
            enabled: true,
            ..Settings::default()
        }
    }
    #[test]
    fn transcendent_requires_a_new_above_cap_upgrade() {
        let make = |efficiency, unbreaking| {
            let mut item = stack("minecraft:diamond_pickaxe", 1);
            item.insert(
                "components".into(),
                fastnbt::nbt!({"minecraft:enchantments":{
                    "minecraft:efficiency":efficiency,
                    "minecraft:unbreaking":unbreaking
                }}),
            );
            item
        };
        assert!(is_transcendent(&make(5, 2), &make(6, 2)));
        assert!(is_transcendent(&make(6, 2), &make(7, 2)));
        assert!(!is_transcendent(&make(6, 2), &make(6, 3)));
        assert!(!is_transcendent(&make(6, 2), &make(5, 2)));
        assert!(!is_transcendent(&make(4, 2), &make(5, 2)));
    }
    #[test]
    fn released_feature_default_and_filter_rules() {
        assert!(!Settings::parse(&serde_json::json!({})).enabled);
        assert!(Settings::parse(&serde_json::json!({"classicBlazeEnchanter":true})).enabled);
        assert_eq!(Settings::parse(&serde_json::json!({})).capacity, 4000);
        assert_eq!(
            Settings::parse(&serde_json::json!({"classicBlazeEnchanterFluidCapacity":6000}))
                .capacity,
            6000
        );
        assert_eq!(
            Settings::parse(&serde_json::json!({"classicBlazeEnchanterFluidCapacity":999}))
                .capacity,
            4000
        );
        let settings = Settings::parse(&serde_json::json!({
            "classicBlazeEnchanterNormalEnchantingCostCoefficient":1.25,
            "classicBlazeEnchanterSuperEnchantingCostCoefficient":2.0,
            "classicBlazeEnchanterSuperEnchantingCurseLevelDroppingRate":0.75
        }));
        assert_eq!(settings.normal_cost, 1.25);
        assert_eq!(settings.special_cost, 2.0);
        assert_eq!(settings.curse_rate, 0.75);
        let mut data = machine(filter(false, "minecraft:efficiency", 4));
        assert!(!admit(&mut data, stack("minecraft:book", 1), false));
        assert!(!admit(
            &mut data,
            stack("minecraft:diamond_sword", 1),
            false
        ));
        assert!(!admit(
            &mut data,
            stack("minecraft:diamond_pickaxe", 1),
            true
        ));
        assert!(admit(
            &mut data,
            stack("minecraft:diamond_pickaxe", 2),
            false
        ));
        assert!(take(&mut data, false, false).is_none());
        assert_eq!(
            take(&mut data, false, true),
            Some(stack("minecraft:diamond_pickaxe", 1))
        );
    }
    #[test]
    fn ordinary_cost_and_active_snapshot_survive_reload() {
        let mut data = machine(filter(false, "minecraft:efficiency", 4));
        let mut input = stack("minecraft:diamond_pickaxe", 1);
        input.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:custom_data":{"Marker":14}}),
        );
        assert!(admit(&mut data, input, false));
        let mut rng = LegacyRandom::new(0);
        // Two XP levels: 112 + 107; Efficiency IV maximum power 91.
        let cost = (experience::get_experience_for_next_level(30)
            + experience::get_experience_for_next_level(29)
            + 91) as u32;
        let mut amounts = [cost - 1, 0];
        assert_eq!(
            tick_with_settings(
                &mut data,
                &mut amounts,
                1,
                false,
                false,
                enabled_settings(),
                &mut rng
            ),
            crate::blaze_cues::TickOutcome::Idle
        );
        amounts[0] += 2;
        assert_eq!(
            tick_with_settings(
                &mut data,
                &mut amounts,
                1,
                false,
                false,
                enabled_settings(),
                &mut rng
            ),
            crate::blaze_cues::TickOutcome::Changed
        );
        assert_eq!(
            int(compound(data.get(ACTIVE)).unwrap(), "Cost"),
            Some(cost as i32)
        );
        data = fastnbt::from_bytes(&fastnbt::to_bytes(&data).unwrap()).unwrap();
        amounts[0] = cost - 1;
        assert_eq!(
            tick_with_settings(
                &mut data,
                &mut amounts,
                1,
                false,
                false,
                enabled_settings(),
                &mut rng
            ),
            crate::blaze_cues::TickOutcome::Idle
        );
        amounts[0] = cost + 1;
        for _ in 0..200 {
            assert_eq!(
                tick_with_settings(
                    &mut data,
                    &mut amounts,
                    1,
                    false,
                    false,
                    enabled_settings(),
                    &mut rng
                ),
                crate::blaze_cues::TickOutcome::Changed
            );
        }
        assert_eq!(
            tick_with_settings(
                &mut data,
                &mut amounts,
                1,
                false,
                false,
                enabled_settings(),
                &mut rng
            ),
            crate::blaze_cues::TickOutcome::Completed
        );
        let output = take(&mut data, false, false).unwrap();
        assert_eq!(
            enchantments(&output, APPLIED).unwrap()["minecraft:efficiency"],
            Value::Int(4)
        );
        assert_eq!(
            compound(output.get("components")).unwrap()["minecraft:custom_data"],
            fastnbt::nbt!({"Marker":14})
        );
        assert_eq!(amounts, [1, 0]);
        assert!(take(&mut data, false, false).is_none());
    }
    #[test]
    fn super_equal_level_upgrades_and_compatibility_is_retained() {
        let data = machine(filter(true, "minecraft:efficiency", 5));
        let mut input = stack("minecraft:diamond_pickaxe", 1);
        input.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:enchantments":{"minecraft:efficiency":5}}),
        );
        let mut rng = LegacyRandom::new(0);
        let (_, result) = result(&data, &input, true, false, enabled_settings(), &mut rng).unwrap();
        assert_eq!(
            enchantments(&result, APPLIED).unwrap()["minecraft:efficiency"],
            Value::Int(6)
        );
        let data = machine(filter(true, "minecraft:silk_touch", 1));
        input.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:enchantments":{"minecraft:fortune":3}}),
        );
        assert!(!can_process(&data, &input, true));
    }

    #[test]
    fn effective_registry_controls_custom_templates_cost_and_admission() {
        let mut entries =
            crate::legacy_enchantments::test_registry("minecraft:diamond_pickaxe").to_vec();
        let efficiency = entries
            .iter_mut()
            .find(|entry| entry.id == "minecraft:efficiency")
            .unwrap();
        efficiency.id = "test:precision".into();
        efficiency.metadata.max_level = 3;
        efficiency.metadata.max_cost_base = 90;
        efficiency.metadata.max_cost_per_level = 13;
        efficiency.exclusive = vec!["minecraft:fortune".into()];
        let input = stack("minecraft:diamond_pickaxe", 1);
        let template = filter(false, "test:precision", 3);
        let choices = choices_with_registry(&template, &input, false, &entries).unwrap();
        assert_eq!(choices[0].id, "test:precision");
        assert_eq!(choices[0].proposed, 3);
        assert_eq!(choices[0].cost, 219 + 116);
        assert!(
            choices_with_registry(&filter(false, "test:precision", 4), &input, false, &entries,)
                .is_none()
        );
        let mut incompatible = input.clone();
        incompatible.insert(
            "components".into(),
            fastnbt::nbt!({"minecraft:enchantments":{"minecraft:fortune":1}}),
        );
        assert!(choices_with_registry(&template, &incompatible, false, &entries).is_none());
        entries
            .iter_mut()
            .find(|entry| entry.id == "test:precision")
            .unwrap()
            .metadata
            .flags &= !moddedmc_api::abi::ENCHANTMENT_SUPPORTED;
        assert!(choices_with_registry(&template, &input, false, &entries).is_none());
    }
}
