//! Native 26.3 saved-stack templates for the Create-family ProcessingOutput codec.
//! Chance, counts, fluid results, recipe admission and host registry validation remain with the port.
use fastnbt::Value as Nbt;
use serde_json::Value as Json;
use std::collections::HashMap;

pub mod banks;
pub mod enchantment_levels;

pub type ItemTemplate = HashMap<String, Nbt>;

/// A native stack has a positive explicit count; recipe ranges and registry limits
/// belong to the importing family and host respectively.
pub fn counted_stack(mut stack: ItemTemplate, count: i32) -> Option<ItemTemplate> {
    if count <= 0 {
        return None;
    }
    stack.insert("count".into(), Nbt::Int(count));
    Some(stack)
}

pub fn stack_bytes(stack: ItemTemplate, count: i32) -> Option<Vec<u8>> {
    fastnbt::to_bytes(&counted_stack(stack, count)?).ok()
}

fn stack_count(raw: &Json) -> Option<i32> {
    match raw.get("count") {
        Some(value) => i32::try_from(value.as_i64()?).ok(),
        None => Some(1),
    }
}

/// Flat modern processing result header, deliberately preserving f64. A port
/// consuming the Java float codec narrows only after this structural decode.
pub fn result_fields(raw: &Json) -> Option<(&str, i32, f64)> {
    let id = raw.get("id")?.as_str()?;
    let count = stack_count(raw)?;
    let chance = raw.get("chance").map_or(Some(1.0), Json::as_f64)?;
    Some((id, count, chance))
}

/// Legacy SimpleCooking result identity (bare item, id, or old item field).
pub fn legacy_cooking_stack(raw: &Json) -> Option<Vec<u8>> {
    let id = raw
        .as_str()
        .or_else(|| raw.get("id").or_else(|| raw.get("item"))?.as_str())?;
    stack_bytes(item_template(id, raw.get("components"))?, stack_count(raw)?)
}

/// Component predicate admission uses one canonical stack, independently of
/// the eventual recipe's output count or chance. The live host must decode it.
pub fn predicate_stack(
    raw: &Json,
    count_on_host: impl FnOnce(&[u8]) -> Option<u32>,
) -> Option<Vec<u8>> {
    let bytes = stack_bytes(
        item_template(raw.get("id")?.as_str()?, raw.get("components"))?,
        1,
    )?;
    (count_on_host(&bytes)? == 1).then_some(bytes)
}

/// Create ProcessingOutput rolls each nominal result unit before any batch multiplier.
pub fn roll_processing_count(count: i32, chance: f32, mut draw: impl FnMut() -> f32) -> i32 {
    if chance >= 1.0 {
        return count;
    }
    (0..count).filter(|_| draw() <= chance).count() as i32
}

/// Read/plan the one-item withdrawal exposed by a released machine handler.
/// Its owner still commits the selected bank and actual destination together.
pub struct MachineOutput(pub std::ops::Range<usize>);

/// Literal WorldlyContainer banks in registered horizontal facing order.
/// Down is output-only; the other faces select one admitted physical input.
pub struct WorldlyMachinePort {
    bottom: &'static [usize],
    clockwise: &'static [usize],
    counterclockwise: &'static [usize],
    ordinary: &'static [usize],
    recipe_slot: usize,
}

impl WorldlyMachinePort {
    pub const fn new(
        bottom: &'static [usize],
        clockwise: &'static [usize],
        counterclockwise: &'static [usize],
        ordinary: &'static [usize],
        recipe_slot: usize,
    ) -> Self {
        Self {
            bottom,
            clockwise,
            counterclockwise,
            ordinary,
            recipe_slot,
        }
    }

    pub fn slots(&self, facing: usize, face: u8) -> &'static [usize] {
        const HORIZONTAL: [u8; 4] = [2, 5, 3, 4];
        match face {
            _ if facing >= HORIZONTAL.len() => &[],
            0 => self.bottom,
            1..=5 if face == HORIZONTAL[(facing + 1) % 4] => self.clockwise,
            1..=5 if face == HORIZONTAL[(facing + 3) % 4] => self.counterclockwise,
            1..=5 => self.ordinary,
            _ => &[],
        }
    }

    pub fn input(&self, facing: usize, face: u8) -> Option<usize> {
        let &[slot] = self.slots(facing, face) else {
            return None;
        };
        (!self.bottom.contains(&slot)).then_some(slot)
    }

    pub fn requires_recipe(&self, slot: usize) -> bool {
        slot == self.recipe_slot
    }
}

