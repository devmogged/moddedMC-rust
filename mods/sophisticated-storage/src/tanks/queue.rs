//! Persist the real two input lanes and two take-only result slots on the column root.
use super::{columns::Column, *};

pub(super) const KEY: &str = "tankContainerQueue";
pub(super) const SLOTS: std::ops::Range<usize> = 12..16;
pub(super) type Queue = [Option<Compound>; 4];

/// The live reservoir view shared by menu admission, queued and cursor pays.
/// A fluid ID alone is not enough to match a component-bearing resource.
#[derive(Clone, Copy)]
pub(super) struct Contents<'a> {
    fluid: &'a str,
    components: Option<&'a Compound>,
    amount: u32,
    capacity: u32,
    // The released vanilla name-only water bucket swap is enabled for the
    // existing single Tank and exact ordinary unlinked two-cell column only.
    named_water: bool,
}

impl<'a> Contents<'a> {
    pub(super) fn column(column: &'a Column) -> Option<Self> {
        let (fluid, amount, capacity) = column.total()?;
        Some(Self {
            fluid,
            components: column.components(),
            amount,
            capacity,
            named_water: (column.len() == 1 && column.fully_loaded())
                || column.ordinary_named_water_pair(),
        })
    }

    pub(super) fn bank(tank: &'a Tank) -> Self {
        Self {
            fluid: &tank.fluid,
            components: Some(&tank.components),
            amount: tank.amount,
            capacity: tank.capacity(1),
            named_water: false,
        }
    }

    fn plain(self) -> bool {
        self.components.is_none_or(Compound::is_empty)
    }

    fn matches(self, fluid: &item_fluid::Fluid) -> bool {
        component_image(fluid).is_some_and(|patch| {
            self.amount == 0
                || (self.fluid == fluid.id
                    && self
                        .components
                        .map_or_else(|| patch.is_empty(), |saved| saved == &patch))
        })
    }

    pub(super) fn item_fluid(self) -> Option<item_fluid::Fluid> {
        let components = match self.components.filter(|patch| !patch.is_empty()) {
            Some(patch) => fastnbt::to_bytes(patch).ok()?,
            None => Vec::new(),
        };
        Some(item_fluid::Fluid {
            id: self.fluid.to_owned(),
            components,
        })
    }
}

pub(super) fn component_image(fluid: &item_fluid::Fluid) -> Option<Compound> {
    if fluid.components.is_empty() {
        Some(Compound::new())
    } else {
        fastnbt::from_bytes(&fluid.components).ok()
    }
}

pub(super) fn read(data: &Compound) -> Option<Queue> {
    let mut slots = [const { None }; 4];
    let Some(saved) = data.get(KEY) else {
        return Some(slots);
    };
    let Value::List(items) = saved else {
        return None;
    };
    for item in items {
        let Value::Compound(row) = item else {
            return None;
        };
        let Some(Value::Byte(index)) = row.get("slot") else {
            return None;
        };
        let Some(Value::Compound(stack)) = row.get("item") else {
            return None;
        };
        let slot = slots.get_mut(usize::try_from(*index).ok()?)?;
        if slot.is_some()
            || row.len() != 2
            || filters::item_id(stack).is_none()
            || count(stack).is_none()
        {
            return None;
        }
        *slot = Some(stack.clone());
    }
    Some(slots)
}

pub(super) fn write(data: &mut Compound, queue: Queue) {
    let items: Vec<_> = queue
        .into_iter()
        .enumerate()
        .filter_map(|(slot, item)| {
            Some(Value::Compound(Compound::from([
                ("slot".into(), Value::Byte(i8::try_from(slot).ok()?)),
                ("item".into(), Value::Compound(item?)),
            ])))
        })
        .collect();
    if items.is_empty() {
        data.remove(KEY);
    } else {
        data.insert(KEY.into(), Value::List(items));
    }
}

fn count(item: &Compound) -> Option<i32> {
    match item.get("count") {
        Some(&Value::Int(n)) if n > 0 => Some(n),
        _ => None,
    }
}

