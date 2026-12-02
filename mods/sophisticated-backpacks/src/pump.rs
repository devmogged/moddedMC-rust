//! Pump upgrades: persisted settings and exact held-container exchanges.
use super::*;

const BASIC: &str = "sophisticatedbackpacks:pump_upgrade";
const ADVANCED: &str = "sophisticatedbackpacks:advanced_pump_upgrade";
const FIELD: &str = "sophisticatedbackpacks:pump";
pub(super) const FIRST_PAGE: u8 = 64;
pub(super) const OPEN: u64 = 400;
const DIRECTION: u64 = 410;
const HAND: u64 = 411;
const WORLD: u64 = 412;
const HANDLERS: u64 = 413;
const FILTER: u64 = 414;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub(super) struct Pump {
    pub input: bool,
    pub hand: bool,
    pub world: bool,
    pub handlers: bool,
    pub filters: [Option<String>; 4],
}

pub(super) fn index(page: u8) -> Option<usize> {
    page.checked_sub(FIRST_PAGE)
        .filter(|&n| n < 7)
        .map(usize::from)
}

impl Pump {
    pub fn decode(raw: &[u8]) -> Option<Self> {
        let id = single_item_id(raw)?;
        let advanced = match id.as_str() {
            BASIC => false,
            ADVANCED => true,
            _ => return None,
        };
        let state = match tank::field(raw, FIELD)? {
            None => Self {
                input: true,
                hand: advanced,
                world: false,
                handlers: true,
                filters: Default::default(),
            },
            Some(Value::ByteArray(bytes)) => {
                serde_json::from_slice::<Self>(&bytes.iter().map(|&v| v as u8).collect::<Vec<_>>())
                    .ok()?
            }
            _ => return None,
        };
        (state.filters.iter().flatten().all(|id| !id.is_empty())
            && (advanced || (!state.hand && !state.world)))
            .then_some(state)
    }
    pub fn encode(&self, raw: &[u8]) -> Stack {
        let bytes = serde_json::to_vec(self).ok()?;
        tank::set_field(
            raw,
            FIELD,
            Value::ByteArray(fastnbt::ByteArray::new(
                bytes.into_iter().map(|v| v as i8).collect(),
            )),
        )
    }
    fn matches(&self, fluid: &str) -> bool {
        self.filters.iter().all(Option::is_none)
            || self.filters.iter().flatten().any(|id| id == fluid)
    }
    pub fn controls(&self, advanced: bool) -> Vec<(u8, u64, &'static str, String)> {
        let mut controls = vec![
            (
                10,
                DIRECTION,
                "minecraft:comparator",
                format!("Direction: {}", if self.input { "Input" } else { "Output" }),
            ),
            (
                16,
                HANDLERS,
                "minecraft:hopper",
                format!("Adjacent handlers: {}", self.handlers),
            ),
        ];
        if advanced {
            controls.push((
                12,
                HAND,
                "minecraft:bucket",
                format!("Held containers: {}", self.hand),
            ));
            controls.push((
                14,
                WORLD,
                "minecraft:water_bucket",
                format!("World interaction: {}", self.world),
            ));
        }
        for (i, fluid) in self.filters.iter().enumerate() {
            let icon = match fluid.as_deref() {
                Some("minecraft:water") => "minecraft:water_bucket",
                Some("minecraft:lava") => "minecraft:lava_bucket",
                _ => "minecraft:gray_stained_glass_pane",
            };
            controls.push((
                28 + i as u8,
                FILTER + i as u64,
                icon,
                format!(
                    "Fluid filter {}: {} (click with bucket; empty cursor clears)",
                    i + 1,
                    fluid.as_deref().unwrap_or("Any")
                ),
            ));
        }
        controls
    }
    pub fn edit(&mut self, raw: &[u8], tag: u64, cursor: Option<&[u8]>) -> bool {
        let advanced = single_item_id(raw).as_deref() == Some(ADVANCED);
        match tag {
            DIRECTION => self.input = !self.input,
            HAND if advanced => self.hand = !self.hand,
            WORLD if advanced => self.world = !self.world,
            HANDLERS => self.handlers = !self.handlers,
            n if (FILTER..FILTER + 4).contains(&n) => {
                let Some(cursor) = cursor else { return false };
                self.filters[(n - FILTER) as usize] = if cursor.is_empty() {
                    None
                } else {
                    let Some((id, _)) = tank::bucket_stack(cursor) else {
                        return false;
                    };
                    let Some(fluid) = tank::fluid_for_bucket(&id) else {
                        return false;
                    };
                    Some(fluid.to_owned())
                };
            }
            _ => return false,
        }
        true
    }
    pub fn is_filter(tag: u64) -> bool {
        (FILTER..FILTER + 4).contains(&tag)
    }
    pub fn advanced(raw: &[u8]) -> bool {
        single_item_id(raw).as_deref() == Some(ADVANCED)
    }
}

