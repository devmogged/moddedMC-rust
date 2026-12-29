//! Persistent Auto Trader. Native block entity snapshots
//! use the host's incarnation + NBT compare operation to serialize concurrent
//! player, hopper and tick mutations against the same 4+4 inventory.

use std::collections::HashMap;

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
    interaction::{BlockUseResult, UseBlock},
    item_input::{Offer, Take},
};

use crate::{RUNTIME, release_saved_fields as saved_fields, trading::Machine};

pub const BLOCK: &str = crate::release_machine_owners::AUTO_TRADER[0];
const FIELD: &str = "EasyVillagers";
// A captured villager alone may use 64 KiB; allow additional bank/workstation
// state inside the host's 2 MiB atomic block-entity transaction ceiling.
const MAX_STATE: usize = 256 * 1024;
type Compound = HashMap<String, Value>;

#[derive(Clone)]
pub struct Station {
    base: Compound,
    pub machine: Machine,
    pub workstation: Option<String>,
    pub next_restock: i64,
    last_trade_tick: Option<i64>,
}

/// Vanilla workstation matching the villager profession, as in the source's
/// TraderTileentityBase#getWorkstationProfession check.
pub(crate) fn workstation_profession(id: &str) -> Option<String> {
    if let Some(runtime) = RUNTIME.get() {
        let state = runtime.loot.item_block_state(id)?;
        return runtime.mobs?.workstation_profession(state);
    }
    None
}

fn vanilla_stack(item: &str) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&Compound::from([
        ("id".into(), Value::String(item.into())),
        ("count".into(), Value::Int(1)),
    ]))
    .ok()
}

fn next_restock(now: i64, pos: Pos) -> i64 {
    // Stable mixed position + time provides an inexpensive random-looking
    // interval in the source's 1200-3600 tick default range.
    let seed = u64::from_ne_bytes(now.to_ne_bytes()).wrapping_mul(0x9E37_79B9_7F4A_7C15)
        ^ (pos.x as i64 as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9)
        ^ (pos.y as i64 as u64).wrapping_mul(0x94D0_49BB_1331_11EB)
        ^ (pos.z as i64 as u64);
    let settings = crate::config::get();
    now.saturating_add(crate::config::restock_delay(
        seed,
        settings.auto_trader_restock_min_time,
        settings.auto_trader_restock_max_time,
    ))
}

fn from_blob(value: &Value) -> Option<Vec<u8>> {
    match value {
        Value::ByteArray(bytes) => Some(bytes.iter().copied().map(i8::cast_unsigned).collect()),
        _ => None,
    }
}

fn blob(value: &[u8]) -> Value {
    Value::ByteArray(ByteArray::new(
        value.iter().copied().map(u8::cast_signed).collect(),
    ))
}

impl Station {
    pub fn read(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_STATE {
            return None;
        }
        let base: Compound = fastnbt::from_bytes(bytes).ok()?;
        let mut machine = Machine {
            selected: usize::try_from(saved_fields::TRADE_DEFAULT).ok()?,
            ..Machine::default()
        };
        let mut workstation = None;
        let mut next_restock = 0;
        let mut last_trade_tick = None;
        if let Some(value) = base.get(FIELD) {
            let Value::Compound(fields) = value else {
                return None;
            };
            if fields.get("Version") != Some(&Value::Int(1)) {
                return None;
            }
            machine.villager = from_blob(fields.get("Villager")?)?;
            if !machine.villager.is_empty() {
                crate::capsule::validate_mob(&machine.villager).ok()?;
            }
            let selected = saved_fields::read_trade(fields)?;
            if selected < 0 {
                return None;
            }
            machine.selected = selected as usize;
            if let Some(value) = fields.get("Workstation") {
                let Value::String(id) = value else {
                    return None;
                };
                workstation_profession(id)?;
                workstation = Some(id.clone());
            }
            next_restock = match fields.get("NextRestock") {
                Some(Value::Long(next)) if *next >= 0 => *next,
                None => 0,
                _ => return None,
            };
            last_trade_tick = match fields.get("LastTradeTick") {
                Some(Value::Long(tick)) if *tick >= 0 => Some(*tick),
                None => None,
                _ => return None,
            };
            for (name, bank) in [
                ("Input", &mut machine.input),
                ("Output", &mut machine.output),
            ] {
                let Some(Value::List(slots)) = fields.get(name) else {
                    return None;
                };
                if slots.len() != crate::trading::SLOTS {
                    return None;
                }
                for (dst, value) in bank.iter_mut().zip(slots) {
                    let bytes = from_blob(value)?;
                    if !bytes.is_empty() && !crate::trading::valid_commodity_stack(&bytes) {
                        return None;
                    }
                    *dst = (!bytes.is_empty()).then_some(bytes);
                }
            }
        }
        Some(Self {
            base,
            machine,
            workstation,
            next_restock,
            last_trade_tick,
        })
    }

