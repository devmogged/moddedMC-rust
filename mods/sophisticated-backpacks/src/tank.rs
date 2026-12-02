//! Fluid contents and the four container slots travel with the installed upgrade.
use super::*;

pub(super) const FIRST_PAGE: u8 = 40;
pub(super) const ID: &str = "sophisticatedbackpacks:tank_upgrade";
const KEY: &str = "sophisticatedbackpacks:tank";
pub(super) const BUCKET: u32 = 1000;

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct Tank {
    pub fluid: Option<String>,
    pub amount: u32,
    pub slots: [Stack; 4],
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&i| i < 7)
        .map(usize::from)
}

// Vanilla custom_data is the lossless carrier for server-side mod components.
// An unknown NeoForge component cannot be decoded by the vanilla stack codec.
pub(super) fn field(raw: &[u8], key: &str) -> Option<Option<Value>> {
    let fields = stack_fields(raw)?;
    let Some(components) = fields.get("components") else {
        return Some(None);
    };
    let Value::Compound(components) = components else {
        return None;
    };
    let Some(custom) = components.get("minecraft:custom_data") else {
        return Some(None);
    };
    let Value::Compound(custom) = custom else {
        return None;
    };
    Some(custom.get(key).cloned())
}

pub(super) fn set_field(raw: &[u8], key: &str, value: Value) -> Stack {
    let mut fields = stack_fields(raw)?;
    let Value::Compound(components) = fields
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    components.remove("!minecraft:custom_data");
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    custom.insert(key.into(), value);
    fastnbt::to_bytes(&fields).ok()
}

impl Tank {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        if single_item_id(raw).as_deref() != Some(ID) {
            return None;
        }
        let state = match field(raw, KEY)? {
            None => Self::default(),
            Some(Value::ByteArray(bytes)) => {
                let bytes: Vec<_> = bytes.iter().map(|&v| v as u8).collect();
                serde_json::from_slice::<Self>(&bytes).ok()?
            }
            _ => return None,
        };
        ((state.amount == 0) == state.fluid.is_none()
            && state.amount <= i32::MAX as u32
            && state.fluid.as_deref().is_none_or(|id| !id.is_empty())
            && state
                .slots
                .iter()
                .flatten()
                .all(|s| bucket_stack(s).is_some()))
        .then_some(state)
    }

    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        set_field(
            raw,
            KEY,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }

    pub fn insert(&mut self, fluid: &str, amount: u32, capacity: u32) -> u32 {
        if fluid.is_empty() || self.fluid.as_deref().is_some_and(|id| id != fluid) {
            return 0;
        }
        let moved = amount.min(capacity.saturating_sub(self.amount));
        if moved != 0 {
            self.fluid = Some(fluid.to_owned());
            self.amount += moved;
        }
        moved
    }

    pub fn extract(&mut self, fluid: &str, amount: u32) -> u32 {
        if self.fluid.as_deref() != Some(fluid) {
            return 0;
        }
        let moved = self.amount.min(amount);
        self.amount -= moved;
        if self.amount == 0 {
            self.fluid = None;
        }
        moved
    }

    // A blocked result or partial fluid transfer changes neither participant.
    pub fn process(&mut self, capacity: u32) -> bool {
        let before = self.clone();
        for input in 0..2 {
            let Some((id, count)) = self.slots[input].as_deref().and_then(bucket_stack) else {
                continue;
            };
            let mut next = self.clone();
            let result = if input == 0 {
                let Some(fluid) = fluid_for_bucket(&id) else {
                    continue;
                };
                if next.insert(fluid, BUCKET, capacity) != BUCKET {
                    continue;
                }
                "minecraft:bucket"
            } else {
                if id != "minecraft:bucket" {
                    continue;
                }
                let Some(fluid) = next.fluid.clone() else {
                    continue;
                };
                let Some(bucket) = bucket_for_fluid(&fluid) else {
                    continue;
                };
                if next.extract(&fluid, BUCKET) != BUCKET {
                    continue;
                }
                bucket
            };
            let output = input + 2;
            let existing = match next.slots[output].as_deref() {
                None => 0,
                Some(raw) => {
                    let Some((existing, n)) = bucket_stack(raw) else {
                        continue;
                    };
                    if existing != result {
                        continue;
                    }
                    n
                }
            };
            if existing >= bucket_limit(result) {
                continue;
            }
            next.slots[input] = if count == 1 {
                None
            } else {
                bucket(&id, count - 1)
            };
            next.slots[output] = bucket(result, existing + 1);
            if next.slots[output].is_some() && (count == 1 || next.slots[input].is_some()) {
                *self = next;
            }
        }
        *self != before
    }
}