fn counted(mut item: Compound, n: i32) -> Compound {
    item.insert("count".into(), Value::Int(n));
    item
}

fn same(a: &Compound, b: &Compound) -> bool {
    a.iter()
        .filter(|(key, _)| key.as_str() != "count")
        .eq(b.iter().filter(|(key, _)| key.as_str() != "count"))
        || counted(a.clone(), 1) == counted(b.clone(), 1)
}

fn plain(item: &Compound) -> bool {
    item.keys().all(|key| match key.as_str() {
        "id" | "count" => true,
        "components" => matches!(&item[key], Value::Compound(parts) if parts.is_empty()),
        _ => false,
    })
}

pub(super) fn unmodified_single_stack(item: &Compound) -> bool {
    count(item) == Some(1) && plain(item)
}

/// NeoForge's ordinary BucketItem fluid handler creates the default result
/// resource on a successful swap. Admit only the exact literal-name-only
/// water/empty bucket singleton; no arbitrary component is discarded.
fn named_water_bucket(item: &Compound, lane: usize, contents: Contents<'_>) -> bool {
    if !contents.named_water
        || !contents.plain()
        || (contents.amount != 0 && contents.fluid != "minecraft:water")
        || count(item) != Some(1)
        || !item
            .keys()
            .all(|key| matches!(key.as_str(), "id" | "count" | "components"))
    {
        return false;
    }
    let Some(Value::Compound(parts)) = item.get("components") else {
        return false;
    };
    parts.len() == 1
        && matches!(parts.get("minecraft:custom_name"), Some(Value::String(name)) if !name.is_empty())
        && matches!(
            (lane, filters::item_id(item)),
            (0, Some("minecraft:water_bucket")) | (1, Some(EMPTY_BUCKET))
        )
}

fn water_components() -> Value {
    Value::Compound(Compound::from([(
        "minecraft:potion_contents".into(),
        Value::Compound(Compound::from([(
            "potion".into(),
            Value::String("minecraft:water".into()),
        )])),
    )]))
}

fn builtin_bottle(
    item: &Compound,
    lane: usize,
    fluid: &str,
    stored: u32,
) -> Option<(&'static str, u32, &'static str)> {
    let id = filters::item_id(item)?;
    match (lane, id) {
        (1, "minecraft:glass_bottle") if plain(item) => match fluid {
            "minecraft:water" => Some(("minecraft:water", 250, "minecraft:potion")),
            XP => Some((XP, 8 * MB_PER_POINT, "minecraft:experience_bottle")),
            // An empty tank still accepts the bottle and waits for compatible contents.
            _ if stored == 0 => Some(("", 0, "minecraft:glass_bottle")),
            _ => None,
        },
        (0, "minecraft:experience_bottle") if plain(item) && (stored == 0 || fluid == XP) => {
            Some((XP, 8 * MB_PER_POINT, "minecraft:glass_bottle"))
        }
        (0, "minecraft:potion")
            if (stored == 0 || fluid == "minecraft:water")
                && item.get("components") == Some(&water_components())
                && item
                    .keys()
                    .all(|key| matches!(key.as_str(), "id" | "count" | "components")) =>
        {
            Some(("minecraft:water", 250, "minecraft:glass_bottle"))
        }
        _ => None,
    }
}

fn registered(item: &Compound, lane: usize, contents: Contents<'_>) -> bool {
    if contents.plain() && builtin_bottle(item, lane, contents.fluid, contents.amount).is_some() {
        return true;
    }
    let Some(id) = filters::item_id(item) else {
        return false;
    };
    if contents.plain()
        && (plain(item) || named_water_bucket(item, lane, contents))
        && fluid_world::require_registration()
            .ok()
            .is_some_and(|registry| {
                if lane == 0 {
                    bucket_fluid(registry, id)
                        .is_some_and(|liquid| contents.amount == 0 || liquid == contents.fluid)
                } else {
                    id == EMPTY_BUCKET
                }
            })
    {
        return true;
    }
    let Some(tanks) = item_fluid::for_item(id)
        .and_then(|provider| provider.tanks(&fastnbt::to_bytes(&counted(item.clone(), 1)).ok()?))
    else {
        return false;
    };
    tanks.iter().any(|tank| {
        let matches = tank
            .fluid
            .as_ref()
            .is_some_and(|liquid| contents.matches(liquid));
        if lane == 0 {
            tank.amount > 0 && matches
        } else {
            tank.amount < tank.capacity && (tank.fluid.is_none() || matches)
        }
    })
}