    pub fn write(&self, pos: Pos) -> Option<Vec<u8>> {
        if (!self.machine.villager.is_empty()
            && crate::capsule::validate_mob(&self.machine.villager).is_err())
            || self
                .machine
                .input
                .iter()
                .chain(&self.machine.output)
                .flatten()
                .any(|stack| !crate::trading::valid_commodity_stack(stack))
        {
            return None;
        }
        let mut root = self.base.clone();
        root.entry("id".into())
            .or_insert_with(|| Value::String(BLOCK.into()));
        for (key, coordinate) in [("x", pos.x), ("y", pos.y), ("z", pos.z)] {
            root.entry(key.into())
                .or_insert_with(|| Value::Int(coordinate));
        }
        let selected = i32::try_from(self.machine.selected).ok()?;
        let mut fields = Compound::from([
            ("Version".into(), Value::Int(1)),
            ("Villager".into(), blob(&self.machine.villager)),
            ("NextRestock".into(), Value::Long(self.next_restock)),
            (
                "Input".into(),
                Value::List(
                    self.machine
                        .input
                        .iter()
                        .map(|slot| blob(slot.as_deref().unwrap_or_default()))
                        .collect(),
                ),
            ),
            (
                "Output".into(),
                Value::List(
                    self.machine
                        .output
                        .iter()
                        .map(|slot| blob(slot.as_deref().unwrap_or_default()))
                        .collect(),
                ),
            ),
        ]);
        saved_fields::set_trade(&mut fields, selected);
        if let Some(workstation) = self.workstation.as_deref() {
            workstation_profession(workstation)?;
            fields.insert("Workstation".into(), Value::String(workstation.into()));
        }
        if let Some(tick) = self.last_trade_tick {
            fields.insert("LastTradeTick".into(), Value::Long(tick));
        }
        root.insert(FIELD.into(), Value::Compound(fields));
        let bytes = fastnbt::to_bytes(&root).ok()?;
        (bytes.len() <= MAX_STATE).then_some(bytes)
    }

    pub(crate) fn has_saved_data(&self) -> bool {
        self.base.contains_key(FIELD)
    }

    pub(crate) fn drops(&self) -> Vec<Vec<u8>> {
        let mut result: Vec<_> = self
            .machine
            .input
            .iter()
            .chain(&self.machine.output)
            .flatten()
            .cloned()
            .collect();
        if let Ok(villager) = crate::capsule::encode_item(&self.machine.villager) {
            result.push(villager);
        }
        if let Some(workstation) = self.workstation.as_deref()
            && let Some(stack) = vanilla_stack(workstation)
        {
            result.push(stack);
        }
        result
    }

    fn can_restock(&self) -> bool {
        self.workstation
            .as_deref()
            .and_then(workstation_profession)
            .is_some_and(|profession| {
                self.machine.profession().as_deref() == Some(profession.as_str())
            })
    }

