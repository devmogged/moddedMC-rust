//! Offline trade-machine rules. Actual item transfers are staged in a cloned
//! snapshot and committed only if every ingredient and output slot fits.
//! These rules are used by Easy Villagers' manual and automatic traders. The
//! original GUI remains client parity work; native merchant generation runs
//! inside the same candidate snapshot as the offline trade rules.

use std::collections::HashMap;

use fastnbt::{IntArray, Value};
use moddedmc_api::{Pos, content::World};

type Compound = HashMap<String, Value>;
const MAX_STACK: i32 = 99;
pub const SLOTS: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TradeError {
    InvalidVillager,
    InvalidOffer,
    OutOfStock,
    MissingInputs,
    FullOutputs,
}

#[derive(Clone, Debug)]
struct Stack {
    fields: Compound,
    id: String,
    count: i32,
}

impl Stack {
    fn decode(fields: &Compound) -> Option<Self> {
        let id = match fields.get("id")? {
            Value::String(id) if id.contains(':') && id != "minecraft:air" => id.clone(),
            _ => return None,
        };
        let count = match fields.get("count")? {
            Value::Byte(count) => i32::from(*count),
            Value::Int(count) => *count,
            _ => return None,
        };
        if matches!(fields.get("components"), Some(value) if !matches!(value, Value::Compound(_))) {
            return None;
        }
        if let Some(Value::Compound(components)) = fields.get("components")
            && let Some(value) = components.get("minecraft:max_stack_size")
            && !matches!(value, Value::Int(maximum) if (1..=MAX_STACK).contains(maximum))
        {
            return None;
        }
        let stack = Self {
            fields: fields.clone(),
            id,
            count,
        };
        (count > 0 && count <= stack.stack_limit()).then_some(stack)
    }

    fn from_value(value: &Value) -> Option<Self> {
        let Value::Compound(compound) = value else {
            return None;
        };
        Self::decode(compound)
    }

    fn to_value(&self) -> Value {
        let mut fields = self.fields.clone();
        fields.insert("count".into(), Value::Int(self.count));
        Value::Compound(fields)
    }

    fn identical(&self, other: &Stack) -> bool {
        fn patch(stack: &Stack) -> Option<&Value> {
            stack.fields.get("components").filter(
                |value| !matches!(value, Value::Compound(components) if components.is_empty()),
            )
        }
        // The host may reserialize an absent patch as an empty compound.
        // Both represent an unmodified item and share the same slot capacity.
        self.id == other.id && patch(self) == patch(other)
    }

    // AutoTraderTileentity.java:93-108 tests the ItemCost predicate, not
    // stack identity. An unconstrained cost accepts any stack of its item.
    fn matches_cost(&self, cost: &Stack) -> bool {
        if self.id != cost.id {
            return false;
        }
        let Some(Value::Compound(required)) = cost.fields.get("components") else {
            return true;
        };
        if required.is_empty() {
            return true;
        }
        // ItemCost predicates constrain only the listed components. Resolve
        // effective native values, including item defaults, through the host.
        if let Some(stacks) = crate::RUNTIME.get().and_then(|runtime| runtime.stacks) {
            let (Some(actual), Some(expected)) = (write_stack(self), write_stack(cost)) else {
                return false;
            };
            return required.keys().all(|id| {
                if id.starts_with('!') {
                    return self.identical(cost);
                }
                stacks
                    .component(&expected, id)
                    .is_some_and(|value| stacks.component(&actual, id).as_ref() == Some(&value))
            });
        }
        // Standalone tests have no item registry: compare explicit values.
        let Some(Value::Compound(actual)) = self.fields.get("components") else {
            return false;
        };
        required.iter().all(|(id, value)| {
            if id.starts_with('!') {
                self.identical(cost)
            } else {
                actual.get(id) == Some(value)
            }
        })
    }

    fn stack_limit(&self) -> i32 {
        self.fields
            .get("components")
            .and_then(|components| match components {
                Value::Compound(fields) => fields.get("minecraft:max_stack_size"),
                _ => None,
            })
            .and_then(|value| match value {
                Value::Int(count) => Some(*count),
                _ => None,
            })
            .unwrap_or(MAX_STACK)
            .clamp(1, MAX_STACK)
    }
}

fn read_stack(bytes: &[u8]) -> Option<Stack> {
    let fields: Compound = fastnbt::from_bytes(bytes).ok()?;
    Stack::decode(&fields)
}

/// Persisted Auto Trader banks contain commodity stacks only. Villager
/// capsules have a dedicated machine slot and may never be smuggled through a
/// merchant offer result or a corrupted input/output bank.
pub(crate) fn valid_commodity_stack(bytes: &[u8]) -> bool {
    read_stack(bytes).is_some_and(|stack| stack.id != crate::capsule::ITEM)
}

fn write_stack(stack: &Stack) -> Option<Vec<u8>> {
    let Value::Compound(fields) = stack.to_value() else {
        return None;
    };
    fastnbt::to_bytes(&fields).ok()
}

// Keep the exact saved bytes of untouched slots. NBT compound serialization
// does not guarantee key order; re-encoding unrelated stacks creates needless
// state changes and can invalidate an outstanding exact-stack comparison.
fn write_bank(
    original: &[Option<Vec<u8>>; SLOTS],
    next: &[Option<Stack>; SLOTS],
) -> Option<[Option<Vec<u8>>; SLOTS]> {
    let mut encoded = original.clone();
    for (index, slot) in next.iter().enumerate() {
        let previous = match original[index].as_deref() {
            Some(bytes) => Some(read_stack(bytes)?),
            None => None,
        };
        encoded[index] = match (previous.as_ref(), slot.as_ref()) {
            (Some(old), Some(new)) if old.count == new.count && old.fields == new.fields => {
                original[index].clone()
            }
            (_, Some(new)) => Some(write_stack(new)?),
            (_, None) => None,
        };
    }
    Some(encoded)
}

fn actual_stack_limit(stack: &Stack, max_count: &impl Fn(&[u8]) -> Option<u32>) -> Option<u32> {
    let mut probe = stack.clone();
    probe.count = 1;
    let bytes = write_stack(&probe)?;
    max_count(&bytes)
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TradeResult {
    pub index: usize,
    pub xp: i32,
    pub uses: i32,
}

/// A complete local workbench transaction: all 4 inputs, all 4 outputs, and
/// the villager's full NBT are replaced together or not at all.
#[derive(Clone, Debug, Default)]
pub struct Machine {
    pub villager: Vec<u8>,
    pub input: [Option<Vec<u8>>; SLOTS],
    pub output: [Option<Vec<u8>>; SLOTS],
    pub selected: usize,
}

#[derive(Clone)]
struct Offer {
    a: Stack,
    b: Option<Stack>,
    result: Stack,
    uses: i32,
    max_uses: i32,
    xp: i32,
}

fn get_int(fields: &Compound, key: &str, default: i32) -> i32 {
    match fields.get(key) {
        Some(Value::Int(value)) => *value,
        Some(Value::Byte(value)) => i32::from(*value),
        _ => default,
    }
}

fn get_compound<'a>(fields: &'a Compound, key: &str) -> Option<&'a Compound> {
    match fields.get(key) {
        Some(Value::Compound(fields)) => Some(fields),
        _ => None,
    }
}

fn get_recipes(villager: &Compound) -> Option<&[Value]> {
    let offers = get_compound(villager, "Offers")?;
    let Some(Value::List(recipes)) = offers.get("Recipes") else {
        return None;
    };
    Some(recipes)
}

/// Vanilla merchant XP thresholds for levels 1 through 5.
fn next_merchant_level(villager: &Compound, xp: i32) -> Option<i32> {
    const XP_THRESHOLDS: [i32; 5] = [0, 10, 70, 150, 250];
    let Some(Value::Compound(data)) = villager.get("VillagerData") else {
        return None;
    };
    if !matches!(data.get("profession"), Some(Value::String(profession))
        if profession != "minecraft:none" && profession != "minecraft:nitwit")
    {
        return None;
    }
    let level = get_int(data, "level", 1);
    if !(1..5).contains(&level) || xp < XP_THRESHOLDS[level as usize] {
        return None;
    }
    Some(level + 1)
}