pub(super) fn valid_change(
    contents: Contents<'_>,
    lane: usize,
    old: Option<&Compound>,
    next: Option<&Compound>,
) -> bool {
    let Some(next) = next else { return true };
    if old.is_some_and(|old| same(next, old) && count(next) <= count(old)) {
        return true;
    }
    lane < 2 && registered(next, lane, contents)
}

struct Transfer {
    fluid: String,
    components: Compound,
    amount: u32,
    result: Compound,
    complete: bool,
}

fn plan(item: &Compound, lane: usize, contents: Contents<'_>) -> Option<Transfer> {
    let one = counted(item.clone(), 1);
    let id = filters::item_id(&one)?;
    let limit = if lane == 0 {
        contents.capacity.checked_sub(contents.amount)?
    } else {
        contents.amount
    }
    .min(BUCKET);
    if limit == 0 {
        return None;
    }
    if contents.plain()
        && (unmodified_single_stack(&one) || named_water_bucket(item, lane, contents))
        && limit == BUCKET
        && let Some((fluid, result)) =
            fluid_world::require_registration()
                .ok()
                .and_then(|registry| {
                    if lane == 0 {
                        let fluid = bucket_fluid(registry, id)?;
                        (contents.amount == 0 || contents.fluid == fluid)
                            .then(|| (fluid, EMPTY_BUCKET.to_owned()))
                    } else if id == EMPTY_BUCKET {
                        Some((
                            contents.fluid.to_owned(),
                            filled_bucket(registry, contents.fluid)?,
                        ))
                    } else {
                        None
                    }
                })
    {
        return Some(Transfer {
            fluid,
            components: Compound::new(),
            amount: BUCKET,
            result: decode_stack(&super::stack(&result)?)?,
            complete: true,
        });
    }
    if contents.plain()
        && let Some((fluid, needed, result_id)) =
            builtin_bottle(&one, lane, contents.fluid, contents.amount)
        && needed > 0
        && needed <= limit
    {
        let mut result = decode_stack(&super::stack(result_id)?)?;
        if result_id == "minecraft:potion" {
            result.insert("components".into(), water_components());
        }
        return Some(Transfer {
            fluid: fluid.into(),
            components: Compound::new(),
            amount: needed,
            result,
            complete: true,
        });
    }
    let provider = item_fluid::for_item(id)?;
    let raw = fastnbt::to_bytes(&one).ok()?;
    let tanks = provider.tanks(&raw)?;
    let fluid = if lane == 0 {
        tanks
            .iter()
            .filter(|tank| tank.amount > 0)
            .filter_map(|tank| tank.fluid.as_ref())
            .find(|fluid| contents.matches(fluid))?
            .clone()
    } else {
        contents.item_fluid()?
    };
    let components = component_image(&fluid)?;
    // An item provider can own logical fluids that have no placeable world
    // state. Only that same namespace may introduce an unregistered typed
    // resource; a withdrawal must pay the exact saved variant back to a
    // provider that actually accepts it. Ordinary buckets still use the
    // world registry, never a fabricated placeable fluid.
    let world_fluid = fluid_world::require_registry()
        .is_ok_and(|registry| registry.registry_id(&fluid.id).is_some());
    let owned_typed = !components.is_empty()
        && (lane == 1
            || id.split_once(':').map(|(namespace, _)| namespace)
                == fluid.id.split_once(':').map(|(namespace, _)| namespace));
    if !valid_fluid(&fluid.id) || !(world_fluid || owned_typed) {
        return None;
    }
    let (moved, replacement) = provider.plan(&raw, &fluid, limit, lane == 1)?;
    let result = decode_stack(&replacement)?;
    if moved == 0 || moved > limit || count(&result)? != 1 {
        return None;
    }
    let complete = match item_fluid::for_item(filters::item_id(&result)?) {
        Some(next) => !next.tanks(&replacement)?.iter().any(|t| {
            t.fluid.as_ref().is_some_and(|remaining| {
                remaining.id == fluid.id && component_image(remaining).as_ref() == Some(&components)
            }) && (lane == 0 || t.amount < t.capacity)
        }),
        None => true,
    };
    Some(Transfer {
        fluid: fluid.id,
        components,
        amount: moved,
        result,
        complete,
    })
}