pub(super) fn fluid_for_bucket(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:water_bucket" => Some("minecraft:water"),
        "minecraft:lava_bucket" => Some("minecraft:lava"),
        _ => None,
    }
}

pub(super) fn bucket_for_fluid(id: &str) -> Option<&'static str> {
    match id {
        "minecraft:water" => Some("minecraft:water_bucket"),
        "minecraft:lava" => Some("minecraft:lava_bucket"),
        _ => None,
    }
}

fn bucket_limit(id: &str) -> u32 {
    if id == "minecraft:bucket" { 16 } else { 1 }
}

pub(super) fn bucket_stack(raw: &[u8]) -> Option<(String, u32)> {
    let fields = stack_fields(raw)?;
    let Value::String(id) = fields.get("id")? else {
        return None;
    };
    let Value::Int(count) = fields.get("count")? else {
        return None;
    };
    // Do not silently discard a named or otherwise customized container.
    if fields
        .get("components")
        .is_some_and(|v| !matches!(v, Value::Compound(c) if c.is_empty()))
    {
        return None;
    }
    let count = u32::try_from(*count).ok()?;
    ((id == "minecraft:bucket" || fluid_for_bucket(id).is_some())
        && (1..=bucket_limit(id)).contains(&count))
    .then(|| (id.clone(), count))
}

pub(super) fn bucket(id: &str, count: u32) -> Stack {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.into())),
        ("count", Value::Int(count as i32)),
    ]))
    .ok()
}

pub(super) fn accepts(slot: usize, raw: &[u8]) -> bool {
    bucket_stack(raw).is_some_and(|(id, _)| match slot {
        0 | 3 => fluid_for_bucket(&id).is_some(),
        1 | 2 => id == "minecraft:bucket",
        _ => false,
    })
}

pub(super) fn capacity(bag: &Bag, upgrades: &[Stack]) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    (bag.items.len().div_ceil(columns) as u64
        * 4000
        * u64::from(stack_effects::base_limit(upgrades))
        / 64)
        .min(i32::MAX as u64) as u32
}

pub(super) fn transfer_limit(bag: &Bag) -> u32 {
    let columns = if bag.items.len() <= 81 { 9 } else { 12 };
    (bag.items.len().div_ceil(columns) as u64
        * 20
        * u64::from(stack_effects::base_limit(&bag.upgrades))
        / 64)
        .clamp(u64::from(BUCKET), i32::MAX as u64) as u32
}

pub(super) fn access() -> Vec<Access> {
    let mut access = vec![
        Access {
            take: false,
            insert: false
        };
        SLOTS
    ];
    for (slot, a) in access[..4].iter_mut().enumerate() {
        *a = Access {
            take: true,
            insert: slot < 2,
        };
    }
    access
}

pub(super) fn screen(state: &Tank, capacity: u32) -> Vec<Stack> {
    let mut stacks = vec![None; SLOTS];
    stacks[..4].clone_from_slice(&state.slots);
    stacks[45] = marker("minecraft:arrow");
    let label = format!(
        "{}: {} / {} mB",
        state.fluid.as_deref().unwrap_or("Empty"),
        state.amount,
        capacity
    );
    stacks[13] = processing::icon("minecraft:glass_bottle", &label);
    stacks
}

/// Process all tanks without requiring an open tank menu.
pub(super) fn process_bag(bag: &mut Bag) -> bool {
    let cap = capacity(bag, &bag.upgrades);
    let mut changed = false;
    for raw in bag.upgrades.iter_mut().flatten() {
        let Some(mut state) = Tank::decode(raw) else {
            continue;
        };
        if state.process(cap)
            && let Some(next) = state.encode(raw)
        {
            *raw = next;
            changed = true;
        }
    }
    changed
}