pub(crate) fn native_merchant_update(
    world: World<'_>,
    pos: Pos,
    saved: &[u8],
    advance: bool,
) -> Option<Vec<u8>> {
    let identity = crate::capsule::validate_mob(saved).ok()?;
    let updated = crate::RUNTIME.get()?.mobs?.villager_saved_update(
        world,
        [
            f64::from(pos.x) + 0.5,
            f64::from(pos.y),
            f64::from(pos.z) + 0.5,
        ],
        saved,
        None,
        advance,
    )?;
    (crate::capsule::validate_mob(&updated).ok()? == identity).then_some(updated)
}

/// Initialize missing offers once a resident is an adult with a profession.
/// Do not reroll an existing list or write a changed encoding every tick.
pub(crate) fn ensure_native_offers(world: World<'_>, pos: Pos, saved: &mut Vec<u8>) -> bool {
    let Ok(fields) = fastnbt::from_bytes::<Compound>(saved) else {
        return false;
    };
    if get_int(&fields, "Age", 0) < 0
        || get_recipes(&fields).is_some_and(|offers| !offers.is_empty())
        || !matches!(get_compound(&fields, "VillagerData").and_then(|data| data.get("profession")),
            Some(Value::String(id)) if id != "minecraft:none" && id != "minecraft:nitwit")
    {
        return false;
    }
    let Some(updated) = native_merchant_update(world, pos, saved, false) else {
        return false;
    };
    if !fastnbt::from_bytes::<Compound>(&updated)
        .ok()
        .is_some_and(|fields| get_recipes(&fields).is_some_and(|offers| !offers.is_empty()))
    {
        return false;
    }
    *saved = updated;
    true
}

/// Prepare a reroll without mutating the resident until native generation succeeds.
fn reroll_candidate(saved: &[u8]) -> Option<Vec<u8>> {
    let mut fields: Compound = fastnbt::from_bytes(saved).ok()?;
    if get_int(&fields, "Xp", 0) != 0
        || get_int(&fields, "Age", 0) < 0
        || !matches!(get_compound(&fields, "VillagerData").and_then(|data| data.get("profession")),
            Some(Value::String(id)) if id != "minecraft:none" && id != "minecraft:nitwit")
    {
        return None;
    }
    fields.remove("Offers");
    fastnbt::to_bytes(&fields).ok()
}

pub(crate) fn reroll_native_offers(world: World<'_>, pos: Pos, saved: &[u8]) -> Option<Vec<u8>> {
    let mut candidate = reroll_candidate(saved)?;
    ensure_native_offers(world, pos, &mut candidate).then_some(candidate)
}

fn gossip_type_id(value: &Value) -> Option<i32> {
    match value {
        Value::Int(id) if (0..=4).contains(id) => Some(*id),
        Value::String(name) => match name.as_str() {
            "major_negative" => Some(0),
            "minor_negative" => Some(1),
            "minor_positive" => Some(2),
            "major_positive" => Some(3),
            "trading" => Some(4),
            _ => None,
        },
        _ => None,
    }
}

fn gossip_weight(value: &Value) -> Option<i32> {
    match gossip_type_id(value)? {
        0 => Some(-5),
        1 => Some(-1),
        2 | 4 => Some(1),
        3 => Some(5),
        _ => None,
    }
}

/// Easy Villagers' default universal-reputation setting sums all positive
/// vanilla gossip, weighted by GossipType, across every target UUID.
fn universal_reputation(villager: &Compound) -> i32 {
    let Some(Value::List(gossips)) = villager.get("Gossips") else {
        return 0;
    };
    gossips.iter().fold(0_i32, |total, gossip| {
        let Value::Compound(fields) = gossip else {
            return total;
        };
        if !matches!(fields.get("Target"), Some(Value::IntArray(target)) if target.len() == 4) {
            return total;
        }
        let Some(weight) = fields
            .get("Type")
            .and_then(gossip_weight)
            .filter(|w| *w > 0)
        else {
            return total;
        };
        total.saturating_add(get_int(fields, "Value", 0).saturating_mul(weight))
    })
}

fn personal_reputation(villager: &Compound, player: [u8; 16]) -> i32 {
    let Some(Value::List(gossips)) = villager.get("Gossips") else {
        return 0;
    };
    let uuid = uuid_words(player);
    gossips.iter().fold(0_i32, |total, gossip| {
        let Value::Compound(fields) = gossip else {
            return total;
        };
        if !matches!(fields.get("Target"), Some(Value::IntArray(target)) if target.as_ref() == uuid)
        {
            return total;
        }
        let Some(weight) = fields.get("Type").and_then(gossip_weight) else {
            return total;
        };
        total.saturating_add(get_int(fields, "Value", 0).saturating_mul(weight))
    })
}

fn uuid_words(uuid: [u8; 16]) -> [i32; 4] {
    std::array::from_fn(|index| {
        let offset = index * 4;
        i32::from_be_bytes([
            uuid[offset],
            uuid[offset + 1],
            uuid[offset + 2],
            uuid[offset + 3],
        ])
    })
}

/// Vanilla Villager.onReputationEventFrom(Trade): merge two trading gossip
/// points for this player, cap at 25, and preserve all unrelated gossip.
fn add_trade_gossip(villager: &mut Compound, player: [u8; 16]) -> bool {
    if !villager.contains_key("Gossips") {
        villager.insert("Gossips".into(), Value::List(Vec::new()));
    }
    let Some(Value::List(gossips)) = villager.get_mut("Gossips") else {
        return false;
    };
    let target = uuid_words(player);
    let target_tag = Value::IntArray(IntArray::new(target.to_vec()));
    let existing = gossips.iter().enumerate().find_map(|(index, entry)| {
        let Value::Compound(fields) = entry else {
            return None;
        };
        let same_target = fields.get("Target") == Some(&target_tag);
        let trading = fields.get("Type").and_then(gossip_type_id) == Some(4);
        (same_target && trading).then(|| (index, get_int(fields, "Value", 0)))
    });
    if let Some((index, old)) = existing {
        let sum = old.saturating_add(2);
        let next = if sum > 25 { 25.max(old) } else { sum };
        if next < 2 {
            gossips.remove(index);
        } else if let Some(Value::Compound(fields)) = gossips.get_mut(index) {
            fields.insert("Value".into(), Value::Int(next));
        } else {
            return false;
        }
    } else {
        gossips.push(Value::Compound(Compound::from([
            ("Target".into(), target_tag),
            ("Type".into(), Value::String("trading".into())),
            ("Value".into(), Value::Int(2)),
        ])));
    }
    true
}

fn get_offer(value: &Value) -> Option<Offer> {
    get_offer_for(value, false, 0, None)
}

fn get_offer_for(
    value: &Value,
    manual: bool,
    reputation: i32,
    hero_amplifier: Option<u8>,
) -> Option<Offer> {
    let Value::Compound(fields) = value else {
        return None;
    };
    let mut a = Stack::from_value(fields.get("buy")?)?;
    // Merchant offers encode an empty optional second ingredient as an empty
    // item stack. Missing buyB also denotes a single-ingredient offer.
    let b = match fields.get("buyB") {
        None => None,
        Some(Value::Compound(second)) if second.is_empty() => None,
        Some(Value::Compound(second))
            if second.get("id") == Some(&Value::String("minecraft:air".into())) =>
        {
            None
        }
        Some(value) => Some(Stack::from_value(value)?),
    };
    let result = Stack::from_value(fields.get("sell")?)?;
    if a.id == crate::capsule::ITEM
        || b.as_ref()
            .is_some_and(|cost| cost.id == crate::capsule::ITEM)
        || result.id == crate::capsule::ITEM
    {
        return None;
    }
    let uses = get_int(fields, "uses", 0);
    let max_uses = get_int(fields, "maxUses", 12);
    let xp = get_int(fields, "xp", 2);
    if uses < 0 || max_uses <= 0 || xp < 0 {
        return None;
    }
    // Vanilla MerchantOffer.getCostA(): count + positive demand adjustment +
    // special price; bounded by the item's actual maximum stack size.
    let multiplier = match fields.get("priceMultiplier") {
        None => 0.05_f32,
        Some(Value::Float(value)) if value.is_finite() && *value >= 0.0 => *value,
        Some(Value::Double(value)) if value.is_finite() && *value >= 0.0 => *value as f32,
        _ => return None,
    };
    let demand = get_int(fields, "demand", 0);
    // EasyVillagersEntity.recalculateOffers resets any stale per-player price
    // and applies the positive universal gossip discount for every offer.
    let special = ((reputation as f32 * multiplier).floor() as i32).saturating_neg();
    // Vanilla merchant pricing subtracts at least one item for an active
    // Hero of the Village effect, in addition to reputation.
    let hero_discount = if manual {
        hero_amplifier.map_or(0, |amplifier| {
            ((f64::from(a.count) * (0.3 + 0.0625 * f64::from(amplifier))).floor() as i32).max(1)
        })
    } else {
        0
    };
    let demand_price = (a.count as f32 * demand as f32 * multiplier)
        .floor()
        .max(0.0) as i32;
    let displayed = a
        .count
        .saturating_add(demand_price)
        .saturating_add(special)
        .saturating_sub(hero_discount)
        .clamp(1, a.stack_limit());
    // AutoTraderTileentity#getAutoTradeInputA deliberately caps automatic
    // price A at the undiscounted base cost, even if demand raises the
    // displayed merchant cost. Negative discounts still apply.
    a.count = if manual {
        displayed
    } else {
        displayed.min(a.count)
    };
    Some(Offer {
        a,
        b,
        result,
        uses,
        max_uses,
        xp,
    })
}