fn settle(
    input: &Compound,
    output: Option<&Compound>,
    result: Compound,
    complete: bool,
    max: i32,
) -> Option<(Option<Compound>, Option<Compound>)> {
    let n = count(input)?;
    if complete && max > 0 {
        let payout = match output {
            None => Some(result.clone()),
            Some(old) if same(old, &result) => {
                let next = count(old)?.checked_add(1)?;
                (next <= max).then(|| counted(result.clone(), next))
            }
            _ => None,
        };
        if let Some(payout) = payout {
            return Some(((n > 1).then(|| counted(input.clone(), n - 1)), Some(payout)));
        }
    }
    // No representation for one changed container plus remaining original members.
    (n == 1 && *input != result).then(|| (Some(result), output.cloned()))
}

type CursorExchange = (String, bool, Vec<u8>, Vec<columns::Change>);

/// Use the same original item-fluid planner on a canonical standalone bank.
pub(super) fn linked_cursor(mut tank: Tank, item: &Compound) -> Option<super::LinkedFluidTransfer> {
    if count(item) != Some(1) {
        return None;
    }
    let (lane, edit) = [1, 0]
        .into_iter()
        .find_map(|lane| Some((lane, plan(item, lane, Contents::bank(&tank))?)))?;
    let insert = lane == 0;
    if tank.exchange_resource(
        &edit.fluid,
        &edit.components,
        edit.amount,
        insert,
        tank.capacity(1),
    ) != edit.amount
    {
        return None;
    }
    Some(super::LinkedFluidTransfer {
        data: tank.encode()?,
        item: fastnbt::to_bytes(&edit.result).ok()?,
        fluid: edit.fluid,
        insert,
    })
}

pub(super) fn plan_cursor(column: Column, item: &Compound) -> Option<CursorExchange> {
    if count(item) != Some(1) {
        return None;
    }
    let contents = Contents::column(&column)?;
    // Core's cursor click fills the held container first, then tries draining
    // it. Use the same one-bucket planner as the two physical container lanes.
    let (lane, transfer) = [1, 0]
        .into_iter()
        .find_map(|lane| Some((lane, plan(item, lane, contents)?)))?;
    let insert = lane == 0;
    let (moved, edits) = column.exchange_resource(
        &transfer.fluid,
        &transfer.components,
        transfer.amount,
        insert,
    )?;
    if moved != transfer.amount {
        return None;
    }
    Some((
        transfer.fluid,
        insert,
        fastnbt::to_bytes(&transfer.result).ok()?,
        edits,
    ))
}

fn next_queue(
    queue: &mut Queue,
    lane: usize,
    contents: Contents<'_>,
) -> Option<(String, Compound, u32)> {
    let input = queue[lane].as_ref()?;
    let payout = lane + 2;
    let edit = plan(input, lane, contents)?;
    let max = i32::try_from(
        API.get()?
            .stacks
            .info(&fastnbt::to_bytes(&edit.result).ok()?)?
            .max_count,
    )
    .ok()?;
    let (left, result) = settle(
        input,
        queue[payout].as_ref(),
        edit.result,
        edit.complete,
        max,
    )?;
    queue[lane] = left;
    queue[payout] = result;
    Some((edit.fluid, edit.components, edit.amount))
}