    /// The source's common trader tick advances babies even when there are no
    /// ingredients. Keep age, restock and automatic trade in the same CAS.
    fn tick(
        &mut self,
        now: i64,
        pos: Pos,
        max_count: impl Fn(&[u8]) -> Option<u32>,
        world: Option<World<'_>>,
    ) -> bool {
        if now < 0 || self.machine.villager.is_empty() {
            return false;
        }
        let settings = crate::config::get();
        let mut changed = crate::utility::advance_age(&mut self.machine.villager, 1);
        if (now as u64).is_multiple_of(settings.auto_step()) {
            if let Some(world) = world {
                changed |=
                    crate::trading::ensure_native_offers(world, pos, &mut self.machine.villager);
            }
            // TraderTileentityBase.java:152 requires the deadline to have passed.
            if self.can_restock() && now > self.next_restock {
                let _ = self.machine.restock();
                self.next_restock = next_restock(now, pos);
                changed = true;
            }
        }
        // The source attempts a trade only at an exact game-time boundary.
        // A restart can replay that boundary; record even a blocked attempt
        // in the same CAS, without changing its ingredients or offers.
        if (now as u64).is_multiple_of(settings.auto_trader_cooldown)
            && self.last_trade_tick != Some(now)
            && self.machine.input.iter().any(Option::is_some)
        {
            let _ = self.machine.trade_with_limits(
                max_count,
                false,
                None,
                None,
                world.map(|world| (world, pos)),
            );
            self.last_trade_tick = Some(now);
            changed = true;
        }
        changed
    }

    fn place_villager(&mut self, item: &[u8]) -> bool {
        if !self.machine.place_villager(item) {
            return false;
        }
        self.next_restock = 0;
        if let Some(workstation) = self.workstation.as_deref() {
            let _ = crate::utility::assign_workstation(&mut self.machine.villager, workstation);
        }
        true
    }

    /// The source accepts a jobsite before or after the villager. A novice
    /// adopts its profession; an experienced villager or nitwit keeps the
    /// existing career while the block remains installed.
    fn add_workstation(&mut self, item: &str) -> bool {
        if self.workstation.is_some() {
            return false;
        }
        if workstation_profession(item).is_none() {
            return false;
        }
        self.workstation = Some(item.into());
        if !self.machine.villager.is_empty()
            && crate::utility::assign_workstation(&mut self.machine.villager, item)
        {
            self.machine.selected = 0;
        }
        self.next_restock = 0;
        true
    }

    fn take_workstation(&mut self) -> Option<Vec<u8>> {
        if !self.machine.villager.is_empty() {
            return None;
        }
        let workstation = self.workstation.as_deref()?;
        let stack = vanilla_stack(workstation)?;
        self.workstation = None;
        self.next_restock = 0;
        Some(stack)
    }

    pub(crate) fn extract(&mut self, sneaking: bool) -> Option<Vec<u8>> {
        if sneaking {
            self.machine
                .take_villager()
                .or_else(|| self.take_workstation())
                .or_else(|| self.machine.pop_input())
        } else {
            self.machine.pop_output()
        }
    }
}