pub trait MachineStack {
    fn fields(&self) -> Option<&ItemTemplate>;
    fn from_fields(fields: ItemTemplate) -> Self;
}
impl MachineStack for ItemTemplate {
    fn fields(&self) -> Option<&ItemTemplate> {
        Some(self)
    }
    fn from_fields(fields: ItemTemplate) -> Self {
        fields
    }
}
impl MachineStack for Nbt {
    fn fields(&self) -> Option<&ItemTemplate> {
        if let Nbt::Compound(f) = self {
            Some(f)
        } else {
            None
        }
    }
    fn from_fields(fields: ItemTemplate) -> Self {
        Nbt::Compound(fields)
    }
}

pub struct OutputProposal<T> {
    item: Vec<u8>,
    /// Probes never debit. A paid last item yields Some((index, None)).
    debit: Option<(usize, Option<T>)>,
}

impl<T> OutputProposal<T> {
    /// Leave inspection side-effect free. Expose a paid unit only after the
    /// owner accepts its exact bank replacement and any coupled destination.
    pub fn finish(self, commit: impl FnOnce(usize, Option<T>) -> Option<()>) -> Option<Vec<u8>> {
        if let Some((index, remainder)) = self.debit {
            commit(index, remainder)?;
        }
        Some(self.item)
    }
}

impl MachineOutput {
    /// Includes refused input indices of a CombinedInvWrapper; this keeps
    /// the original logical numbering while refusing holes on extraction.
    pub fn advertised(&self) -> u32 {
        u32::try_from(self.0.end).unwrap_or(0)
    }

    pub fn quote<T: MachineStack>(
        &self,
        slot: u32,
        bank: &[Option<T>],
        expected: Option<&[u8]>,
    ) -> Option<OutputProposal<T>> {
        let slot = usize::try_from(slot).ok()?;
        if !self.0.contains(&slot) || self.0.len() != bank.len() {
            return None;
        }
        let index = slot - self.0.start;
        let saved = bank[index].as_ref()?.fields()?;
        let quantity = |s: &ItemTemplate| match s.get("count") {
            None => Some(1), // native ItemStack codec default
            Some(Nbt::Int(n)) => Some(*n),
            Some(Nbt::Short(n)) => Some(i32::from(*n)),
            Some(Nbt::Byte(n)) => Some(i32::from(*n)),
            _ => None,
        };
        let n = quantity(saved)?;
        if n <= 0
            || !matches!(saved.get("id"), Some(Nbt::String(id)) if !id.is_empty() && id!="minecraft:air")
        {
            return None;
        }
        let unit = |mut stack: ItemTemplate| -> Option<ItemTemplate> {
            // A released recipe may omit the empty patch. Preserve every
            // other field, including nonempty, removal and explicit defaults.
            stack.insert("count".into(), Nbt::Int(1));
            if !matches!(
                stack
                    .entry("components".into())
                    .or_insert_with(|| Nbt::Compound(ItemTemplate::new())),
                Nbt::Compound(_)
            ) {
                return None;
            }
            Some(stack)
        };
        let moved = unit(saved.clone())?;
        let debit = if let Some(expected) = expected {
            let wanted: ItemTemplate = fastnbt::from_bytes(expected).ok()?;
            if quantity(&wanted)? != 1 || unit(wanted)? != moved {
                return None;
            }
            Some((
                index,
                (n > 1).then(|| {
                    let mut left = saved.clone();
                    left.insert("count".into(), Nbt::Int(n - 1));
                    T::from_fields(left)
                }),
            ))
        } else {
            None
        };
        Some(OutputProposal {
            item: fastnbt::to_bytes(&moved).ok()?,
            debit,
        })
    }
}

/// Exact ordering and completion policy of the caller's existing item bank.
/// It is not a recipe matcher, payment or transaction admission.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BankFillPolicy {
    /// Visit all matching occupied slots, even when no units remain. Empty
    /// slots require both a positive remainder and a positive limit.
    CompleteScanPositiveLimit,
    /// Visit all matching occupied slots; the recipe supplies the limit.
    /// Empty slots stop on a nonpositive remainder.
    CompleteScan,
    /// Return as soon as a matching or an empty slot reduces the remainder
    /// to zero. The caller retains its positive-count/limit admission.
    StopAtZero,
}

pub struct BankFillResult {
    pub remaining: i32,
    /// StopAtZero reports the original loop's observed completion, rather
    /// than manufacturing success when no eligible slot was visited.
    pub completed: bool,
}