fn priced_offer(
    villager: &Compound,
    selected: usize,
    manual: bool,
    player: Option<[u8; 16]>,
    hero_amplifier: Option<u8>,
    max_count: &impl Fn(&[u8]) -> Option<u32>,
) -> Option<(Offer, u32)> {
    let selected = get_recipes(villager)?.get(selected)?;
    let reputation = if crate::config::get().universal_reputation {
        universal_reputation(villager)
    } else if manual {
        player.map_or(0, |uuid| personal_reputation(villager, uuid))
    } else {
        0
    };
    let mut offer = get_offer_for(selected, manual, reputation, hero_amplifier)?;
    let limit = actual_stack_limit(&offer.a, max_count)?;
    if !(1..=MAX_STACK as u32).contains(&limit) {
        return None;
    }
    offer.a.count = offer.a.count.min(limit as i32);
    if let Some(cost) = offer.b.as_ref() {
        let limit = actual_stack_limit(cost, max_count)?;
        if !(1..=MAX_STACK as u32).contains(&limit) || cost.count > limit as i32 {
            return None;
        }
    }
    let result_limit = actual_stack_limit(&offer.result, max_count)?;
    (1..=MAX_STACK as u32)
        .contains(&result_limit)
        .then_some((offer, result_limit))
}

/// Stock-client substitute for the source's three trade-preview slots.
/// Use exactly the prices and item limits the transaction will use.
fn describe_offer(
    saved: &[u8],
    selected: usize,
    manual: bool,
    player: Option<[u8; 16]>,
    hero_amplifier: Option<u8>,
    max_count: impl Fn(&[u8]) -> Option<u32>,
) -> Option<String> {
    let villager: Compound = fastnbt::from_bytes(saved).ok()?;
    crate::capsule::validate_mob(saved).ok()?;
    let count = get_recipes(&villager)?.len();
    let (offer, _) = priced_offer(
        &villager,
        selected,
        manual,
        player,
        hero_amplifier,
        &max_count,
    )?;
    let label = |stack: &Stack| {
        format!(
            "{} {}",
            stack.count,
            stack.id.strip_prefix("minecraft:").unwrap_or(&stack.id)
        )
    };
    let mut costs = label(&offer.a);
    if let Some(b) = offer.b.as_ref() {
        costs.push_str(&format!(" + {}", label(b)));
    }
    Some(format!(
        "Offer {}/{}: {} -> {} ({} left)",
        selected + 1,
        count,
        costs,
        label(&offer.result),
        (offer.max_uses - offer.uses).max(0)
    ))
}

pub(crate) fn offer_feedback(
    saved: &[u8],
    selected: usize,
    manual: bool,
    player: Option<[u8; 16]>,
    hero_amplifier: Option<u8>,
) -> Option<String> {
    let stacks = crate::RUNTIME.get()?.stacks?;
    describe_offer(saved, selected, manual, player, hero_amplifier, |saved| {
        stacks.info(saved).map(|info| info.max_count)
    })
}

pub(crate) fn automatic_preview(
    saved: &[u8],
    selected: usize,
) -> Option<([Option<Vec<u8>>; 3], bool)> {
    let stacks = crate::RUNTIME.get()?.stacks?;
    let villager = fastnbt::from_bytes(saved).ok()?;
    let (offer, _) = priced_offer(&villager, selected, false, None, None, &|saved| {
        stacks.info(saved).map(|info| info.max_count)
    })?;
    Some((
        [
            Some(write_stack(&offer.a)?),
            offer.b.as_ref().and_then(write_stack),
            Some(write_stack(&offer.result)?),
        ],
        offer.uses >= offer.max_uses,
    ))
}

fn subtract(input: &mut [Option<Stack>], needed: &Stack) -> bool {
    let mut count = needed.count;
    for slot in input.iter_mut().flatten() {
        if slot.matches_cost(needed) {
            let taken = slot.count.min(count);
            slot.count -= taken;
            count -= taken;
            if count == 0 {
                break;
            }
        }
    }
    if count != 0 {
        return false;
    }
    for slot in input.iter_mut() {
        if slot.as_ref().is_some_and(|stack| stack.count == 0) {
            *slot = None;
        }
    }
    true
}

fn insert(output: &mut [Option<Stack>; SLOTS], incoming: &Stack, maximum: i32) -> bool {
    let mut left = incoming.count;
    let limit = incoming.stack_limit().min(maximum);
    for slot in output.iter_mut().flatten() {
        if slot.identical(incoming) {
            let fitted = (limit - slot.count).max(0).min(left);
            slot.count += fitted;
            left -= fitted;
            if left == 0 {
                return true;
            }
        }
    }
    for slot in output.iter_mut().filter(|slot| slot.is_none()) {
        let fitted = left.min(limit);
        *slot = Some(Stack {
            count: fitted,
            ..incoming.clone()
        });
        left -= fitted;
        if left == 0 {
            return true;
        }
    }
    false
}

impl Machine {
    pub(crate) fn select_offer(&mut self, forward: bool) -> bool {
        let Ok(villager) = fastnbt::from_bytes(&self.villager) else {
            return false;
        };
        let Some(count) = get_recipes(&villager)
            .map(<[Value]>::len)
            .filter(|&n| n > 0)
        else {
            return false;
        };
        let selected = self.selected % count;
        self.selected = if forward {
            (selected + 1) % count
        } else {
            (selected + count - 1) % count
        };
        true
    }

    pub fn profession(&self) -> Option<String> {
        let villager: Compound = fastnbt::from_bytes(&self.villager).ok()?;
        crate::capsule::validate_mob(&self.villager).ok()?;
        let data = get_compound(&villager, "VillagerData")?;
        let Value::String(profession) = data.get("profession")? else {
            return None;
        };
        Some(profession.clone())
    }

    /// Workstation-triggered restock of the villager's saved merchant offers.
    /// Every entry must be valid or the complete original NBT is retained.
    /// Native regeneration of depleted trade offers is future generic merchant
    /// support; existing offers use vanilla demand decay before their uses
    /// counter is reset, matching MerchantOffer.updateDemand().
    pub fn restock(&mut self) -> bool {
        let Ok(mut villager): Result<Compound, _> = fastnbt::from_bytes(&self.villager) else {
            return false;
        };
        if crate::capsule::validate_mob(&self.villager).is_err() {
            return false;
        }
        let Some(Value::Compound(offers)) = villager.get_mut("Offers") else {
            return false;
        };
        let Some(Value::List(recipes)) = offers.get_mut("Recipes") else {
            return false;
        };
        if recipes.iter().any(|recipe| get_offer(recipe).is_none()) {
            return false;
        }
        let mut changed = false;
        for recipe in recipes {
            let Value::Compound(offer) = recipe else {
                return false;
            };
            let uses = get_int(offer, "uses", 0);
            let maximum = get_int(offer, "maxUses", 12);
            let demand = get_int(offer, "demand", 0);
            // Vanilla MerchantOffer.updateDemand runs for every offer before
            // uses are reset: demand += uses - (maxUses - uses). An unused
            // offer therefore cools down toward its base price over restocks.
            let delta = uses.saturating_sub(maximum.saturating_sub(uses));
            let next_demand = demand.saturating_add(delta);
            if uses != 0 || next_demand != demand {
                changed = true;
            }
            offer.insert("demand".into(), Value::Int(next_demand));
            offer.insert("uses".into(), Value::Int(0));
        }
        if !changed {
            return false;
        }
        let Ok(bytes) = fastnbt::to_bytes(&villager) else {
            return false;
        };
        if crate::capsule::validate_mob(&bytes).is_err() {
            return false;
        }
        self.villager = bytes;
        true
    }