// Plan a single exact bucket transaction on a copy; a rejected container or
// incomplete transfer never changes the bag. The archive operation guards
// every player slot, cursor, selection and the whole saved archive.
fn hand_exchange(bag: &mut Bag, pump: &Pump, raw: &[u8]) -> Stack {
    if !pump.hand {
        return None;
    }
    let (id, count) = tank::bucket_stack(raw)?;
    if count != 1 {
        return None;
    }
    let (fluid, result) = if pump.input {
        (tank::fluid_for_bucket(&id)?.to_owned(), "minecraft:bucket")
    } else {
        if id != "minecraft:bucket" {
            return None;
        }
        // The source offers the amount in each individual tank to the held
        // container first. A vanilla bucket accepts only a complete bucket.
        bag.upgrades
            .iter()
            .flatten()
            .filter_map(|raw| tank::Tank::decode(raw))
            .filter(|state| state.amount >= tank::BUCKET)
            .filter_map(|state| {
                let fluid = state.fluid?;
                let bucket = tank::bucket_for_fluid(&fluid)?;
                pump.matches(&fluid).then_some((fluid, bucket))
            })
            .next()?
    };
    if !pump.matches(&fluid) {
        return None;
    }
    let cap = tank::capacity(bag, &bag.upgrades);
    let mut upgrades = bag.upgrades.clone();
    let mut remaining = tank::BUCKET;
    // The storage capability distributes the transfer across its tanks in
    // upgrade order. Commit the trial only when the bucket is fully exchanged.
    for slot in &mut upgrades {
        let Some(before) = slot.as_deref() else {
            continue;
        };
        let Some(mut state) = tank::Tank::decode(before) else {
            continue;
        };
        let moved = if pump.input {
            state.insert(&fluid, remaining, cap)
        } else {
            state.extract(&fluid, remaining)
        };
        if moved > 0 {
            *slot = Some(state.encode(before)?);
            remaining -= moved;
        }
        if remaining == 0 {
            let replacement = tank::bucket(result, 1)?;
            bag.upgrades = upgrades;
            return Some(replacement);
        }
    }
    None
}

pub(super) fn tick(world: World<'_>, entity: Entity<'_>, id: u64, tier: u8) -> Option<bool> {
    let host = HOST.get()?;
    let key = *super::KEY.get()?;
    if !closed_root(host, entity, id)? {
        return None;
    }
    let _lock = STORE_LOCK.try_lock().ok()?;
    if ACTIVE.lock().ok()?.contains_key(&id) {
        return None;
    }
    let before = host.transfers.read(world, key)??;
    let mut store = Store::decode(&before)?;
    if store.root_lockout(id, tier).is_some() || store.group_view(id, tier).is_some() {
        return None;
    }
    let bag = store.bags.get_mut(&id)?;
    let pumps: Vec<_> = bag
        .upgrades
        .iter()
        .flatten()
        .filter_map(|raw| Pump::decode(raw))
        .filter(|pump| pump.hand)
        .collect();
    if pumps.is_empty() {
        return Some(false);
    }
    let snapshot = host.transfers.snapshot(entity)?;
    if !unique_carrier(snapshot.slots.iter().cloned(), id, tier)
        || stack_bag(&snapshot.cursor).is_some_and(|(other, _)| other == id)
    {
        return None;
    }
    for pump in pumps {
        for slot in [usize::from(snapshot.selected), 40] {
            if let Some(next) = hand_exchange(bag, &pump, &snapshot.slots[slot]) {
                let mut replacement = snapshot.slots.clone();
                replacement[slot] = next;
                return transfers::commit(
                    world,
                    entity,
                    host,
                    key,
                    Some(&before),
                    &store,
                    &snapshot,
                    &replacement,
                    None,
                    None,
                );
            }
        }
    }
    Some(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn bucket_exchange_observes_direction_filter_and_exact_capacity() {
        let raw = marker(ADVANCED).unwrap();
        let mut pump = Pump::decode(&raw).unwrap();
        assert!(pump.hand && pump.handlers && !pump.world && pump.input);
        assert!(!Pump::decode(&marker(BASIC).unwrap()).unwrap().hand);
        let mut bag = Bag::new(0);
        bag.upgrades[0] = marker(tank::ID);
        pump.filters[0] = Some("minecraft:lava".into());
        let water = tank::bucket("minecraft:water_bucket", 1).unwrap();
        assert!(hand_exchange(&mut bag, &pump, &water).is_none());
        assert_eq!(
            tank::Tank::decode(bag.upgrades[0].as_deref().unwrap())
                .unwrap()
                .amount,
            0
        );
        pump.filters[0] = None;
        assert_eq!(
            item_id(&hand_exchange(&mut bag, &pump, &water).unwrap()).as_deref(),
            Some("minecraft:bucket")
        );
        pump.input = false;
        let empty = tank::bucket("minecraft:bucket", 1).unwrap();
        assert_eq!(
            item_id(&hand_exchange(&mut bag, &pump, &empty).unwrap()).as_deref(),
            Some("minecraft:water_bucket")
        );
        assert!(hand_exchange(&mut bag, &pump, &empty).is_none());
        assert_eq!(Pump::decode(&pump.encode(&raw).unwrap()), Some(pump));
    }

    #[test]
    fn bucket_input_spans_tanks_and_rejects_incomplete_total_capacity() {
        let pump = Pump::decode(&marker(ADVANCED).unwrap()).unwrap();
        let mut bag = Bag::new(2);
        let tank = marker(tank::ID).unwrap();
        let capacity = tank::capacity(&bag, &bag.upgrades);
        for slot in &mut bag.upgrades[..2] {
            let mut state = tank::Tank::default();
            state.insert("minecraft:water", capacity - 600, capacity);
            *slot = state.encode(&tank);
        }
        let water = tank::bucket("minecraft:water_bucket", 1).unwrap();
        assert!(hand_exchange(&mut bag, &pump, &water).is_some());
        let amounts: Vec<_> = bag.upgrades[..2]
            .iter()
            .map(|raw| tank::Tank::decode(raw.as_deref().unwrap()).unwrap().amount)
            .collect();
        assert_eq!(amounts, [capacity, capacity - 200]);
        let before = bag.upgrades.clone();
        assert!(hand_exchange(&mut bag, &pump, &water).is_none());
        assert_eq!(bag.upgrades, before);
    }
}
