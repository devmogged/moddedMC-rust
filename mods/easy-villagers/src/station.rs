//! Persistent vanilla-barrel-backed auto trader. Native block entity snapshots
//! use the host's incarnation + NBT compare operation to serialize concurrent
//! player, hopper and tick mutations against the same 4+4 inventory.

use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, OnceLock},
};

use fastnbt::{ByteArray, Value};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, BlockMaterial, Content, ContentEvent, State, World},
    interaction::{BlockUseResult, UseBlock},
    item_input::{Offer, Take},
};

use crate::{RUNTIME, trading::Machine};

pub const BLOCK: &str = "easy_villagers:auto_trader";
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
pub(crate) fn workstation_profession(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:blast_furnace" => Some("minecraft:armorer"),
        "minecraft:smoker" => Some("minecraft:butcher"),
        "minecraft:cartography_table" => Some("minecraft:cartographer"),
        "minecraft:brewing_stand" => Some("minecraft:cleric"),
        "minecraft:composter" => Some("minecraft:farmer"),
        "minecraft:barrel" => Some("minecraft:fisherman"),
        "minecraft:fletching_table" => Some("minecraft:fletcher"),
        "minecraft:cauldron" => Some("minecraft:leatherworker"),
        "minecraft:lectern" => Some("minecraft:librarian"),
        "minecraft:stonecutter" => Some("minecraft:mason"),
        "minecraft:loom" => Some("minecraft:shepherd"),
        "minecraft:smithing_table" => Some("minecraft:toolsmith"),
        "minecraft:grindstone" => Some("minecraft:weaponsmith"),
        _ => None,
    }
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
        let mut machine = Machine::default();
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
            machine.selected = match fields.get("Trade") {
                Some(Value::Int(index)) if *index >= 0 => *index as usize,
                _ => return None,
            };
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
            ("Trade".into(), Value::Int(selected)),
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

    fn drops(&self) -> Vec<Vec<u8>> {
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
            .is_some_and(|profession| self.machine.profession().as_deref() == Some(profession))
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
        let mut changed =
            crate::utility::advance_age(&mut self.machine.villager, settings.auto_step() as i32);
        if let Some(world) = world {
            changed |= crate::trading::ensure_native_offers(world, pos, &mut self.machine.villager);
        }
        // TraderTileentityBase.java:152 requires the deadline to have passed.
        if self.can_restock() && now > self.next_restock {
            let _ = self.machine.restock();
            self.next_restock = next_restock(now, pos);
            changed = true;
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

pub fn register(content: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    content.add_block(
        reg,
        &Block {
            id: BLOCK,
            display_name: "Auto Trader",
            entity: BLOCK,
            item_model: "minecraft:item/barrel",
            states: &[State {
                properties: "",
                physical: "minecraft:barrel",
                model: "minecraft:block/barrel",
                rotating_model: "",
                x: 0,
                y: 0,
                orientation: [0.0, 0.0, 0.0, 1.0],
                shape: &[],
            }],
        },
        None,
    )?;
    content.set_block_material(
        reg,
        BLOCK,
        &BlockMaterial {
            template: "minecraft:barrel",
            hardness: Some(2.5),
            map_color: None,
        },
    )?;
    Ok(())
}

/// An actor-visible deposit or extraction is accepted only if the exact block
/// entity instance and saved NBT still match. Before committing a new machine
/// payload, validate the entire 64KiB persisted state.
pub fn used(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(runtime) = RUNTIME.get() else {
        return BlockUseResult::Fail;
    };
    if !ctx.main_hand || runtime.content.state(BLOCK) != Some(ctx.state) {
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

    // A held clock cycles the selected trade without consuming it. Pumpkin
    // skips Block::use_with_item while sneaking with a held item, so controls
    // that must reach this callback use normal right-click.
    if !ctx.sneaking
        && ctx.with_item
        && ctx.stack.count() > 0
        && let Some(bytes) = ctx.stack.read()
        && stack_id(&bytes).as_deref() == Some("minecraft:clock")
    {
        let count = fastnbt::from_bytes::<Compound>(&station.machine.villager)
            .ok()
            .and_then(|villager| {
                let Value::Compound(offers) = villager.get("Offers")? else {
                    return None;
                };
                let Value::List(recipes) = offers.get("Recipes")? else {
                    return None;
                };
                Some(recipes.len())
            })
            .unwrap_or(0);
        if count == 0 {
            ctx.action_bar("Auto Trader has no available offers");
            return BlockUseResult::Success;
        }
        station.machine.selected = (station.machine.selected + 1) % count;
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

type Sites = HashMap<String, HashSet<Pos>>;
static LOADED: OnceLock<Mutex<Sites>> = OnceLock::new();

fn queue() -> &'static Mutex<Sites> {
    LOADED.get_or_init(|| Mutex::new(HashMap::new()))
}

pub fn on_tick(world: World<'_>, _tick: u64, events: &[ContentEvent]) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let Some(id) = runtime.content.state(BLOCK) else {
        return;
    };
    let now = world.game_time().unwrap_or(-1);
    let sites = {
        let Ok(mut guard) = queue().lock() else {
            return;
        };
        let sites = guard.entry(dimension.into()).or_default();
        for event in events {
            if event.reason == content::UNLOADED
                || event.reason == content::MOVED_STATE_CHANGED
                || event.state != id
            {
                sites.remove(&event.position);
            } else {
                sites.insert(event.position);
            }
        }
        if now < 0 || !(now as u64).is_multiple_of(crate::config::get().auto_step()) {
            return;
        }
        sites.iter().copied().collect::<Vec<_>>()
    };
    for pos in sites {
        let Some(snapshot) = world.entity_snapshot(pos) else {
            continue;
        };
        if snapshot.state != id {
            if let Ok(mut guard) = queue().lock()
                && let Some(sites) = guard.get_mut(dimension)
            {
                sites.remove(&pos);
            }
            continue;
        }
        let Some(mut station) = Station::read(&snapshot.nbt) else {
            continue;
        };
        if !station.machine.villager.is_empty() {
            crate::sound::ambient(
                world,
                pos,
                now,
                crate::config::get().auto_step(),
                crate::sound::AMBIENT,
            );
        }
        let previous_restock = station.next_restock;
        if !station.tick(
            now,
            pos,
            |saved| {
                runtime
                    .stacks
                    .and_then(|stacks| stacks.info(saved))
                    .map(|info| info.max_count)
            },
            Some(world),
        ) {
            continue;
        }
        if let Some(bytes) = station.write(pos)
            && world.compare_entity(pos, &snapshot, &bytes)
            && station.next_restock != previous_restock
            && let Some(workstation) = station.workstation.as_deref()
        {
            crate::sound::work(world, pos, workstation);
        }
    }
}

pub fn replaced(world: World<'_>, event: &ContentEvent) {
    let Some(runtime) = RUNTIME.get() else {
        return;
    };
    if runtime.content.state(BLOCK) != Some(event.previous)
        || event.previous == event.state
        || event.reason == content::MOVED_STATE_CHANGED
    {
        return;
    }
    // Pumpkin changes the block state *before* invoking the content replaced
    // hook, then removes the previous block entity afterward. A custom
    // World::entity snapshot rejects the now-mismatched block state and
    // would silently lose all stored villager/trade items. Read the still-live
    // old block entity directly during this replacement callback.
    let Some(saved) = world.block_entity(event.position) else {
        return;
    };
    let Some(station) = Station::read(&saved) else {
        return;
    };
    let Some(stacks) = runtime.stacks else {
        return;
    };
    let pos = event.position;
    for stack in station.drops() {
        let spawned = stacks.spawn(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.75,
                f64::from(pos.z) + 0.5,
            ],
            [0.0, 0.15, 0.0],
            &stack,
        );
        if spawned.is_none() {
            moddedmc_api::error("easy_villagers: failed to drop stored trader item");
        }
    }
}

/// Hoppers and droppers may insert any matching trade ingredient through the
/// standard native item-input interface; simulation does not mutate world.
pub fn receive(offer: Offer<'_>) -> u32 {
    let Some(runtime) = RUNTIME.get() else {
        return 0;
    };
    if runtime.content.state(BLOCK) != Some(offer.state) {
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
        count
    } else {
        0
    }
}

pub fn take(take: Take<'_>) -> Option<Vec<u8>> {
    let snapshot = take.world.entity_snapshot(take.position)?;
    if snapshot.state != take.state || RUNTIME.get()?.content.state(BLOCK) != Some(take.state) {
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
    }
    Some(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn empty() -> Vec<u8> {
        fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(BLOCK.into())),
            ("x".into(), Value::Int(8)),
            ("y".into(), Value::Int(64)),
            ("z".into(), Value::Int(-3)),
        ]))
        .unwrap()
    }

    #[test]
    fn station_roundtrip_cold_reload_preserves_machine_and_foreign_metadata() {
        let mut station = Station::read(&empty()).unwrap();
        station.machine.villager = crate::capsule::tests::sample();
        station
            .base
            .insert("Unrelated".into(), Value::String("preserve".into()));
        let saved = station.write(Pos { x: 8, y: 64, z: -3 }).unwrap();
        let reload = Station::read(&saved).unwrap();
        assert_eq!(reload.machine.villager, station.machine.villager);
        assert_eq!(
            reload.base.get("Unrelated"),
            Some(&Value::String("preserve".into()))
        );
        assert_eq!(reload.drops().len(), 1);
        assert_eq!(
            crate::capsule::decode_item(&reload.drops()[0]).unwrap(),
            station.machine.villager
        );
    }

    #[test]
    fn station_rejects_truncated_or_unknown_version_persisted_record() {
        assert!(Station::read(&[1, 2, 3]).is_none());
        let mut station = Station::read(&empty()).unwrap();
        station.machine.villager = crate::capsule::tests::sample();
        let saved = station.write(Pos { x: 8, y: 64, z: -3 }).unwrap();
        let mut root: Compound = fastnbt::from_bytes(&saved).unwrap();
        if let Some(Value::Compound(data)) = root.get_mut(FIELD) {
            data.insert("Version".into(), Value::Int(99));
        }
        assert!(Station::read(&fastnbt::to_bytes(&root).unwrap()).is_none());
    }

    #[test]
    fn workstation_order_assigns_novices_but_preserves_experienced_career() {
        let mut novice: Compound = fastnbt::from_bytes(&crate::capsule::tests::sample()).unwrap();
        novice.insert("Xp".into(), Value::Int(0));
        if let Some(Value::Compound(data)) = novice.get_mut("VillagerData") {
            data.insert("profession".into(), Value::String("minecraft:none".into()));
        }
        let novice_item =
            crate::capsule::encode_item(&fastnbt::to_bytes(&novice).unwrap()).unwrap();

        let mut before_villager = Station::read(&empty()).unwrap();
        assert!(before_villager.add_workstation("minecraft:lectern"));
        assert!(before_villager.place_villager(&novice_item));
        assert_eq!(
            before_villager.machine.profession().as_deref(),
            Some("minecraft:librarian")
        );
        assert!(before_villager.can_restock());

        let mut after_villager = Station::read(&empty()).unwrap();
        assert!(after_villager.place_villager(&novice_item));
        assert!(after_villager.add_workstation("minecraft:lectern"));
        assert!(after_villager.can_restock());
        assert!(!after_villager.add_workstation("minecraft:lectern"));

        let mut experienced = Station::read(&empty()).unwrap();
        experienced.machine.villager = crate::capsule::tests::sample();
        assert!(experienced.add_workstation("minecraft:blast_furnace"));
        assert_eq!(
            experienced.machine.profession().as_deref(),
            Some("minecraft:librarian")
        );
        assert!(!experienced.can_restock());

        let mut station = before_villager;
        station.next_restock = 1278;
        let saved = station.write(Pos { x: 8, y: 64, z: -3 }).unwrap();
        let reloaded = Station::read(&saved).unwrap();
        assert!(reloaded.can_restock());
        assert_eq!(reloaded.next_restock, 1278);
        assert_eq!(reloaded.workstation.as_deref(), Some("minecraft:lectern"));
        let drops = reloaded.drops();
        assert_eq!(drops.len(), 2);
        assert_eq!(
            stack_id(drops.last().unwrap()).as_deref(),
            Some("minecraft:lectern")
        );
        let pos = Pos { x: 8, y: 64, z: -3 };
        let initial = next_restock(1000, pos);
        assert!((2200..4600).contains(&initial));
        assert_eq!(next_restock(1000, pos), initial);
        let mut removed = reloaded;
        let villager = removed.machine.take_villager().unwrap();
        assert!(crate::capsule::decode_item(&villager).is_ok());
        assert!(removed.place_villager(&villager));
        assert_eq!(removed.next_restock, 0);
        assert!(removed.machine.take_villager().is_some());
        assert_eq!(
            removed
                .take_workstation()
                .and_then(|stack| stack_id(&stack)),
            Some("minecraft:lectern".into())
        );
        assert!(removed.workstation.is_none());
    }

    #[test]
    fn station_refuses_a_villager_capsule_in_commodity_output() {
        let mut station = Station::read(&empty()).unwrap();
        station.machine.output[0] = Some(
            fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(crate::capsule::ITEM.into())),
                ("count".into(), Value::Int(1)),
            ]))
            .unwrap(),
        );
        assert!(station.write(Pos { x: 8, y: 64, z: -3 }).is_none());
    }

    #[test]
    fn automatic_trader_restocks_only_after_saved_deadline() {
        let pos = Pos { x: 8, y: 64, z: -3 };
        let mut station = Station::read(&empty()).unwrap();
        let mut adult: Compound = fastnbt::from_bytes(&crate::capsule::tests::sample()).unwrap();
        adult.insert("Age".into(), Value::Int(0));
        station.machine.villager = fastnbt::to_bytes(&adult).unwrap();
        assert!(station.add_workstation("minecraft:lectern"));
        station.next_restock = 1200;
        let mut station = Station::read(&station.write(pos).unwrap()).unwrap();
        assert!(station.can_restock());
        assert!(!station.tick(1200, pos, |_| Some(64), None));
        assert_eq!(station.next_restock, 1200);
        assert!(station.tick(1220, pos, |_| Some(64), None));
        assert!(station.next_restock > 1220);
    }

    #[test]
    fn automatic_trader_blocks_and_retries_only_at_saved_game_time_boundaries() {
        let pos = Pos { x: 8, y: 64, z: -3 };
        let mut station = Station::read(&empty()).unwrap();
        let tagged = |id: &str, count: i32, marker: &str| {
            Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(count)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        Value::Compound(Compound::from([(
                            "marker".into(),
                            Value::String(marker.into()),
                        )])),
                    )])),
                ),
            ])
        };
        let buy = tagged("minecraft:emerald", 4, "payment");
        let sell = tagged("minecraft:bread", 3, "result");
        let offer = Value::Compound(Compound::from([
            ("buy".into(), Value::Compound(buy.clone())),
            ("sell".into(), Value::Compound(sell.clone())),
            ("uses".into(), Value::Int(0)),
            ("maxUses".into(), Value::Int(12)),
            ("xp".into(), Value::Int(5)),
        ]));
        let mut adult: Compound = fastnbt::from_bytes(&crate::capsule::tests::sample()).unwrap();
        adult.insert("Age".into(), Value::Int(0));
        adult.insert(
            "Offers".into(),
            Value::Compound(Compound::from([(
                "Recipes".into(),
                Value::List(vec![offer]),
            )])),
        );
        station.machine.villager = fastnbt::to_bytes(&adult).unwrap();
        station.machine.input[0] =
            Some(fastnbt::to_bytes(&tagged("minecraft:emerald", 8, "payment")).unwrap());
        station.machine.output = std::array::from_fn(|_| {
            Some(fastnbt::to_bytes(&tagged("minecraft:bread", 64, "other")).unwrap())
        });
        let before = station.machine.clone();

        assert!(station.tick(20, pos, |_| Some(64), None));
        assert_eq!(station.machine.input, before.input);
        assert_eq!(station.machine.output, before.output);
        assert_eq!(station.machine.villager, before.villager);
        let mut station = Station::read(&station.write(pos).unwrap()).unwrap();
        station.machine.output[0] = None;
        assert!(!station.tick(20, pos, |_| Some(64), None));
        assert!(!station.tick(21, pos, |_| Some(64), None));
        assert_eq!(station.machine.input, before.input);
        assert!(station.tick(40, pos, |_| Some(64), None));
        let remainder: Compound =
            fastnbt::from_bytes(station.machine.input[0].as_deref().unwrap()).unwrap();
        assert_eq!(remainder, buy);
        let result: Compound =
            fastnbt::from_bytes(station.machine.output[0].as_deref().unwrap()).unwrap();
        assert_eq!(result, sell);
        assert_eq!(station.machine.output[1..], before.output[1..]);
        let resident: Compound = fastnbt::from_bytes(&station.machine.villager).unwrap();
        assert_eq!(resident.get("Xp"), Some(&Value::Int(149)));
        let Some(Value::Compound(offers)) = resident.get("Offers") else {
            panic!("missing offers")
        };
        let Some(Value::List(recipes)) = offers.get("Recipes") else {
            panic!("missing recipes")
        };
        let Value::Compound(recipe) = &recipes[0] else {
            panic!("missing recipe")
        };
        assert_eq!(recipe.get("uses"), Some(&Value::Int(1)));
        let after = station.machine.clone();
        let mut station = Station::read(&station.write(pos).unwrap()).unwrap();
        assert!(!station.tick(40, pos, |_| Some(64), None));
        assert!(!station.tick(41, pos, |_| Some(64), None));
        assert_eq!(station.machine.input, after.input);
        assert_eq!(station.machine.output, after.output);
        assert_eq!(station.machine.villager, after.villager);
    }

    #[test]
    fn automatic_trader_ages_resident_even_without_inputs_and_persists_growth() {
        let pos = Pos { x: 8, y: 64, z: -3 };
        let mut station = Station::read(&empty()).unwrap();
        station.machine.villager = crate::capsule::tests::sample();
        assert!(station.tick(20, pos, |_| Some(64), None));
        let saved = station.write(pos).unwrap();
        let mut station = Station::read(&saved).unwrap();
        let fields: Compound = fastnbt::from_bytes(&station.machine.villager).unwrap();
        assert_eq!(fields.get("Age"), Some(&Value::Int(-2380)));
        assert!(station.tick(40, pos, |_| Some(64), None));
        let fields: Compound = fastnbt::from_bytes(&station.machine.villager).unwrap();
        assert_eq!(fields.get("Age"), Some(&Value::Int(-2360)));
        assert!(station.machine.output.iter().all(Option::is_none));
    }
}