    /// Accept as many units of the held stack as will fit in the input bank.
    /// The caller only shrinks the player's stack after committing this
    /// replacement machine state.
    pub fn insert_input(&mut self, bytes: &[u8], maximum: u32) -> u32 {
        if maximum == 0 {
            return 0;
        }
        let Some(stack) = read_stack(bytes) else {
            return 0;
        };
        let max = i32::try_from(maximum)
            .unwrap_or(MAX_STACK)
            .clamp(1, MAX_STACK);
        if stack.count > max {
            return 0;
        }
        // Never let a captured villager item enter a commodity inventory.
        if stack.id == crate::capsule::ITEM {
            return 0;
        }
        let Some(mut bank) = self
            .input
            .iter()
            .map(|slot| slot.as_deref().and_then(read_stack))
            .collect::<Vec<_>>()
            .try_into()
            .ok()
        else {
            return 0;
        };
        let mut accepted = 0_u32;
        for _ in 0..stack.count {
            if !insert(
                &mut bank,
                &Stack {
                    count: 1,
                    ..stack.clone()
                },
                max,
            ) {
                break;
            }
            accepted += 1;
        }
        if accepted == 0 {
            return 0;
        }
        let Some(encoded) = write_bank(&self.input, &bank) else {
            return 0;
        };
        self.input = encoded;
        accepted
    }

    /// Output is available only after a complete successful trade. Read
    /// without removing first; extraction is recorded in the durable machine
    /// state before presenting the item to the player.
    pub fn pop_output(&mut self) -> Option<Vec<u8>> {
        let (index, stack) = self
            .output
            .iter()
            .enumerate()
            .find_map(|(index, stack)| stack.as_ref().map(|stack| (index, stack.clone())))?;
        self.output[index] = None;
        Some(stack)
    }

    pub fn pop_input(&mut self) -> Option<Vec<u8>> {
        let index = self.input.iter().position(Option::is_some)?;
        self.input[index].take()
    }

    pub fn place_villager(&mut self, item: &[u8]) -> bool {
        if !self.villager.is_empty() {
            return false;
        }
        let Ok(villager) = crate::capsule::decode_item(item) else {
            return false;
        };
        self.villager = villager;
        true
    }

    pub fn take_villager(&mut self) -> Option<Vec<u8>> {
        let item = crate::capsule::encode_item(&self.villager).ok()?;
        self.villager.clear();
        Some(item)
    }

    /// Run the current trade once. The machine and saved merchant state are
    /// unchanged on every error, including partial input/output failures.
    pub fn trade_once(&mut self) -> Result<TradeResult, TradeError> {
        self.trade_once_with_limits(|_| Some(64))
    }

    /// The host supplies actual item stack limits (including non-64 and
    /// non-stackable items) for safe automated output merges.
    pub fn trade_once_with_limits(
        &mut self,
        max_count: impl Fn(&[u8]) -> Option<u32>,
    ) -> Result<TradeResult, TradeError> {
        self.trade_with_limits(max_count, false, None, None, None)
    }

    /// A stock-client player actively selecting a regular Trader offer pays
    /// the displayed merchant price, including demand and player discount.
    /// The Auto Trader's original undiscounted cost cap stays separate.
    pub fn trade_once_manual_with_limits(
        &mut self,
        max_count: impl Fn(&[u8]) -> Option<u32>,
    ) -> Result<TradeResult, TradeError> {
        self.trade_with_limits(max_count, true, None, None, None)
    }

    /// Manual Trader variant that records vanilla trading gossip for the
    /// player who completed the selected offer.
    pub fn trade_once_manual_for_player_with_limits(
        &mut self,
        max_count: impl Fn(&[u8]) -> Option<u32>,
        player: [u8; 16],
        hero_amplifier: Option<u8>,
    ) -> Result<TradeResult, TradeError> {
        self.trade_with_limits(max_count, true, Some(player), hero_amplifier, None)
    }

    pub(crate) fn trade_with_limits(
        &mut self,
        max_count: impl Fn(&[u8]) -> Option<u32>,
        manual: bool,
        player: Option<[u8; 16]>,
        hero_amplifier: Option<u8>,
        native: Option<(World<'_>, Pos)>,
    ) -> Result<TradeResult, TradeError> {
        let villager: Compound =
            fastnbt::from_bytes(&self.villager).map_err(|_| TradeError::InvalidVillager)?;
        crate::capsule::validate_mob(&self.villager).map_err(|_| TradeError::InvalidVillager)?;
        let (offer, result_limit) = priced_offer(
            &villager,
            self.selected,
            manual,
            player,
            hero_amplifier,
            &max_count,
        )
        .ok_or(TradeError::InvalidOffer)?;
        if offer.uses >= offer.max_uses {
            return Err(TradeError::OutOfStock);
        }
        let mut input: [Option<Stack>; SLOTS] = self
            .input
            .iter()
            .map(|slot| slot.as_deref().and_then(read_stack))
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| TradeError::MissingInputs)?;
        let mut output: [Option<Stack>; SLOTS] = self
            .output
            .iter()
            .map(|slot| slot.as_deref().and_then(read_stack))
            .collect::<Vec<_>>()
            .try_into()
            .map_err(|_| TradeError::FullOutputs)?;
        if self
            .input
            .iter()
            .zip(&input)
            .any(|(raw, parsed)| raw.is_some() && parsed.is_none())
        {
            return Err(TradeError::MissingInputs);
        }
        if self
            .output
            .iter()
            .zip(&output)
            .any(|(raw, parsed)| raw.is_some() && parsed.is_none())
        {
            return Err(TradeError::FullOutputs);
        }
        if !subtract(&mut input, &offer.a)
            || offer
                .b
                .as_ref()
                .is_some_and(|cost| !subtract(&mut input, cost))
        {
            return Err(TradeError::MissingInputs);
        }
        write_stack(&offer.result).ok_or(TradeError::InvalidOffer)?;
        if offer.result.count > result_limit as i32
            || !insert(&mut output, &offer.result, result_limit as i32)
        {
            return Err(TradeError::FullOutputs);
        }
        let (updated, result) = finish_trade(villager, &offer, self.selected, player, native)?;
        let input = write_bank(&self.input, &input).ok_or(TradeError::MissingInputs)?;
        let output = write_bank(&self.output, &output).ok_or(TradeError::FullOutputs)?;
        self.villager = updated;
        self.input = input;
        self.output = output;
        Ok(result)
    }
}