/// An actor-visible deposit or extraction is accepted only if the exact block
/// entity instance and saved NBT still match. Before committing a new machine
/// payload, validate the entire 64KiB persisted state.
pub fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(runtime) = RUNTIME.get() else {
        return BlockUseResult::Fail;
    };
    if !ctx.main_hand || !crate::blocks::is_auto(ctx.state) {
        return BlockUseResult::Pass;
    }
    let Some(snapshot) = ctx.world.entity_snapshot(ctx.position) else {
        return BlockUseResult::Fail;
    };
    if snapshot.state != ctx.state {
        return BlockUseResult::Fail;
    }
    let Some(mut station) = Station::read(&snapshot.nbt) else {
        return BlockUseResult::Fail;
    };

    if let Some(result) = crate::utility::open_station_inventory(ctx, &snapshot) {
        return result;
    }

    // A held clock cycles the selected trade without consuming it. Pumpkin
    // skips Block::use_with_item while sneaking with a held item, so controls
    // that must reach this callback use normal right-click.
    if !ctx.sneaking
        && ctx.with_item
        && ctx.stack.count() > 0
        && let Some(bytes) = ctx.stack.read()
        && stack_id(&bytes).as_deref() == Some("minecraft:clock")
    {
        if !station.machine.select_offer(true) {
            ctx.action_bar("Auto Trader has no available offers");
            return BlockUseResult::Success;
        }
        let Some(bytes) = station.write(ctx.position) else {
            return BlockUseResult::Fail;
        };
        return if ctx.world.compare_entity(ctx.position, &snapshot, &bytes) {
            let feedback = crate::trading::offer_feedback(
                &station.machine.villager,
                station.machine.selected,
                false,
                None,
                None,
            );
            ctx.action_bar(
                feedback
                    .as_deref()
                    .unwrap_or("Auto Trader has no available offer"),
            );
            BlockUseResult::Success
        } else {
            BlockUseResult::Fail
        };
    }

    if ctx.with_item && ctx.stack.count() > 0 {
        let Some(stack) = ctx.stack.read() else {
            return BlockUseResult::Fail;
        };
        let item_id = stack_id(&stack);
        let had_workstation = station.workstation.is_some();
        let accepted = if item_id.as_deref() == Some(crate::capsule::ITEM) {
            u32::from(station.place_villager(&stack))
        } else if !ctx.sneaking
            && item_id.as_deref().is_some_and(|id| {
                station.workstation.is_none() && workstation_profession(id).is_some()
            })
        {
            u32::from(
                item_id
                    .as_deref()
                    .is_some_and(|id| station.add_workstation(id)),
            )
        } else {
            runtime
                .stacks
                .and_then(|stacks| stacks.info(&stack))
                .map_or(0, |info| {
                    station.machine.insert_input(&stack, info.max_count)
                })
        };
        if accepted == 0 {
            ctx.action_bar("Auto Trader has no space for this item");
            return BlockUseResult::Success;
        }
        crate::trading::ensure_native_offers(
            ctx.world,
            ctx.position,
            &mut station.machine.villager,
        );
        let Some(bytes) = station.write(ctx.position) else {
            return BlockUseResult::Fail;
        };
        if !crate::utility::deposit_held(ctx, &snapshot, &stack, accepted, &bytes) {
            return BlockUseResult::Fail;
        }
        if item_id.as_deref() == Some(crate::capsule::ITEM)
            || (!had_workstation
                && station.workstation.is_some()
                && !station.machine.villager.is_empty())
        {
            crate::sound::trader_install(
                ctx.world,
                ctx.position,
                station.workstation.as_deref(),
                station.machine.profession().as_deref(),
            );
        }
        return BlockUseResult::Success;
    }

    // Normal empty hand takes one ready output stack. Sneak-empty-hand
    // retrieves the stored villager first, then the installed workstation
    // (TraderBlockBase.java:68-93), followed by unused input stacks.
    // This permits lossless deconstruction
    // without breaking the custom block.
    let had_villager = !station.machine.villager.is_empty();
    let item = station.extract(ctx.sneaking);
    let Some(item) = item else {
        let feedback = crate::trading::offer_feedback(
            &station.machine.villager,
            station.machine.selected,
            false,
            None,
            None,
        );
        ctx.action_bar(
            feedback
                .as_deref()
                .unwrap_or("Auto Trader: insert a villager and trade ingredients"),
        );
        return BlockUseResult::Success;
    };
    let Some(bytes) = station.write(ctx.position) else {
        return BlockUseResult::Fail;
    };
    let cue =
        (had_villager && station.machine.villager.is_empty()).then_some(crate::sound::CELEBRATE);
    crate::utility::withdraw_to_player(ctx, &snapshot, &bytes, &item, cue)
}