/// The shared two-pass bank fill: matching occupied slots before empty slots.
/// The owner supplies its original identity, count and rewrite policy and its
/// already admitted capacity. This mutates only the supplied candidate bank;
/// the owner still decides simulation, payment, overflow and durable commit.
pub fn fill_ordered_bank<T: Clone>(
    bank: &mut [Option<T>],
    incoming: &T,
    limit: i32,
    count: impl Fn(&T) -> i32,
    same_item: impl Fn(&T, &T) -> bool,
    set_count: impl Fn(&mut T, i32),
    policy: BankFillPolicy,
) -> BankFillResult {
    let mut remaining = count(incoming);
    let stop_at_zero = policy == BankFillPolicy::StopAtZero;
    for slot in bank.iter_mut().flatten() {
        if same_item(slot, incoming) {
            let held = count(slot);
            let moved = remaining.min((limit - held).max(0));
            set_count(slot, held + moved);
            remaining -= moved;
            if stop_at_zero && remaining == 0 {
                return BankFillResult {
                    remaining,
                    completed: true,
                };
            }
        }
    }
    for slot in bank.iter_mut().filter(|slot| slot.is_none()) {
        let stop = match policy {
            BankFillPolicy::CompleteScanPositiveLimit => remaining <= 0 || limit <= 0,
            BankFillPolicy::CompleteScan => remaining <= 0,
            BankFillPolicy::StopAtZero => false,
        };
        if stop {
            break;
        }
        let moved = remaining.min(limit);
        let mut item = incoming.clone();
        set_count(&mut item, moved);
        *slot = Some(item);
        remaining -= moved;
        if stop_at_zero && remaining == 0 {
            return BankFillResult {
                remaining,
                completed: true,
            };
        }
    }
    BankFillResult {
        remaining,
        completed: !stop_at_zero && remaining == 0,
    }
}

/// The existing raw Value count rewrite used by the two Create-family banks.
/// A non-compound remains unchanged; no identity, range, or payment is inferred.
pub fn set_compound_count(item: &mut Nbt, count: i32) {
    if let Nbt::Compound(fields) = item {
        fields.insert("count".into(), Nbt::Int(count));
    }
}

#[cfg(test)]
mod ordered_bank_tests {
    use super::*;

    fn count(item: &Nbt) -> i32 {
        let Nbt::Compound(fields) = item else {
            return 0;
        };
        match fields.get("count") {
            Some(Nbt::Int(n)) => *n,
            Some(Nbt::Byte(n)) => i32::from(*n),
            Some(Nbt::Short(n)) => i32::from(*n),
            None => 1,
            _ => 0,
        }
    }

    fn with_count(item: &Nbt, count: i32) -> Nbt {
        let mut item = item.clone();
        if let Nbt::Compound(fields) = &mut item {
            fields.insert("count".into(), Nbt::Int(count));
        }
        item
    }

    fn create_before(bank: &mut [Option<Nbt>], product: &Nbt, capacity: i32) -> i32 {
        let mut remaining = count(product);
        for slot in bank.iter_mut().flatten() {
            if with_count(slot, 1) == with_count(product, 1) {
                let held = count(slot);
                let moved = remaining.min((capacity - held).max(0));
                remaining -= moved;
                *slot = with_count(slot, held + moved);
            }
        }
        for slot in bank.iter_mut().filter(|slot| slot.is_none()) {
            if remaining <= 0 || capacity <= 0 {
                break;
            }
            let moved = capacity.min(remaining);
            *slot = Some(with_count(product, moved));
            remaining -= moved;
        }
        remaining
    }

    fn id(item: &Nbt) -> Option<&str> {
        let Nbt::Compound(fields) = item else {
            return None;
        };
        let Nbt::String(id) = fields.get("id")? else {
            return None;
        };
        Some(id)
    }

    fn components(item: &Nbt) -> Option<&Nbt> {
        let Nbt::Compound(fields) = item else {
            return None;
        };
        fields
            .get("components")
            .filter(|value| !matches!(value, Nbt::Compound(map) if map.is_empty()))
    }

    fn rolling_identity(a: &Nbt, b: &Nbt) -> bool {
        id(a) == id(b) && components(a) == components(b)
    }