fn finish_trade(
    mut villager: Compound,
    offer: &Offer,
    selected: usize,
    player: Option<[u8; 16]>,
    native: Option<(World<'_>, Pos)>,
) -> Result<(Vec<u8>, TradeResult), TradeError> {
    let next_uses = offer.uses + 1;
    if let Some(Value::Compound(offers)) = villager.get_mut("Offers")
        && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
        && let Some(Value::Compound(fields)) = recipes.get_mut(selected)
    {
        fields.insert("uses".into(), Value::Int(next_uses));
    } else {
        return Err(TradeError::InvalidOffer);
    }
    let old_xp = get_int(&villager, "Xp", 0);
    let next_xp = old_xp.saturating_add(offer.xp);
    villager.insert("Xp".into(), Value::Int(next_xp));
    let next_level = next_merchant_level(&villager, next_xp);
    if native.is_none()
        && let Some(level) = next_level
        && let Some(Value::Compound(data)) = villager.get_mut("VillagerData")
    {
        data.insert("level".into(), Value::Int(level));
    }
    if let Some(player) = player
        && !add_trade_gossip(&mut villager, player)
    {
        return Err(TradeError::InvalidVillager);
    }
    let mut updated = fastnbt::to_bytes(&villager).map_err(|_| TradeError::InvalidVillager)?;
    if let Some((world, pos)) = native
        && let Some(level) = next_level
    {
        updated = native_merchant_update(world, pos, &updated, true)
            .ok_or(TradeError::InvalidVillager)?;
        let fields: Compound =
            fastnbt::from_bytes(&updated).map_err(|_| TradeError::InvalidVillager)?;
        if get_compound(&fields, "VillagerData").map(|data| get_int(data, "level", 1))
            != Some(level)
        {
            return Err(TradeError::InvalidVillager);
        }
    }
    crate::capsule::validate_mob(&updated).map_err(|_| TradeError::InvalidVillager)?;

    Ok((
        updated,
        TradeResult {
            index: selected,
            xp: offer.xp,
            uses: next_uses,
        },
    ))
}

pub(crate) fn merchant_revision(saved: &[u8], hero: Option<u8>) -> Vec<i8> {
    [
        u8::from(hero.is_some()),
        hero.unwrap_or(0),
        u8::from(crate::config::get().universal_reputation),
    ]
    .into_iter()
    .chain(saved.iter().copied())
    .map(|byte| byte as i8)
    .collect()
}

pub(crate) fn merchant_quotes(saved: &[u8], player: [u8; 16], hero: Option<u8>) -> Option<Vec<u8>> {
    let nbt: Compound = fastnbt::from_bytes(saved).ok()?;
    let recipes = get_recipes(&nbt)?;
    if !(1..=128).contains(&recipes.len()) {
        return None;
    }
    let stacks = crate::RUNTIME.get()?.stacks?;
    let limit = |bytes: &[u8]| stacks.info(bytes).map(|info| info.max_count);
    let mut rows = Vec::with_capacity(recipes.len());
    for index in 0..recipes.len() {
        let (quote, _) = priced_offer(&nbt, index, true, Some(player), hero, &limit)?;
        let item = |stack| {
            fastnbt::from_bytes::<Compound>(&write_stack(stack)?)
                .ok()
                .map(Value::Compound)
        };
        let mut row = Compound::from([
            ("buy".into(), item(&quote.a)?),
            ("sell".into(), item(&quote.result)?),
            ("uses".into(), Value::Int(quote.uses)),
            ("maxUses".into(), Value::Int(quote.max_uses)),
            ("xp".into(), Value::Int(quote.xp)),
        ]);
        if let Some(cost) = &quote.b {
            row.insert("buyB".into(), item(cost)?);
        }
        rows.push(Value::Compound(row));
    }
    let level = get_int(get_compound(&nbt, "VillagerData")?, "level", 1);
    fastnbt::to_bytes(&Compound::from([
        ("Offers".into(), Value::List(rows)),
        ("Level".into(), Value::Int(level)),
        ("Xp".into(), Value::Int(get_int(&nbt, "Xp", 0))),
        (
            "Revision".into(),
            Value::ByteArray(fastnbt::ByteArray::new(merchant_revision(saved, hero))),
        ),
    ]))
    .ok()
}

pub(crate) struct WalletTrade {
    pub villager: Vec<u8>,
    pub remaining: Vec<Option<Vec<u8>>>,
    pub result: Vec<u8>,
    pub max_count: u32,
    pub reward_experience: u32,
}

pub(crate) fn trade_from_wallet(
    saved: &[u8],
    wallet: &[Option<Vec<u8>>],
    selected: usize,
    player: [u8; 16],
    hero: Option<u8>,
    world: World<'_>,
    pos: Pos,
) -> Option<WalletTrade> {
    let villager: Compound = fastnbt::from_bytes(saved).ok()?;
    let stacks = crate::RUNTIME.get()?.stacks?;
    let limit = |bytes: &[u8]| stacks.info(bytes).map(|info| info.max_count);
    let (offer, max_count) = priced_offer(&villager, selected, true, Some(player), hero, &limit)?;
    if offer.uses >= offer.max_uses {
        return None;
    }
    let mut remaining = wallet
        .iter()
        .map(|slot| slot.as_deref().and_then(read_stack))
        .collect::<Vec<_>>();
    for (raw, parsed) in wallet.iter().zip(&remaining) {
        if raw.is_some() && parsed.is_none() {
            return None;
        }
    }
    if !subtract(&mut remaining, &offer.a)
        || offer
            .b
            .as_ref()
            .is_some_and(|cost| !subtract(&mut remaining, cost))
    {
        return None;
    }
    let remaining = remaining
        .iter()
        .zip(wallet)
        .map(|(after, old)| {
            if let Some(after) = after.as_ref().filter(|stack| stack.count > 0) {
                if old
                    .as_deref()
                    .and_then(read_stack)
                    .is_some_and(|old| old.count == after.count)
                {
                    Some(old.clone())
                } else {
                    Some(Some(write_stack(after)?))
                }
            } else {
                Some(None)
            }
        })
        .collect::<Option<Vec<_>>>()?;
    let result = write_stack(&offer.result)?;
    let reward_experience = match get_recipes(&villager)?.get(selected)? {
        Value::Compound(recipe)
            if !matches!(
                recipe.get("rewardExp"),
                Some(Value::Byte(0) | Value::Int(0))
            ) =>
        {
            let next_xp = get_int(&villager, "Xp", 0).saturating_add(offer.xp);
            let level_up = next_merchant_level(&villager, next_xp).is_some();
            let salt = world
                .game_time()
                .unwrap_or_default()
                .wrapping_add(i64::from(offer.uses));
            let bonus = (crate::utility::random_seed(pos, salt) % 4) as u32;
            3 + bonus + 5 * u32::from(level_up)
        }
        _ => 0,
    };
    let (villager, _) =
        finish_trade(villager, &offer, selected, Some(player), Some((world, pos))).ok()?;
    Some(WalletTrade {
        villager,
        remaining,
        result,
        max_count,
        reward_experience,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stack(id: &str, count: i32) -> Vec<u8> {
        fastnbt::to_bytes(&Compound::from([
            ("id".into(), Value::String(id.into())),
            ("count".into(), Value::Int(count)),
        ]))
        .unwrap()
    }

    fn gossip(target: [i32; 4], kind: &str, value: i32) -> Value {
        Value::Compound(Compound::from([
            (
                "Target".into(),
                Value::IntArray(IntArray::new(target.to_vec())),
            ),
            ("Type".into(), Value::String(kind.into())),
            ("Value".into(), Value::Int(value)),
        ]))
    }

    fn machine(max_uses: i32) -> Machine {
        let mut villager: Compound = fastnbt::from_bytes(&crate::capsule::tests::sample()).unwrap();
        let offer = Value::Compound(Compound::from([
            (
                "buy".into(),
                Value::Compound(fastnbt::from_bytes(&stack("minecraft:emerald", 4)).unwrap()),
            ),
            (
                "sell".into(),
                Value::Compound(fastnbt::from_bytes(&stack("minecraft:bread", 3)).unwrap()),
            ),
            ("uses".into(), Value::Int(0)),
            ("maxUses".into(), Value::Int(max_uses)),
            ("xp".into(), Value::Int(5)),
        ]));
        villager.insert(
            "Offers".into(),
            Value::Compound(Compound::from([(
                "Recipes".into(),
                Value::List(vec![offer]),
            )])),
        );
        Machine {
            villager: fastnbt::to_bytes(&villager).unwrap(),
            ..Machine::default()
        }
    }

    #[test]
    fn stock_offer_feedback_matches_transaction_and_remaining_stock() {
        let mut machine = machine(1);
        let mut villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        let Some(Value::Compound(offers)) = villager.get_mut("Offers") else {
            panic!("missing offers");
        };
        let Some(Value::List(recipes)) = offers.get_mut("Recipes") else {
            panic!("missing recipes");
        };
        let Value::Compound(offer) = &mut recipes[0] else {
            panic!("missing offer");
        };
        offer.insert(
            "buyB".into(),
            Value::Compound(fastnbt::from_bytes(&stack("minecraft:carrot", 2)).unwrap()),
        );
        machine.villager = fastnbt::to_bytes(&villager).unwrap();
        let feedback = |machine: &Machine| {
            describe_offer(&machine.villager, 0, false, None, None, |_| Some(64)).unwrap()
        };
        assert_eq!(
            feedback(&machine),
            "Offer 1/1: 4 emerald + 2 carrot -> 3 bread (1 left)"
        );
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        machine.input[1] = Some(stack("minecraft:carrot", 2));
        assert_eq!(machine.trade_once().unwrap().uses, 1);
        assert!(machine.input.iter().all(Option::is_none));
        assert_eq!(
            feedback(&machine),
            "Offer 1/1: 4 emerald + 2 carrot -> 3 bread (0 left)"
        );
    }

    #[test]
    fn unconstrained_trade_accepts_named_payment_and_preserves_remainder() {
        let mut machine = machine(2);
        let mut named = read_stack(&stack("minecraft:emerald", 6)).unwrap();
        let components = Value::Compound(Compound::from([(
            "minecraft:custom_name".into(),
            Value::String("Payment".into()),
        )]));
        named.fields.insert("components".into(), components.clone());
        machine.input[0] = Some(write_stack(&named).unwrap());

        assert_eq!(machine.trade_once().unwrap().uses, 1);
        let remaining = read_stack(machine.input[0].as_ref().unwrap()).unwrap();
        assert_eq!(remaining.count, 2);
        assert_eq!(remaining.fields.get("components"), Some(&components));
        assert_eq!(
            read_stack(machine.output[0].as_ref().unwrap())
                .unwrap()
                .count,
            3
        );
    }

    #[test]
    fn constrained_trade_requires_matching_components_but_preserves_extra_data() {
        let mut machine = machine(2);
        let mut villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        let Some(Value::Compound(offers)) = villager.get_mut("Offers") else {
            panic!("missing offers");
        };
        let Some(Value::List(recipes)) = offers.get_mut("Recipes") else {
            panic!("missing recipes");
        };
        let Value::Compound(offer) = &mut recipes[0] else {
            panic!("missing offer");
        };
        let Some(Value::Compound(buy)) = offer.get_mut("buy") else {
            panic!("missing payment");
        };
        buy.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_name".into(),
                Value::String("Payment".into()),
            )])),
        );
        machine.villager = fastnbt::to_bytes(&villager).unwrap();
        let mut wrong = read_stack(&stack("minecraft:emerald", 4)).unwrap();
        wrong.fields.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:custom_name".into(),
                Value::String("Other".into()),
            )])),
        );
        let wrong_bytes = write_stack(&wrong).unwrap();
        machine.input[0] = Some(wrong_bytes.clone());
        let saved = machine.villager.clone();
        assert!(machine.trade_once().is_err());
        assert_eq!(machine.villager, saved);
        assert_eq!(machine.input[0], Some(wrong_bytes.clone()));
        assert!(machine.output.iter().all(Option::is_none));

        let mut payment = read_stack(&stack("minecraft:emerald", 5)).unwrap();
        let components = Value::Compound(Compound::from([
            (
                "minecraft:custom_name".into(),
                Value::String("Payment".into()),
            ),
            (
                "minecraft:custom_data".into(),
                Value::Compound(Compound::from([("marker".into(), Value::Int(42))])),
            ),
        ]));
        payment
            .fields
            .insert("components".into(), components.clone());
        machine.input[1] = Some(write_stack(&payment).unwrap());
        assert_eq!(machine.trade_once().unwrap().uses, 1);
        assert_eq!(machine.input[0], Some(wrong_bytes));
        let remainder = read_stack(machine.input[1].as_ref().unwrap()).unwrap();
        assert_eq!(remainder.count, 1);
        assert_eq!(remainder.fields.get("components"), Some(&components));
        let result = read_stack(machine.output[0].as_ref().unwrap()).unwrap();
        assert_eq!((result.id.as_str(), result.count), ("minecraft:bread", 3));
    }

    #[test]
    fn consumes_inputs_and_produces_outputs_once_with_xp_and_stock() {
        let mut machine = machine(2);
        machine.input[0] = Some(stack("minecraft:emerald", 6));
        machine.input[1] = Some(stack("minecraft:emerald", 5));
        machine.output[0] = Some(stack("minecraft:bread", 61));
        let first = machine.trade_once().unwrap();
        assert_eq!(first.uses, 1);
        assert_eq!(
            read_stack(machine.input[0].as_ref().unwrap())
                .unwrap()
                .count,
            2
        );
        assert_eq!(
            read_stack(machine.output[0].as_ref().unwrap())
                .unwrap()
                .count,
            64
        );
        let second = machine.trade_once().unwrap();
        assert_eq!(second.uses, 2);
        let snapshot = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::OutOfStock));
        assert_eq!(machine.villager, snapshot.villager);
        assert_eq!(machine.input, snapshot.input);
        assert_eq!(machine.output, snapshot.output);
        let data: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        assert_eq!(get_int(&data, "Xp", 0), 154);
    }

    #[test]
    fn impossible_trade_preserves_every_slot_and_original_nbt() {
        let mut machine = machine(12);
        machine.input[0] = Some(stack("minecraft:emerald", 3));
        let before = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::MissingInputs));
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.villager, before.villager);
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        for slot in machine.output.iter_mut() {
            *slot = Some(stack("minecraft:stone", 64));
        }
        let before = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::FullOutputs));
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.output, before.output);
        assert_eq!(machine.villager, before.villager);
        // Free exactly one of the four slots. A failed trade must not spend
        // ingredients or merchant stock before the successful retry.
        machine.output[2] = None;
        let trade = machine.trade_once().unwrap();
        assert_eq!(trade.uses, 1);
        assert!(machine.input.iter().all(Option::is_none));
        assert_eq!(
            read_stack(machine.output[2].as_ref().unwrap())
                .unwrap()
                .count,
            3
        );
        for slot in [0, 1, 3] {
            assert_eq!(machine.output[slot], before.output[slot]);
        }
        let after = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::MissingInputs));
        assert_eq!(machine.villager, after.villager);
        assert_eq!(machine.output, after.output);
    }

    #[test]
    fn input_insertion_preserves_unrelated_bytes_and_rejects_corrupt_bank() {
        let mut machine = machine(12);
        machine.input[0] = Some(stack("minecraft:stone", 64));
        let original = machine.input[0].clone();
        assert_eq!(machine.insert_input(&stack("minecraft:emerald", 3), 64), 3);
        assert_eq!(machine.input[0], original);
        machine.input[2] = Some(vec![0xff]);
        let before = machine.input.clone();
        assert_eq!(machine.insert_input(&stack("minecraft:emerald", 1), 64), 0);
        assert_eq!(machine.input, before);
    }

    #[test]
    fn original_auto_trader_caps_demand_at_base_price_but_honors_discount() {
        let mut machine = machine(12);
        let mut root: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = root.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.get_mut(0)
        {
            recipe.insert("demand".into(), Value::Int(5));
            recipe.insert("priceMultiplier".into(), Value::Float(0.5));
            recipe.insert("specialPrice".into(), Value::Int(-3));
        }
        root.insert(
            "Gossips".into(),
            Value::List(vec![gossip([1, 2, 3, 4], "minor_positive", 6)]),
        );
        machine.villager = fastnbt::to_bytes(&root).unwrap();
        // Displayed cost = 4 + floor(4*5*0.5) - 3 = 11.
        // The original auto-trader caps the automatic cost at base 4.
        machine.input[0] = Some(stack("minecraft:emerald", 3));
        let before = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::MissingInputs));
        assert_eq!(machine.villager, before.villager);
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        assert_eq!(machine.trade_once().unwrap().uses, 1);
        assert_eq!(machine.input[0], None);
        assert_eq!(
            read_stack(machine.output[0].as_ref().unwrap())
                .unwrap()
                .count,
            3
        );
        let mut root: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = root.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.get_mut(0)
        {
            recipe.insert("demand".into(), Value::Int(0));
        }
        machine.villager = fastnbt::to_bytes(&root).unwrap();
        machine.input[0] = Some(stack("minecraft:emerald", 1));
        assert_eq!(machine.trade_once().unwrap().uses, 2);
    }

    #[test]
    fn normal_trader_charges_full_displayed_demand_without_partial_mutation() {
        let mut machine = machine(12);
        let mut root: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = root.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.get_mut(0)
        {
            recipe.insert("demand".into(), Value::Int(5));
            recipe.insert("priceMultiplier".into(), Value::Float(0.5));
            recipe.insert("specialPrice".into(), Value::Int(-3));
        }
        root.insert(
            "Gossips".into(),
            Value::List(vec![gossip([1, 2, 3, 4], "minor_positive", 6)]),
        );
        machine.villager = fastnbt::to_bytes(&root).unwrap();
        machine.input[0] = Some(stack("minecraft:emerald", 10));
        let before = machine.clone();
        assert_eq!(
            machine.trade_once_manual_with_limits(|_| Some(64)),
            Err(TradeError::MissingInputs)
        );
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.villager, before.villager);
        machine.input[0] = Some(stack("minecraft:emerald", 11));
        assert_eq!(
            machine
                .trade_once_manual_with_limits(|_| Some(64))
                .unwrap()
                .uses,
            1
        );
        assert!(machine.input.iter().all(Option::is_none));
        let data: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        assert_eq!(get_int(&data, "Xp", 0), 149);
    }

    #[test]
    fn universal_reputation_uses_vanilla_weights_and_excludes_negative_gossip() {
        let mut villager: Compound = fastnbt::from_bytes(&crate::capsule::tests::sample()).unwrap();
        villager.insert(
            "Gossips".into(),
            Value::List(vec![
                gossip([1, 2, 3, 4], "major_positive", 20),
                gossip([5, 6, 7, 8], "minor_positive", 25),
                gossip([9, 10, 11, 12], "trading", 2),
                gossip([13, 14, 15, 16], "major_negative", 100),
                gossip([17, 18, 19, 20], "minor_negative", 200),
            ]),
        );
        // Major positive weighs 5, minor positive and trading weigh 1;
        // negative gossip is excluded by EasyVillagerEntity.isPositive.
        assert_eq!(universal_reputation(&villager), 127);
        let uuid = |words: [i32; 4]| {
            let mut bytes = [0; 16];
            for (chunk, word) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(words) {
                chunk.copy_from_slice(&word.to_be_bytes());
            }
            bytes
        };
        assert_eq!(personal_reputation(&villager, uuid([1, 2, 3, 4])), 100);
        assert_eq!(personal_reputation(&villager, uuid([13, 14, 15, 16])), -500);
        assert_eq!(personal_reputation(&villager, uuid([0, 0, 0, 0])), 0);
    }

    #[test]
    fn source_universal_gossip_discount_replaces_stale_special_price() {
        let mut machine = machine(12);
        let mut villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        let Some(Value::Compound(offers)) = villager.get_mut("Offers") else {
            return;
        };
        let Some(Value::List(recipes)) = offers.get_mut("Recipes") else {
            return;
        };
        let Some(Value::Compound(recipe)) = recipes.first_mut() else {
            return;
        };
        recipe.insert("priceMultiplier".into(), Value::Float(0.02));
        // This is a stale prior player-specific special price. Source
        // recalculateOffers resets it and computes the universal discount.
        recipe.insert("specialPrice".into(), Value::Int(99));
        villager.insert(
            "Gossips".into(),
            Value::List(vec![
                gossip([1, 2, 3, 4], "major_positive", 20),
                gossip([5, 6, 7, 8], "minor_positive", 25),
            ]),
        );
        let recipes = get_recipes(&villager).unwrap();
        let reputation = universal_reputation(&villager);
        assert_eq!(reputation, 125);
        assert_eq!(
            get_offer_for(&recipes[0], true, reputation, None)
                .unwrap()
                .a
                .count,
            2
        );
        assert_eq!(
            get_offer_for(&recipes[0], false, reputation, None)
                .unwrap()
                .a
                .count,
            2
        );
        assert_eq!(
            get_offer_for(&recipes[0], true, 0, None).unwrap().a.count,
            4
        );
        assert_eq!(
            get_offer_for(&recipes[0], true, 0, Some(0))
                .unwrap()
                .a
                .count,
            3
        );
        assert_eq!(
            get_offer_for(&recipes[0], true, 0, Some(4))
                .unwrap()
                .a
                .count,
            2
        );
        assert_eq!(
            get_offer_for(&recipes[0], false, 0, Some(4))
                .unwrap()
                .a
                .count,
            4
        );
        machine.villager = fastnbt::to_bytes(&villager).unwrap();
    }

    #[test]
    fn manual_trade_adds_bounded_vanilla_trading_gossip_for_the_player() {
        let mut machine = machine(12);
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        let player = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16];
        machine
            .trade_once_manual_for_player_with_limits(|_| Some(64), player, None)
            .unwrap();
        let villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        assert_eq!(universal_reputation(&villager), 2);

        let target = uuid_words(player);
        let mut villager = villager;
        villager.insert(
            "Gossips".into(),
            Value::List(vec![gossip(target, "trading", 24)]),
        );
        assert!(add_trade_gossip(&mut villager, player));
        assert_eq!(universal_reputation(&villager), 25);
    }

    #[test]
    fn reroll_only_discards_offers_for_untraded_adult_merchants() {
        let trader = machine(12);
        let mut fields: Compound = fastnbt::from_bytes(&trader.villager).unwrap();
        fields.insert("Xp".into(), Value::Int(0));
        fields.insert("Age".into(), Value::Int(0));
        let saved = fastnbt::to_bytes(&fields).unwrap();
        let candidate = reroll_candidate(&saved).unwrap();
        let reset: Compound = fastnbt::from_bytes(&candidate).unwrap();
        assert!(!reset.contains_key("Offers"));
        fields.remove("Offers");
        assert_eq!(fields, reset);
        fields.insert("Xp".into(), Value::Int(1));
        assert!(reroll_candidate(&fastnbt::to_bytes(&fields).unwrap()).is_none());
        fields.insert("Xp".into(), Value::Int(0));
        fields.insert("Age".into(), Value::Int(-1));
        assert!(reroll_candidate(&fastnbt::to_bytes(&fields).unwrap()).is_none());
    }

    #[test]
    fn merchant_xp_advances_vanilla_career_level_but_never_invents_offers() {
        let mut trader = machine(12);
        let mut villager: Compound = fastnbt::from_bytes(&trader.villager).unwrap();
        villager.insert("Xp".into(), Value::Int(145));
        if let Some(Value::Compound(data)) = villager.get_mut("VillagerData") {
            data.insert("level".into(), Value::Int(3));
        }
        trader.villager = fastnbt::to_bytes(&villager).unwrap();
        trader.input[0] = Some(stack("minecraft:emerald", 4));
        trader.trade_once().unwrap();
        let villager: Compound = fastnbt::from_bytes(&trader.villager).unwrap();
        assert_eq!(get_int(&villager, "Xp", 0), 150);
        let Some(Value::Compound(data)) = villager.get("VillagerData") else {
            return;
        };
        assert_eq!(get_int(data, "level", 0), 4);
        assert_eq!(get_recipes(&villager).unwrap().len(), 1);

        let mut maximum = machine(12);
        let mut villager: Compound = fastnbt::from_bytes(&maximum.villager).unwrap();
        villager.insert("Xp".into(), Value::Int(249));
        if let Some(Value::Compound(data)) = villager.get_mut("VillagerData") {
            data.insert("level".into(), Value::Int(5));
        }
        maximum.villager = fastnbt::to_bytes(&villager).unwrap();
        maximum.input[0] = Some(stack("minecraft:emerald", 4));
        maximum.trade_once().unwrap();
        let villager: Compound = fastnbt::from_bytes(&maximum.villager).unwrap();
        let Some(Value::Compound(data)) = villager.get("VillagerData") else {
            return;
        };
        assert_eq!(get_int(data, "level", 0), 5);
    }

    #[test]
    fn refuses_corrupt_second_cost_instead_of_trading_for_free() {
        let mut machine = machine(12);
        let mut root: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = root.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.get_mut(0)
        {
            recipe.insert(
                "buyB".into(),
                Value::Compound(Compound::from([(
                    "id".into(),
                    Value::String("minecraft:diamond".into()),
                )])),
            );
        }
        machine.villager = fastnbt::to_bytes(&root).unwrap();
        machine.input[0] = Some(stack("minecraft:emerald", 64));
        let before = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::InvalidOffer));
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.villager, before.villager);
    }

    #[test]
    fn rejects_villager_capsules_as_merchant_commodities_and_output_stacks() {
        let mut machine = machine(12);
        let mut root: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = root.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.get_mut(0)
        {
            recipe.insert(
                "sell".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String(crate::capsule::ITEM.into())),
                    ("count".into(), Value::Int(1)),
                ])),
            );
        }
        machine.villager = fastnbt::to_bytes(&root).unwrap();
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        let before = machine.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::InvalidOffer));
        assert_eq!(machine.villager, before.villager);
        assert_eq!(machine.input, before.input);
        assert!(!valid_commodity_stack(&stack(crate::capsule::ITEM, 1)));
    }

    #[test]
    fn rejects_saved_stack_counts_above_their_component_maximum() {
        let mut fields: Compound =
            fastnbt::from_bytes(&stack("minecraft:diamond_sword", 2)).unwrap();
        fields.insert(
            "components".into(),
            Value::Compound(Compound::from([(
                "minecraft:max_stack_size".into(),
                Value::Int(1),
            )])),
        );
        let bytes = fastnbt::to_bytes(&fields).unwrap();
        assert!(!valid_commodity_stack(&bytes));
        fields.insert("count".into(), Value::Int(1));
        assert!(valid_commodity_stack(&fastnbt::to_bytes(&fields).unwrap()));
    }

    #[test]
    fn accepts_modded_ninety_nine_stacks_when_registry_confirms_the_limit() {
        let mut machine = machine(12);
        let mut villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = villager.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.first_mut()
        {
            recipe.insert(
                "buy".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String("modded:bulk_ingot".into())),
                    ("count".into(), Value::Int(99)),
                ])),
            );
            recipe.insert(
                "sell".into(),
                Value::Compound(Compound::from([
                    ("id".into(), Value::String("modded:bulk_block".into())),
                    ("count".into(), Value::Int(99)),
                ])),
            );
        }
        machine.villager = fastnbt::to_bytes(&villager).unwrap();
        machine.input[0] = Some(stack("modded:bulk_ingot", 99));
        machine
            .trade_once_with_limits(|_| Some(99))
            .expect("registry-confirmed 99-stack trade");
        assert_eq!(machine.input.iter().flatten().count(), 0);
        assert_eq!(
            read_stack(machine.output[0].as_ref().unwrap())
                .unwrap()
                .count,
            99
        );
    }

    #[test]
    fn obeys_actual_item_limit_and_partially_inserts_input_safely() {
        let mut machine = machine(10);
        machine.input[0] = Some(stack("minecraft:emerald", 63));
        assert_eq!(machine.insert_input(&stack("minecraft:emerald", 3), 64), 3);
        assert_eq!(
            read_stack(machine.input[0].as_ref().unwrap())
                .unwrap()
                .count,
            64
        );
        assert_eq!(
            read_stack(machine.input[1].as_ref().unwrap())
                .unwrap()
                .count,
            2
        );
        let before = machine.clone();
        // A nonstackable special item cannot be deposited as a stack of two.
        assert_eq!(
            machine.insert_input(&stack("minecraft:diamond_sword", 2), 1),
            0
        );
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.insert_input(&stack("minecraft:emerald", 1), 0), 0);
        assert_eq!(machine.input, before.input);
        assert_eq!(
            machine.trade_once_with_limits(|_| Some(1)),
            Err(TradeError::FullOutputs)
        );
        assert_eq!(machine.input, before.input);
        assert_eq!(machine.villager, before.villager);
    }

    #[test]
    fn full_input_bank_accepts_only_capacity_with_empty_native_component_patch() {
        let mut machine = machine(10);
        machine.input[0] = Some(stack("minecraft:emerald", 63));
        machine.input[1] = Some(stack("minecraft:diamond", 64));
        machine.input[2] = Some(stack("minecraft:iron_ingot", 64));
        machine.input[3] = Some(stack("minecraft:gold_ingot", 64));
        let before = machine.input.clone();
        let mut incoming = read_stack(&stack("minecraft:emerald", 2)).unwrap();
        incoming
            .fields
            .insert("components".into(), Value::Compound(Compound::new()));
        assert_eq!(
            machine.insert_input(&write_stack(&incoming).unwrap(), 64),
            1
        );
        assert_eq!(
            read_stack(machine.input[0].as_ref().unwrap())
                .unwrap()
                .count,
            64
        );
        assert_eq!(&machine.input[1..], &before[1..]);
        let full = machine.input.clone();
        assert_eq!(
            machine.insert_input(&write_stack(&incoming).unwrap(), 64),
            0
        );
        assert_eq!(machine.input, full);

        incoming.count = 1;
        machine.input[3] = None;
        assert_eq!(
            machine.insert_input(&write_stack(&incoming).unwrap(), 64),
            1
        );
        assert_eq!(
            read_stack(machine.input[3].as_ref().unwrap())
                .unwrap()
                .count,
            1
        );
    }

    #[test]
    fn input_extraction_leaves_all_other_slots_and_villager_intact() {
        let mut machine = machine(10);
        machine.input[0] = Some(stack("minecraft:emerald", 7));
        machine.input[2] = Some(stack("minecraft:diamond", 3));
        let saved = machine.villager.clone();
        // NBT named-root compounds are maps; serialization is permitted to
        // reorder their entries without changing any item component.
        let item = machine.pop_input().expect("emerald input");
        let expected = stack("minecraft:emerald", 7);
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&item),
            fastnbt::from_bytes::<Compound>(&expected)
        );
        let item = machine.pop_input().expect("diamond input");
        let expected = stack("minecraft:diamond", 3);
        assert_eq!(
            fastnbt::from_bytes::<Compound>(&item),
            fastnbt::from_bytes::<Compound>(&expected)
        );
        assert_eq!(machine.pop_input(), None);
        assert_eq!(machine.villager, saved);
    }

    #[test]
    fn workday_restock_refreshes_all_offers_without_touching_trade_history() {
        let mut machine = machine(1);
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        machine.trade_once().unwrap();
        let before_slots = machine.output.clone();
        assert_eq!(machine.trade_once(), Err(TradeError::OutOfStock));
        assert_eq!(machine.profession().as_deref(), Some("minecraft:librarian"));
        assert!(machine.restock());
        assert!(machine.restock());
        assert_eq!(machine.output, before_slots);
        assert_eq!(machine.profession().as_deref(), Some("minecraft:librarian"));
        let data: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        assert!(matches!(data.get("Offers"), Some(Value::Compound(_))));
        let Some(Value::Compound(offers)) = data.get("Offers") else {
            return;
        };
        assert!(matches!(offers.get("Recipes"), Some(Value::List(_))));
        let Some(Value::List(recipes)) = offers.get("Recipes") else {
            return;
        };
        assert!(matches!(recipes.first(), Some(Value::Compound(_))));
        let Some(Value::Compound(offer)) = recipes.first() else {
            return;
        };
        assert_eq!(get_int(offer, "uses", -1), 0);
        assert_eq!(get_int(offer, "demand", 0), 0);
        machine.input[0] = Some(stack("minecraft:emerald", 4));
        assert_eq!(machine.trade_once().unwrap().uses, 1);
        let data: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        assert_eq!(get_int(&data, "Xp", 0), 154);
    }

    #[test]
    fn restock_applies_vanilla_demand_formula_before_resetting_uses() {
        let mut machine = machine(12);
        let mut villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        if let Some(Value::Compound(offers)) = villager.get_mut("Offers")
            && let Some(Value::List(recipes)) = offers.get_mut("Recipes")
            && let Some(Value::Compound(recipe)) = recipes.first_mut()
        {
            recipe.insert("uses".into(), Value::Int(7));
            recipe.insert("demand".into(), Value::Int(0));
        }
        machine.villager = fastnbt::to_bytes(&villager).unwrap();
        assert!(machine.restock());
        let villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        let recipes = get_recipes(&villager).unwrap();
        let Value::Compound(offer) = &recipes[0] else {
            return;
        };
        assert_eq!(get_int(offer, "uses", -1), 0);
        assert_eq!(get_int(offer, "demand", 0), 2);

        // An unused offer cools toward its undiscounted base price.
        assert!(machine.restock());
        let villager: Compound = fastnbt::from_bytes(&machine.villager).unwrap();
        let recipes = get_recipes(&villager).unwrap();
        let Value::Compound(offer) = &recipes[0] else {
            return;
        };
        assert_eq!(get_int(offer, "demand", 0), -10);
    }
}