fn exchange_linked(world: World<'_>, pos: Pos, lane: usize) -> Option<()> {
    let cell = world.entity_snapshot(pos)?;
    let mut bank = crate::linked_storage::FluidView::load(world, pos, &cell.nbt)?;
    // The .2257 server tick explicitly skips a secondary linked Tank.
    if !bank.is_primary() {
        return None;
    }
    let mut tank = Tank::read_bank(bank.data())?;
    let mut slots = read(&tank.data)?;
    let (fluid, components, amount) = next_queue(&mut slots, lane, Contents::bank(&tank))?;
    if tank.exchange_resource(&fluid, &components, amount, lane == 0, tank.capacity(1)) != amount {
        return None;
    }
    write(&mut tank.data, slots);
    let after = bank.stage(tank.encode()?)?;
    if !bank.compare_shell(world, pos, &cell, &after) {
        return None;
    }
    bank.refresh(world);
    Some(())
}

pub(super) fn exchange(world: World<'_>, column: Column, lane: usize) -> Option<()> {
    if lane > 1 || !column.fully_loaded() {
        return None;
    }
    let (root, _, tank) = column.root();
    let root = *root;
    let mut queue = read(&tank.data)?;
    let (fluid, components, amount) = next_queue(&mut queue, lane, Contents::column(&column)?)?;
    let (moved, mut edits) = column.exchange_resource(&fluid, &components, amount, lane == 0)?;
    if moved != amount {
        return None;
    }
    let (_, _, raw) = edits.iter_mut().find(|(pos, ..)| *pos == root)?;
    let mut data = fastnbt::from_bytes(raw).ok()?;
    write(&mut data, queue);
    *raw = fastnbt::to_bytes(&data).ok()?;
    if !columns::commit(world, &edits) {
        return None;
    }
    for (pos, ..) in edits {
        refresh_contents(world, pos);
    }
    crate::pages::schedule_refresh(world, root);
    Some(())
}

type Schedule = HashMap<usize, HashMap<Pos, u64>>;
static ACTIVE: LazyLock<Mutex<Schedule>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn active_root(world: World<'_>, pos: Pos) -> Option<Pos> {
    if let Some(column) = Column::load(world, pos).filter(Column::fully_loaded) {
        let (root, _, tank) = column.root();
        let slots = read(&tank.data)?;
        return (slots[0].is_some() || slots[1].is_some()).then_some(*root);
    }
    let cell = world.entity_snapshot(pos)?;
    let bank = crate::linked_storage::FluidView::load(world, pos, &cell.nbt)?;
    if !bank.is_primary() {
        return None;
    }
    let slots = read(&Tank::read_bank(bank.data())?.data)?;
    (slots[0].is_some() || slots[1].is_some()).then_some(pos)
}

pub(super) fn changed(world: World<'_>, pos: Pos) {
    schedule_root(world, pos, active_root(world, pos));
}

pub(super) fn schedule_root(world: World<'_>, pos: Pos, root: Option<Pos>) {
    let Ok(mut schedule) = ACTIVE.lock() else {
        return;
    };
    if root != Some(pos)
        && let Some(entries) = schedule.get_mut(&world.id())
    {
        entries.remove(&pos);
    }
    if let Some(root) = root {
        schedule
            .entry(world.id())
            .or_default()
            .entry(root)
            .or_insert(0);
    }
}