fn stack_id(stack: &[u8]) -> Option<String> {
    let fields: Compound = fastnbt::from_bytes(stack).ok()?;
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    Some(id.clone())
}

const WAKE_CACHE_CAP: usize = 4096;

struct CachedStationWake {
    incarnation: u64,
    nbt: Vec<u8>,
    occupied: bool,
    has_baby: bool,
    has_input: bool,
    last_trade_tick: Option<i64>,
}

static STATION_WAKE_CACHE: std::sync::LazyLock<
    std::sync::Mutex<HashMap<(usize, Pos), CachedStationWake>>,
> = std::sync::LazyLock::new(|| std::sync::Mutex::new(HashMap::new()));

impl Station {
    fn wake_summary(&self, incarnation: u64, nbt: Vec<u8>) -> CachedStationWake {
        let occupied = !self.machine.villager.is_empty();
        CachedStationWake {
            incarnation,
            nbt,
            occupied,
            has_baby: occupied && crate::utility::is_baby(&self.machine.villager),
            has_input: self.machine.input.iter().any(Option::is_some),
            last_trade_tick: self.last_trade_tick,
        }
    }
}

fn cache_station_wake(world_id: usize, pos: Pos, summary: CachedStationWake) {
    if let Ok(mut cache) = STATION_WAKE_CACHE.lock() {
        if cache.len() >= WAKE_CACHE_CAP && !cache.contains_key(&(world_id, pos)) {
            cache.clear();
        }
        cache.insert((world_id, pos), summary);
    }
}

pub fn tick_active(world: World<'_>, now: i64, pos: Pos, snapshot: &EntitySnapshot) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let settings = crate::config::get();
    let step = settings.auto_step();
    let world_id = world.id();
    if let Ok(cache) = STATION_WAKE_CACHE.lock()
        && let Some(entry) = cache.get(&(world_id, pos))
        && entry.incarnation == snapshot.incarnation
        && entry.nbt == snapshot.nbt
    {
        if now < 0 || !entry.occupied {
            return;
        }
        if !entry.has_baby {
            let step_due = (now as u64).is_multiple_of(step);
            let trade_due = entry.has_input
                && (now as u64).is_multiple_of(settings.auto_trader_cooldown)
                && entry.last_trade_tick != Some(now);
            if !step_due && !trade_due {
                return;
            }
        }
    }
    let Some(mut station) = Station::read(&snapshot.nbt) else {
        return;
    };
    if !station.machine.villager.is_empty() && (now as u64).is_multiple_of(step) {
        crate::sound::ambient(world, pos, now, step, crate::sound::AMBIENT);
    }
    let previous_restock = station.next_restock;
    let changed = station.tick(
        now,
        pos,
        |saved| {
            runtime
                .stacks
                .and_then(|stacks| stacks.info(saved))
                .map(|info| info.max_count)
        },
        Some(world),
    );
    if !changed {
        cache_station_wake(
            world_id,
            pos,
            station.wake_summary(snapshot.incarnation, snapshot.nbt.clone()),
        );
        return;
    }
    if let Some(bytes) = station.write(pos)
        && world.compare_entity(pos, snapshot, &bytes)
    {
        cache_station_wake(
            world_id,
            pos,
            station.wake_summary(snapshot.incarnation, bytes),
        );
        if now.rem_euclid(20) == 0 {
            crate::publish_station(world, pos, snapshot.state);
        } else {
            crate::utility::banks::refresh(world, pos, snapshot.state, snapshot.incarnation);
        }
        if station.next_restock != previous_restock
            && let Some(workstation) = station.workstation.as_deref()
        {
            crate::sound::work(world, pos, workstation);
        }
    }
}

