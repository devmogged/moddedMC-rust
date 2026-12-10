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