pub(super) fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    for event in events {
        if event.reason == content::UNLOADED {
            if let Ok(mut schedule) = ACTIVE.lock()
                && let Some(entries) = schedule.get_mut(&world.id())
            {
                entries.remove(&event.position);
            }
        } else if is_state(event.state) || is_state(event.previous) {
            changed(world, event.position);
        }
    }
    let due = ACTIVE
        .lock()
        .ok()
        .and_then(|schedule| {
            Some(
                schedule
                    .get(&world.id())?
                    .iter()
                    .filter_map(|(&pos, &time)| (time <= now).then_some(pos))
                    .collect::<Vec<_>>(),
            )
        })
        .unwrap_or_default();
    for pos in due {
        if active_root(world, pos) != Some(pos) {
            changed(world, pos);
            continue;
        }
        let mut moved = false;
        for lane in 0..2 {
            let settled = if let Some(column) = Column::load(world, pos) {
                column.root().0 == pos && exchange(world, column, lane).is_some()
            } else {
                exchange_linked(world, pos, lane).is_some()
            };
            moved |= settled;
        }
        if moved
            && let Ok(mut schedule) = ACTIVE.lock()
            && let Some(entries) = schedule.get_mut(&world.id())
            && let Some(next) = entries.get_mut(&pos)
        {
            *next = now.saturating_add(20);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn literal_water_bucket_grant_is_single_named_ordinary_and_directional() {
        let water = Contents {
            fluid: "minecraft:water",
            components: None,
            amount: BUCKET,
            capacity: 8 * BUCKET,
            named_water: true,
        };
        let empty = Contents {
            fluid: "",
            amount: 0,
            ..water
        };
        let named = |id| {
            let mut item = decode_stack(&stack(id).unwrap()).unwrap();
            item.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:custom_name".into(),
                    Value::String("paid literal".into()),
                )])),
            );
            item
        };
        let water_bucket = named("minecraft:water_bucket");
        let bucket = named(EMPTY_BUCKET);
        assert!(named_water_bucket(&water_bucket, 0, empty));
        assert!(named_water_bucket(&water_bucket, 0, water));
        assert!(named_water_bucket(&bucket, 1, water));
        assert!(named_water_bucket(&bucket, 1, empty));
        assert!(!unmodified_single_stack(&water_bucket));
        assert!(!named_water_bucket(&water_bucket, 1, water));
        assert!(!named_water_bucket(&bucket, 0, water));
        assert!(!named_water_bucket(
            &named("minecraft:lava_bucket"),
            0,
            empty
        ));
        assert!(!named_water_bucket(&counted(bucket.clone(), 2), 1, water));
        assert!(!named_water_bucket(
            &bucket,
            1,
            Contents {
                fluid: "minecraft:lava",
                ..water
            }
        ));
        assert!(!named_water_bucket(
            &bucket,
            1,
            Contents {
                named_water: false,
                ..water
            }
        ));
        let mut marked = water_bucket.clone();
        {
            let Value::Compound(parts) = marked.get_mut("components").unwrap() else {
                unreachable!()
            };
            parts.insert(
                "minecraft:custom_data".into(),
                Value::Compound(Compound::new()),
            );
        }
        assert!(!named_water_bucket(&marked, 0, empty));
        {
            let Value::Compound(parts) = marked.get_mut("components").unwrap() else {
                unreachable!()
            };
            parts.remove("minecraft:custom_data");
            parts.insert(
                "minecraft:custom_name".into(),
                Value::Compound(Compound::new()),
            );
        }
        assert!(!named_water_bucket(&marked, 0, empty));
        let patch = Compound::from([("kind".into(), Value::String("typed".into()))]);
        assert!(!named_water_bucket(
            &bucket,
            1,
            Contents {
                components: Some(&patch),
                ..water
            }
        ));
    }

    #[test]
    fn blocked_output_never_consumes_one_member_of_an_input_stack() {
        let input = |n| {
            decode_stack(&stack("minecraft:bucket").unwrap())
                .map(|s| counted(s, n))
                .unwrap()
        };
        let result = decode_stack(&stack("minecraft:water_bucket").unwrap()).unwrap();
        assert!(settle(&input(4), Some(&result), result.clone(), true, 1).is_none());
        assert_eq!(
            settle(&input(4), None, result.clone(), true, 1),
            Some((Some(input(3)), Some(result.clone())))
        );
        assert_eq!(
            settle(&input(1), Some(&result), result.clone(), true, 1),
            Some((Some(result.clone()), Some(result)))
        );
    }
}