/// Hoppers and droppers may insert any matching trade ingredient through the
/// standard native item-input interface; simulation does not mutate world.
pub fn plan_hopper(
    position: Pos,
    saved: &[u8],
    item: &[u8],
    output: Option<u32>,
) -> Option<Vec<u8>> {
    let mut station = Station::read(saved)?;
    if let Some(slot) = output {
        crate::utility::take_automation_slot(
            station.machine.output.get_mut(slot as usize)?,
            Some(item),
        )?;
    } else {
        let maximum = RUNTIME.get()?.stacks?.info(item)?.max_count;
        if station.machine.insert_input(item, maximum) != 1 {
            return None;
        }
    }
    station.write(position)
}

pub fn receive(offer: Offer<'_>) -> u32 {
    let Some(runtime) = RUNTIME.get() else {
        return 0;
    };
    if !crate::blocks::is_auto(offer.state) {
        return 0;
    }
    let Some(snapshot) = offer.world.entity_snapshot(offer.position) else {
        return 0;
    };
    if snapshot.state != offer.state {
        return 0;
    }
    let Some(mut station) = Station::read(&snapshot.nbt) else {
        return 0;
    };
    let count = runtime
        .stacks
        .and_then(|stacks| stacks.info(offer.stack))
        .map_or(0, |info| {
            station.machine.insert_input(offer.stack, info.max_count)
        });
    if count == 0 {
        return 0;
    }
    let Some(bytes) = station.write(offer.position) else {
        return 0;
    };
    if offer.simulate
        || offer
            .world
            .compare_entity(offer.position, &snapshot, &bytes)
    {
        if !offer.simulate {
            crate::utility::banks::refresh(
                offer.world,
                offer.position,
                offer.state,
                snapshot.incarnation,
            );
        }
        count
    } else {
        0
    }
}

pub fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let snapshot = take.world.entity_snapshot(take.position)?;
    if snapshot.state != take.state || !crate::blocks::is_auto(take.state) {
        return None;
    }
    let mut station = Station::read(&snapshot.nbt)?;
    let result = crate::utility::take_automation_slot(
        station.machine.output.get_mut(take.slot as usize)?,
        take.expected,
    )?;
    if take.expected.is_some() {
        let next = station.write(take.position)?;
        if !take.world.compare_entity(take.position, &snapshot, &next) {
            return None;
        }
        crate::utility::banks::refresh(take.world, take.position, take.state, snapshot.incarnation);
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_trade_value_keeps_native_required_index_and_defaults() {
        let base =
            fastnbt::to_bytes(&Compound::from([("unrelated".into(), Value::Int(42))])).unwrap();
        let mut station = Station::read(&base).unwrap();
        assert_eq!(station.machine.selected, 0);
        let pos = Pos { x: 0, y: 0, z: 0 };
        let default_written = station.write(pos).unwrap();
        let default_root: Compound = fastnbt::from_bytes(&default_written).unwrap();
        let Value::Compound(default_fields) = default_root.get(FIELD).unwrap() else {
            panic!("station fields");
        };
        assert_eq!(default_fields.get("Trade"), Some(&Value::Int(0)));

        station.machine.selected = 17;
        let written = station.write(pos).unwrap();
        let root: Compound = fastnbt::from_bytes(&written).unwrap();
        assert_eq!(root.get("unrelated"), Some(&Value::Int(42)));
        let Value::Compound(fields) = root.get(FIELD).unwrap() else {
            panic!("station fields");
        };
        assert_eq!(fields.get("Trade"), Some(&Value::Int(17)));
        assert_eq!(Station::read(&written).unwrap().machine.selected, 17);

        for invalid in [None, Some(Value::Byte(17)), Some(Value::Int(-1))] {
            let mut changed = root.clone();
            let Value::Compound(fields) = changed.get_mut(FIELD).unwrap() else {
                panic!("station fields");
            };
            fields.remove("Trade");
            if let Some(value) = invalid {
                fields.insert("Trade".into(), value);
            }
            assert!(Station::read(&fastnbt::to_bytes(&changed).unwrap()).is_none());
        }
        station.machine.selected = usize::MAX;
        assert!(station.write(pos).is_none());
    }
}