pub(super) fn tick(world: World<'_>) {
    let Some(host) = HOST.get() else { return };
    let Some(&kind) = KIND.get() else { return };
    let contexts: Vec<_> = ACTIVE
        .lock()
        .map(|active| {
            active
                .values()
                .map(|v| v.context)
                .filter(|ctx| index(ctx.page).is_some())
                .collect()
        })
        .unwrap_or_default();
    for ctx in contexts {
        if !host
            .entities
            .with_entity(world, ctx.owner.entity, |e| {
                ctx.owner.matches(e) && has_bag(e, ctx.root().0, ctx.root().1)
            })
            .unwrap_or(false)
        {
            continue;
        }
        let Some(slot) = index(ctx.page) else {
            continue;
        };
        let Some((before, mut state, cap)) = (|| {
            let _lock = STORE_LOCK.lock().ok()?;
            let store = read(world)?;
            if !active(ctx) || !store.valid_context(ctx) {
                return None;
            }
            let bag = store.bags.get(&ctx.bag)?;
            let raw = bag.upgrades.get(slot)?.as_ref()?;
            Some((
                raw.clone(),
                Tank::decode(raw)?,
                capacity(bag, &bag.upgrades),
            ))
        })() else {
            continue;
        };
        if !state.process(cap) {
            continue;
        }
        let Some(after) = state.encode(&before) else {
            continue;
        };
        // Lock order is menu view -> store, matching managed clicks. Compare the
        // complete upgrade and capacity again under the persistence lock.
        host.menus.mutate(
            world,
            kind,
            ctx.menu,
            &access(),
            &screen(&state, cap),
            || {
                let Ok(_lock) = STORE_LOCK.lock() else {
                    return false;
                };
                let Some(mut store) = read(world) else {
                    return false;
                };
                if !active(ctx) || !store.valid_context(ctx) {
                    return false;
                }
                let Some(bag) = store.bags.get_mut(&ctx.bag) else {
                    return false;
                };
                if capacity(bag, &bag.upgrades) != cap
                    || !same_stack(&bag.upgrades[slot], &Some(before.clone()))
                {
                    return false;
                }
                bag.upgrades[slot] = Some(after);
                write(world, &store)
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bucket_exchange_is_exact_and_persists_with_upgrade() {
        let raw = marker(ID).unwrap();
        let mut tank = Tank::default();
        tank.slots[0] = bucket("minecraft:water_bucket", 1);
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 1000);
        assert!(same_stack(&tank.slots[2], &bucket("minecraft:bucket", 1)));
        assert!(tank.slots[0].is_none());
        let encoded = tank.encode(&raw).unwrap();
        let mut tank = Tank::decode(&encoded).unwrap();
        tank.slots[1] = bucket("minecraft:bucket", 2);
        assert!(tank.process(12_000));
        assert_eq!(tank.amount, 0);
        assert_eq!(tank.fluid, None);
        assert!(same_stack(&tank.slots[1], &bucket("minecraft:bucket", 1)));
        assert!(same_stack(
            &tank.slots[3],
            &bucket("minecraft:water_bucket", 1)
        ));
    }

    #[test]
    fn incompatible_partial_and_blocked_transfers_are_noops() {
        let mut tank = Tank::default();
        assert_eq!(tank.insert("minecraft:lava", 900, 1000), 900);
        tank.slots[0] = bucket("minecraft:water_bucket", 1);
        tank.slots[1] = bucket("minecraft:bucket", 1);
        let before = tank.clone();
        assert!(!tank.process(1000));
        assert_eq!(tank, before);
        tank.slots[0] = bucket("minecraft:lava_bucket", 1);
        let before = tank.clone();
        assert!(!tank.process(1000));
        assert_eq!(tank, before);
        tank.slots[2] = bucket("minecraft:bucket", 16);
        tank.slots[1] = None;
        let before = tank.clone();
        assert!(!tank.process(2000));
        assert_eq!(tank, before);
    }

    #[test]
    fn capacity_matches_rows_and_multiplier() {
        let mut bag = Bag::new(5);
        assert_eq!(capacity(&bag, &bag.upgrades), 40_000);
        bag.upgrades[0] = marker("sophisticatedbackpacks:stack_upgrade_starter_tier");
        assert_eq!(capacity(&bag, &bag.upgrades), 60_000);
    }

    #[test]
    fn tank_pages_do_not_overlap_processing_or_jukebox() {
        for page in FIRST_PAGE..FIRST_PAGE + 7 {
            assert!(!processing::is_choice_page(page));
            assert!(jukebox_slot(page).is_none());
            assert!(!(FILTER_PAGE..FILTER_PAGE + 7).contains(&page));
            assert!(!(MEMORY_PAGE..NOSORT_PAGE + 3).contains(&page));
        }
    }
}