    fn rolling_before(bank: &mut [Option<Nbt>], item: &Nbt, limit: i32) -> i32 {
        let mut rest = count(item);
        for stack in bank.iter_mut().flatten() {
            if rolling_identity(stack, item) {
                let amount = rest.min((limit - count(stack)).max(0));
                *stack = with_count(stack, count(stack) + amount);
                rest -= amount;
            }
        }
        for slot in bank.iter_mut().filter(|slot| slot.is_none()) {
            if rest <= 0 {
                break;
            }
            let amount = rest.min(limit);
            *slot = Some(with_count(item, amount));
            rest -= amount;
        }
        rest
    }

    fn stack(count: Nbt, mark: Option<i32>, unknown: i32) -> Nbt {
        let mut fields = ItemTemplate::from([
            ("id".into(), Nbt::String("minecraft:iron_ingot".into())),
            ("count".into(), count),
            ("other_saved_field".into(), Nbt::Int(unknown)),
        ]);
        if let Some(mark) = mark {
            fields.insert(
                "components".into(),
                Nbt::Compound(ItemTemplate::from([(
                    "minecraft:custom_data".into(),
                    Nbt::Compound(ItemTemplate::from([("mark".into(), Nbt::Int(mark))])),
                )])),
            );
        }
        Nbt::Compound(fields)
    }

    #[test]
    fn ordered_machine_banks_keep_original_identity_remainders_and_zero_rewrites() {
        let options = [
            None,
            Some(stack(Nbt::Byte(3), Some(7), 1)),
            Some(stack(Nbt::Short(4), Some(7), 1)),
            Some(stack(Nbt::Int(1), Some(7), 2)),
            Some(stack(Nbt::Int(1), Some(8), 1)),
            Some(stack(Nbt::Int(1), None, 1)),
        ];
        for i in &options {
            for j in &options {
                for k in &options {
                    let bank = [i.clone(), j.clone(), k.clone()];
                    for units in [0, 1, 4, 9] {
                        let incoming = stack(Nbt::Int(units), Some(7), 1);
                        for limit in [-1, 0, 4] {
                            let mut old_create = bank.clone();
                            let mut new_create = bank.clone();
                            let left = create_before(&mut old_create, &incoming, limit);
                            let actual = fill_ordered_bank(
                                &mut new_create,
                                &incoming,
                                limit,
                                count,
                                |a, b| with_count(a, 1) == with_count(b, 1),
                                set_compound_count,
                                BankFillPolicy::CompleteScanPositiveLimit,
                            );
                            assert_eq!((actual.remaining, new_create), (left, old_create));
                            let mut old_rolling = bank.clone();
                            let mut new_rolling = bank.clone();
                            let left = rolling_before(&mut old_rolling, &incoming, limit);
                            let actual = fill_ordered_bank(
                                &mut new_rolling,
                                &incoming,
                                limit,
                                count,
                                rolling_identity,
                                set_compound_count,
                                BankFillPolicy::CompleteScan,
                            );
                            assert_eq!((actual.remaining, new_rolling), (left, old_rolling));
                        }
                    }
                }
            }
        }
        let mut bank = [
            Some(stack(Nbt::Int(3), Some(7), 1)),
            Some(stack(Nbt::Short(4), Some(7), 1)),
        ];
        let incoming = stack(Nbt::Int(1), Some(7), 1);
        let actual = fill_ordered_bank(
            &mut bank,
            &incoming,
            4,
            count,
            |a, b| with_count(a, 1) == with_count(b, 1),
            set_compound_count,
            BankFillPolicy::CompleteScanPositiveLimit,
        );
        assert_eq!(actual.remaining, 0);
        // The former millstone loop still rewrites the later matched zero move.
        assert_eq!(bank[1], Some(stack(Nbt::Int(4), Some(7), 1)));
    }

    #[derive(Clone, Debug, PartialEq)]
    struct TradeStack {
        fields: Nbt,
        count: i32,
    }

    fn trade_identity(a: &TradeStack, b: &TradeStack) -> bool {
        rolling_identity(&a.fields, &b.fields)
    }

    fn trader_before(bank: &mut [Option<TradeStack>], incoming: &TradeStack, limit: i32) -> bool {
        let mut left = incoming.count;
        for slot in bank.iter_mut().flatten() {
            if trade_identity(slot, incoming) {
                let fitted = (limit - slot.count).max(0).min(left);
                slot.count += fitted;
                left -= fitted;
                if left == 0 {
                    return true;
                }
            }
        }
        for slot in bank.iter_mut().filter(|slot| slot.is_none()) {
            let fitted = left.min(limit);
            *slot = Some(TradeStack {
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

    #[test]
    fn ordered_trade_bank_stops_at_the_same_slot_and_does_not_invent_completion() {
        let item = |count, mark, unknown| TradeStack {
            fields: stack(Nbt::Int(count), Some(mark), unknown),
            count,
        };
        let options = [
            None,
            Some(item(3, 7, 1)),
            Some(item(4, 7, 2)),
            Some(item(1, 8, 1)),
        ];
        for first in &options {
            for second in &options {
                for third in &options {
                    let bank = [first.clone(), second.clone(), third.clone()];
                    for count in [0, 1, 4, 9] {
                        let incoming = item(count, 7, 1);
                        for limit in [-1, 0, 4] {
                            let mut old = bank.clone();
                            let mut new = bank.clone();
                            let complete = trader_before(&mut old, &incoming, limit);
                            let actual = fill_ordered_bank(
                                &mut new,
                                &incoming,
                                limit,
                                |stack| stack.count,
                                trade_identity,
                                |stack, n| stack.count = n,
                                BankFillPolicy::StopAtZero,
                            );
                            assert_eq!((actual.completed, new), (complete, old));
                        }
                    }
                }
            }
        }
    }
}

fn identifier(raw: &str) -> Option<String> {
    let (ns, path) = raw.split_once(':').unwrap_or(("minecraft", raw));
    let allowed = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    if ns.is_empty()
        || path.is_empty()
        || !ns.bytes().all(allowed)
        || !path.bytes().all(|b| allowed(b) || b == b'/')
    {
        return None;
    }
    Some(format!("{ns}:{path}"))
}

/// Convert JSON data, not a textual SNBT literal. Never truncate an integer into a float.
pub fn json_to_nbt(value: &Json) -> Option<Nbt> {
    Some(match value {
        Json::Null => return None,
        Json::Bool(value) => Nbt::Byte(i8::from(*value)),
        Json::Number(value) if value.is_f64() => Nbt::Double(value.as_f64()?),
        Json::Number(value) => {
            let n = value.as_i64()?;
            i32::try_from(n).map_or(Nbt::Long(n), Nbt::Int)
        }
        Json::String(value) => Nbt::String(value.clone()),
        Json::Array(values) => Nbt::List(values.iter().map(json_to_nbt).collect::<Option<_>>()?),
        Json::Object(values) => Nbt::Compound(
            values
                .iter()
                .map(|(k, v)| Some((k.clone(), json_to_nbt(v)?)))
                .collect::<Option<_>>()?,
        ),
    })
}

/// Keep complete result data. The host must still validate the result against its item and component registries.
pub fn item_template(id: &str, patch: Option<&Json>) -> Option<ItemTemplate> {
    let id = identifier(id)?;
    if id == "minecraft:air" {
        return None;
    }
    let mut stack = HashMap::from([("id".into(), Nbt::String(id))]);
    if let Some(patch) = patch {
        stack.insert("components".into(), Nbt::Compound(component_patch(patch)?));
    }
    Some(stack)
}

fn component_patch(patch: &Json) -> Option<HashMap<String, Nbt>> {
    // 1.21.1 can encode 0..255, but the stock 26.3 ItemEnchantments codec only
    // accepts 1..255. Reject a zero-bearing recipe rather than dropping that entry.
    let mut parts = HashMap::new();
    let mut hidden = Vec::new();
    for (raw, value) in patch.as_object()? {
        let remove = raw.starts_with('!');
        let id = identifier(raw.strip_prefix('!').unwrap_or(raw))?;
        let (key, opposite) = if remove {
            (format!("!{id}"), id.clone())
        } else {
            (id.clone(), format!("!{id}"))
        };
        if parts.contains_key(&key) || parts.contains_key(&opposite) {
            return None;
        }
        let data = if remove {
            if !value.as_object()?.is_empty() {
                return None;
            }
            Nbt::Compound(HashMap::new())
        } else if matches!(
            id.as_str(),
            "minecraft:enchantments" | "minecraft:stored_enchantments"
        ) {
            let obj = value.as_object()?;
            let levels = if let Some(levels) = obj.get("levels") {
                if obj.keys().any(|k| k != "levels" && k != "show_in_tooltip") {
                    return None;
                }
                if let Some(show) = obj.get("show_in_tooltip")
                    && !show.as_bool()?
                {
                    hidden.push(id.clone());
                }
                levels.as_object()?
            } else {
                obj
            };
            let mut out = HashMap::new();
            for (ench, level) in levels {
                let n = i32::try_from(level.as_i64()?).ok()?;
                if !(1..=enchantment_levels::MAX_NATIVE_LEVEL).contains(&n)
                    || out.insert(identifier(ench)?, Nbt::Int(n)).is_some()
                {
                    return None;
                }
            }
            Nbt::Compound(out)
        } else {
            json_to_nbt(value)?
        };
        parts.insert(key, data);
    }
    if !hidden.is_empty() {
        if parts.contains_key("!minecraft:tooltip_display") {
            return None;
        }
        let tip = parts
            .entry("minecraft:tooltip_display".to_owned())
            .or_insert_with(|| Nbt::Compound(HashMap::new()));
        let Nbt::Compound(fields) = tip else {
            return None;
        };
        if fields
            .keys()
            .any(|k| k != "hide_tooltip" && k != "hidden_components")
            || fields
                .get("hide_tooltip")
                .is_some_and(|v| !matches!(v, Nbt::Byte(0 | 1)))
        {
            return None;
        }
        let Nbt::List(list) = fields
            .entry("hidden_components".to_owned())
            .or_insert_with(|| Nbt::List(Vec::new()))
        else {
            return None;
        };
        if !list
            .iter()
            .all(|v| matches!(v,Nbt::String(s) if identifier(s).as_deref()==Some(s.as_str())))
        {
            return None;
        }
        hidden.sort_unstable();
        for id in hidden {
            let value = Nbt::String(id);
            if !list.contains(&value) {
                list.push(value)
            }
        }
    }
    Some(parts)
}

/// Project one release component predicate onto its saved 26.3 value. A 1.21.1
/// enchantment also has a per-component visibility flag; other hidden components and
/// the whole-item tooltip switch must not affect a non-strict enchantment predicate.
pub fn predicate_component(key: &str, value: &Json) -> Option<(String, Nbt, Option<bool>)> {
    let key = identifier(key)?;
    let visibility = if matches!(
        key.as_str(),
        "minecraft:enchantments" | "minecraft:stored_enchantments"
    ) && value.get("levels").is_some()
    {
        Some(
            !value
                .get("show_in_tooltip")
                .map_or(Some(true), Json::as_bool)?,
        )
    } else {
        None
    };
    let raw = Json::Object(serde_json::Map::from_iter([(key.clone(), value.clone())]));
    let target = component_patch(&raw)?.remove(&key)?;
    Some((key, target, visibility))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn release_counts_and_chances_stay_outside_one_item_predicate_encoding() {
        let raw = json!({"id":"quartz", "count":2, "chance":0.50000001,
            "components":{"custom_data":{"Mark":7}}});
        assert_eq!(result_fields(&raw), Some(("quartz", 2, 0.50000001)));
        assert!(result_fields(&json!({"id":"quartz","count":1.0})).is_none());
        assert!(result_fields(&json!({"id":"quartz","chance":null})).is_none());
        assert!(legacy_cooking_stack(&json!({"item":"quartz","count":0})).is_none());
        let legacy = json!({"item":"quartz","count":2,"components":{"custom_data":{"Mark":7}}});
        let result = legacy_cooking_stack(&legacy).unwrap();
        let saved = fastnbt::from_bytes::<Nbt>(&result).unwrap();
        assert_eq!(
            saved,
            fastnbt::nbt!({
                "id":"minecraft:quartz", "count":2i32, "components":{"minecraft:custom_data":{"Mark":7i32}}
            })
        );
        let decode_count = |bytes: &[u8]| {
            let stack: ItemTemplate = fastnbt::from_bytes(bytes).ok()?;
            let Nbt::Int(count) = stack.get("count")? else {
                return None;
            };
            u32::try_from(*count).ok()
        };
        let one = predicate_stack(&raw, decode_count).unwrap();
        assert_eq!(decode_count(&one), Some(1));
        assert!(predicate_stack(&raw, |_| None).is_none());
        assert!(predicate_stack(&raw, |_| Some(2)).is_none());
    }

    #[test]
    fn machine_bank_never_exposes_input_or_debits_a_probe_or_wrong_component() {
        let port = MachineOutput(1..3);
        let held = fastnbt::nbt!({"id":"minecraft:clay_ball","count":8i32});
        let other = fastnbt::nbt!({"id":"minecraft:clay_ball","count":2i32,
            "components":{"minecraft:custom_data":{"lot":4i32}}});
        let src = [Some(held.clone()), Some(other.clone())];
        let bare_one = fastnbt::nbt!({"id":"minecraft:clay_ball","count":1i32});
        let expected = fastnbt::to_bytes(&bare_one).unwrap();
        assert_eq!(port.advertised(), 3);
        assert!(port.quote(0, &src, None).is_none());
        assert!(port.quote(3, &src, None).is_none());
        assert!(port.quote(1, &src, None).unwrap().debit.is_none());
        assert!(port.quote(2, &src, Some(&expected)).is_none());
        assert!(
            port.quote(1, &src, Some(&fastnbt::to_bytes(&held).unwrap()))
                .is_none()
        );
        let paid = port.quote(1, &src, Some(&expected)).unwrap();
        assert_eq!(
            paid.debit,
            Some((
                0,
                Some(fastnbt::nbt!({"id":"minecraft:clay_ball","count":7i32}))
            ))
        );
        let probe = port.quote(2, &src, None).unwrap();
        let paid = port.quote(2, &src, Some(&probe.item)).unwrap();
        assert_eq!(
            paid.debit,
            Some((1, Some(fastnbt::from_bytes(&probe.item).unwrap())))
        );
        assert_eq!(src, [Some(held), Some(other)]);
    }

    #[test]
    fn sided_port_routes_slots_and_only_returns_a_paid_stack_after_owner_commit() {
        let port = WorldlyMachinePort::new(&[3, 4], &[2], &[1], &[0], 0);
        let (north, south, east, west) = (2, 3, 5, 4);
        assert_eq!(port.slots(0, east), &[2]);
        assert_eq!(port.slots(0, west), &[1]);
        assert_eq!(port.slots(1, north), &[1]);
        assert_eq!(port.slots(2, east), &[1]);
        assert_eq!(port.slots(3, south), &[1]);
        assert_eq!(port.slots(0, 0), &[3, 4]);
        assert!(port.slots(0, 6).is_empty());
        assert!(port.slots(4, 0).is_empty());
        assert_eq!(port.input(0, east), Some(2));
        assert!(port.input(0, 0).is_none());
        assert!(port.requires_recipe(0));

        let stack = fastnbt::nbt!({"id":"minecraft:clay_ball","count":2i32,
            "components":{"minecraft:custom_data":{"lot":4i32}}});
        let mut bank = [None, None, None, Some(stack.clone()), None];
        let output = MachineOutput(0..bank.len());
        let probe = output
            .quote(3, &bank, None)
            .unwrap()
            .finish(|_, _| panic!("probe paid"))
            .unwrap();
        assert!(
            output
                .quote(3, &bank, Some(&probe))
                .unwrap()
                .finish(|_, _| None)
                .is_none()
        );
        assert_eq!(bank[3], Some(stack));
        assert_eq!(
            output
                .quote(3, &bank, Some(&probe))
                .unwrap()
                .finish(|index, rest| {
                    assert_eq!(index, 3);
                    bank[index] = rest;
                    Some(())
                }),
            Some(probe)
        );
    }

    #[test]
    fn saved_machine_banks_retain_order_indices_and_exact_components() {
        use crate::banks::SavedItemBank;
        let marked = fastnbt::nbt!({"id":"minecraft:clay_ball","count":8i32,
            "components":{"minecraft:custom_data":{"lot":4i32}}});
        let items = [Some(marked.clone()), None, Some(marked.clone())];
        let identity = |fields| Some(Nbt::Compound(fields));
        let mut values = ItemTemplate::new();
        for profile in [
            SavedItemBank::handler("OutputInventory"),
            SavedItemBank::vanilla_slots("Items"),
            SavedItemBank::ordered("contents"),
        ] {
            assert!(profile.store(&mut values, &items));
            assert_eq!(profile.read::<_, 3>(&values, identity), Some(items.clone()));
        }
        let Nbt::List(rows) = values.get("Items").unwrap() else {
            panic!()
        };
        assert!(matches!(&rows[1], Nbt::Compound(row) if row.get("Slot") == Some(&Nbt::Byte(2))));
        let Nbt::Compound(data) = values.get("OutputInventory").unwrap() else {
            panic!()
        };
        assert!(matches!(data.get("Size"), Some(Nbt::Int(3))));
        let Nbt::List(rows) = values.get("contents").unwrap() else {
            panic!()
        };
        assert!(matches!(&rows[1], Nbt::Compound(row) if row.is_empty()));
        values.insert("contents".into(), Nbt::List(vec![Nbt::Byte(1)]));
        assert!(
            SavedItemBank::ordered("contents")
                .read::<_, 3>(&values, identity)
                .is_none()
        );
    }

    #[test]
    fn input_enchantments_project_their_own_visibility_but_flat_target_components_do_not() {
        let (key, saved, hidden) =
            predicate_component("enchantments", &json!({"levels":{"unbreaking":1}})).unwrap();
        assert_eq!(key, "minecraft:enchantments");
        assert_eq!(saved, fastnbt::nbt!({"minecraft:unbreaking":1i32}));
        assert_eq!(hidden, Some(false));
        let (_, _, hidden) = predicate_component(
            "stored_enchantments",
            &json!({"levels":{"mending":1},"show_in_tooltip":false}),
        )
        .unwrap();
        assert_eq!(hidden, Some(true));
        assert_eq!(
            predicate_component("minecraft:enchantments", &json!({"minecraft:unbreaking":1}),)
                .unwrap()
                .2,
            None
        );
    }

    #[test]
    fn missing_empty_removed_and_false_remain_distinct() {
        let raw = json!({"!minecraft:rarity":{}, "enchantment_glint_override":false,
            "custom_data":{"id":17, "n":3147483648_i64, "enabled":false, "ratio":0.25}});
        let none = item_template("quartz", None).unwrap();
        assert_eq!(
            none.get("id"),
            Some(&Nbt::String("minecraft:quartz".into()))
        );
        assert!(!none.contains_key("components"));
        assert_eq!(
            item_template("quartz", Some(&json!({}))).unwrap()["components"],
            fastnbt::nbt!({})
        );
        let actual = item_template("quartz", Some(&raw)).unwrap();
        assert_eq!(
            actual["components"],
            fastnbt::nbt!({
                "!minecraft:rarity":{}, "minecraft:enchantment_glint_override":0i8,
                "minecraft:custom_data":{"id":17i32,"n":3147483648_i64,"enabled":0i8,"ratio":0.25f64}
            })
        );
    }

    #[test]
    fn enchantments_preserve_legacy_visibility_and_other_components() {
        let raw = json!({"stored_enchantments":{"levels":{"channeling":1},"show_in_tooltip":false},
            "minecraft:enchantments":{"levels":{"minecraft:unbreaking":2},"show_in_tooltip":false},
            "minecraft:tooltip_display":{"hide_tooltip":true,"hidden_components":["minecraft:attribute_modifiers","minecraft:enchantments"]}});
        let patch = item_template("minecraft:enchanted_book", Some(&raw)).unwrap();
        assert_eq!(
            patch["components"],
            fastnbt::nbt!({
                "minecraft:stored_enchantments":{"minecraft:channeling":1i32},
                "minecraft:enchantments":{"minecraft:unbreaking":2i32},
                "minecraft:tooltip_display":{"hide_tooltip":1i8,"hidden_components":["minecraft:attribute_modifiers","minecraft:enchantments","minecraft:stored_enchantments"]}
            })
        );
        assert!(
            item_template("paper", Some(&json!({"enchantments":{"unbreaking":-1}})),).is_none()
        );
        assert!(item_template("paper", Some(&json!({"enchantments":{"unbreaking":0}}))).is_none());
        assert!(
            predicate_component(
                "stored_enchantments",
                &json!({"levels":{"mending":1,"efficiency":0}})
            )
            .is_none()
        );
        assert!(
            predicate_component("enchantments", &json!({"levels":{"unbreaking":255}})).is_some()
        );
    }

    #[test]
    fn malformed_or_conflicting_patches_refuse_the_entire_output() {
        for bad in [
            json!(null),
            json!([]),
            json!({"x":null}),
            json!({"!custom_data":{"bad":1}}),
            json!({"!custom_data":{},"minecraft:custom_data":{}}),
            json!({"minecraft:custom_data":{},"custom_data":{}}),
            json!({"enchantments":{"levels":{"unbreaking":256}}}),
            json!({"enchantments":{"levels":{"unbreaking":1,"minecraft:unbreaking":1}}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":0}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":false},"!tooltip_display":{}}),
            json!({"enchantments":{"levels":{},"show_in_tooltip":false},"tooltip_display":{"unknown":1}}),
        ] {
            assert!(item_template("paper", Some(&bad)).is_none(), "{bad}");
        }
        for bad in ["", "minecraft:", "bad id", "foo:bar:baz", "minecraft:air"] {
            assert!(item_template(bad, None).is_none());
        }
    }
}
