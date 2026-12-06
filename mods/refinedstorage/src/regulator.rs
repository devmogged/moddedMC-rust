//! Typed regulator configuration and exact-slot, nonce-bound stock-menu editing.
use crate::fluid_storage::{self, Resource};
use crate::{NEXT_SESSION, OPERATIONS, RUNTIME, Runtime, SESSION_TTL, Stack, decorated};
use fastnbt::Value;
use moddedmc_api::{
    Player,
    content::World,
    interaction::{UseItem, UseResult},
    inventory_menu::{Access, Action, ActionSlots, Control},
    player_transactions::SlotEdit,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, atomic::Ordering},
};

pub const ID: &str = "refinedstorage:regulator_upgrade";
const KEY: &str = "refinedstorage:regulator_upgrade";
const MAX_AMOUNT: u64 = i64::MAX as u64;
type Compound = HashMap<String, Value>;

#[derive(Clone, Debug)]
pub struct State {
    pub amount: u64,
    pub resource: Option<Stack>,
    fraction: u16,
    fluid: Option<Resource>,
    fluid_edit: bool,
    nonce: u64,
}

impl Default for State {
    fn default() -> Self {
        Self {
            amount: 1,
            resource: None,
            fraction: 0,
            fluid: None,
            fluid_edit: false,
            nonce: 0,
        }
    }
}

impl State {
    pub fn decode(stack: &Stack) -> Option<Self> {
        if stack.id != ID {
            return None;
        }
        let Some(components) = stack.key.get("components") else {
            return Some(Self::default());
        };
        let Value::Compound(components) = components else {
            return None;
        };
        let Some(data) = components.get("minecraft:custom_data") else {
            return Some(Self::default());
        };
        let Value::Compound(data) = data else {
            return None;
        };
        let Some(state) = data.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(state) = state else {
            return None;
        };
        let Value::Long(amount) = state.get("amount")? else {
            return None;
        };
        let amount = u64::try_from(*amount).ok()?;
        let resource = match state.get("resource") {
            None => None,
            Some(Value::Compound(raw)) => {
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                if item.count != 1 {
                    return None;
                }
                Some(item)
            }
            _ => return None,
        };
        let fluid = match state.get("fluid") {
            None => None,
            Some(raw @ Value::Compound(_)) => {
                if resource.is_some() {
                    return None;
                }
                let record =
                    fluid_storage::decode_records(&Value::List(vec![raw.clone()]))?.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                Some(record.resource)
            }
            _ => return None,
        };
        let fraction = match state.get("fraction") {
            None => 0,
            Some(Value::Short(value)) if (0..1000).contains(value) => *value as u16,
            _ => return None,
        };
        let fluid_edit = match state.get("fluid_edit") {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        };
        let nonce = match state.get("nonce") {
            None => 0,
            Some(Value::Long(nonce)) => *nonce as u64,
            _ => return None,
        };
        Some(Self {
            amount,
            resource,
            fraction,
            fluid,
            fluid_edit,
            nonce,
        })
    }

    fn encode(&self, stack: &Stack) -> Option<Vec<u8>> {
        let mut root = stack.key.clone();
        root.insert("count".into(), Value::Int(i32::try_from(stack.count).ok()?));
        let Value::Compound(components) = root
            .entry("components".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        let Value::Compound(data) = components
            .entry("minecraft:custom_data".into())
            .or_insert_with(|| Value::Compound(Compound::new()))
        else {
            return None;
        };
        let mut state = Compound::from([
            (
                "amount".into(),
                Value::Long(i64::try_from(self.amount).ok()?),
            ),
            ("nonce".into(), Value::Long(self.nonce as i64)),
        ]);
        if let Some(resource) = &self.resource {
            let mut raw = resource.key.clone();
            raw.insert("count".into(), Value::Int(1));
            state.insert("resource".into(), Value::Compound(raw));
        }
        if let Some(resource) = &self.fluid {
            if self.resource.is_some() || !resource.valid() {
                return None;
            }
            let Value::List(mut entries) =
                fluid_storage::encode_records(&[fluid_storage::Record {
                    resource: resource.clone(),
                    amount: fluid_storage::BUCKET,
                }])
            else {
                return None;
            };
            state.insert("fluid".into(), entries.pop()?);
        }
        if self.fraction >= 1000 {
            return None;
        }
        if self.fraction != 0 {
            state.insert("fraction".into(), Value::Short(self.fraction as i16));
        }
        if self.fluid_edit {
            state.insert("fluid_edit".into(), Value::Byte(1));
        }
        data.insert(KEY.into(), Value::Compound(state));
        let bytes = fastnbt::to_bytes(&root).ok()?;
        (bytes.len() <= moddedmc_api::abi::MAX_STACK_BYTES).then_some(bytes)
    }

    fn set_filter(&mut self, item: Option<Stack>) -> Option<()> {
        self.fluid = None;
        self.resource = None;
        if let Some(item) = item {
            if self.fluid_edit {
                self.fluid = fluid_storage::from_bucket(&item);
            }
            if self.fluid.is_none() {
                self.resource = Some(Stack::parse(&item.with_count(1)?)?);
            }
        }
        Some(())
    }

    fn normalized_amount(&self) -> u64 {
        if self.fluid.is_some() {
            self.amount
                .saturating_mul(fluid_storage::BUCKET)
                .saturating_add(u64::from(self.fraction))
                .min(MAX_AMOUNT)
        } else {
            self.amount
        }
    }

    fn adjust(&mut self, thousandths: i128) {
        let amount = i128::from(self.amount) * 1000 + i128::from(self.fraction);
        // The source's minimum is one normalized unit of the configured resource.
        let min = if self.fluid.is_some() { 1 } else { 1000 };
        let next = (amount + thousandths).clamp(min, i128::from(MAX_AMOUNT) * 1000);
        self.amount = (next / 1000) as u64;
        self.fraction = (next % 1000) as u16;
    }

    fn display_amount(&self) -> String {
        if self.fraction == 0 {
            self.amount.to_string()
        } else {
            format!("{}.{:03}", self.amount, self.fraction)
                .trim_end_matches('0')
                .to_owned()
        }
    }
}

/// Released UpgradeContainer returns the first positive exact-resource regulator.
pub fn desired(upgrades: &[Stack], resource: &Stack) -> u64 {
    upgrades
        .iter()
        .filter_map(State::decode)
        .find_map(|state| {
            (state.amount > 0
                && state
                    .resource
                    .as_ref()
                    .is_some_and(|item| item.same_item(resource)))
            .then_some(state.normalized_amount())
        })
        .unwrap_or(0)
}

pub(crate) fn desired_fluid(upgrades: &[Stack], resource: &Resource) -> u64 {
    upgrades
        .iter()
        .filter_map(State::decode)
        .find_map(|state| {
            (state.fluid.as_ref() == Some(resource))
                .then(|| state.normalized_amount())
                .filter(|amount| *amount > 0)
        })
        .unwrap_or(0)
}

#[derive(Clone)]
struct View {
    owner: String,
    slot: u32,
    expected: Stack,
    expires: u64,
}
static VIEWS: LazyLock<Mutex<HashMap<u64, View>>> = LazyLock::new(|| Mutex::new(HashMap::new()));
const FILTER: u64 = 1;
const MINUS: u64 = 10;
const PLUS: u64 = 20;
const RESOURCE_TYPE: u64 = 30;
const DECIMAL: u64 = 40;
const STEPS: [u64; 6] = [1, 10, 100, 1000, 10000, 64];

fn show(
    api: Runtime,
    world: World<'_>,
    player: &Player<'_>,
    owner: String,
    slot: u32,
    expected: Stack,
) -> bool {
    let Some(state) = State::decode(&expected) else {
        return false;
    };
    let mut slots = vec![None; 54];
    slots[4] = state.resource.as_ref().and_then(|item| item.with_count(1));
    let mut controls = vec![Control {
        slot: 4,
        tag: FILTER,
    }];
    if let Some(resource) = &state.fluid {
        slots[4] = Stack::of(
            fluid_storage::bucket_item(resource)
                .as_deref()
                .unwrap_or("minecraft:bucket"),
        )
        .and_then(|item| decorated(&item, Some(&format!("Fluid: {}", resource.id)), &[], false));
    }
    slots[5] = Stack::of("minecraft:bucket").and_then(|item| {
        decorated(
            &item,
            Some(if state.fluid_edit {
                "Ghost input: fluid alternative"
            } else {
                "Ghost input: item"
            }),
            &[],
            false,
        )
    });
    controls.push(Control {
        slot: 5,
        tag: RESOURCE_TYPE,
    });
    for (i, step) in STEPS.iter().enumerate() {
        for (slot, tag, icon, sign) in [
            (18 + i, MINUS + i as u64, "minecraft:red_dye", "-"),
            (27 + i, PLUS + i as u64, "minecraft:lime_dye", "+"),
        ] {
            slots[slot] = Stack::of(icon)
                .and_then(|item| decorated(&item, Some(&format!("{sign}{step}")), &[], false));
            controls.push(Control {
                slot: slot as u8,
                tag,
            });
        }
    }
    for (i, step) in crate::detector::DECIMAL_STEPS.iter().enumerate() {
        let icon = if *step < 0 {
            "minecraft:red_dye"
        } else {
            "minecraft:lime_dye"
        };
        let label = format!("{:+.3}", *step as f64 / 1000.0);
        slots[36 + i] = Stack::of(icon).and_then(|item| decorated(&item, Some(&label), &[], false));
        controls.push(Control {
            slot: (36 + i) as u8,
            tag: DECIMAL + i as u64,
        });
    }
    slots[13] = Stack::of("minecraft:paper").and_then(|item| {
        decorated(
            &item,
            Some(&format!(
                "Desired amount: {}{}",
                state.display_amount(),
                if state.fluid.is_some() { " B" } else { "" }
            )),
            &[],
            false,
        )
    });
    let id = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let now = moddedmc_api::tick_count();
    let Ok(mut views) = VIEWS.lock() else {
        return false;
    };
    views.retain(|_, view| view.owner != owner && view.expires >= now);
    views.insert(
        id,
        View {
            owner,
            slot,
            expected,
            expires: now.saturating_add(SESSION_TTL),
        },
    );
    drop(views);
    let opened = api.menus.open(
        player,
        api.kind,
        id,
        "Regulator Upgrade",
        ActionSlots {
            world,
            access: &[Access {
                take: false,
                insert: false,
            }; 54],
            controls: &controls,
        },
        || Some(slots),
    );
    let opened = opened && api.cursor.accept(player, api.kind, id, 1 << 4);
    if !opened && let Ok(mut views) = VIEWS.lock() {
        views.remove(&id);
    }
    opened
}

pub fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != ID {
        return UseResult::Pass;
    }
    let Some(api) = RUNTIME.get().copied() else {
        return UseResult::Fail;
    };
    let Some(entity) = ctx.player else {
        return UseResult::Fail;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Fail;
    };
    let Some(owner) = crate::security_card::actor(entity) else {
        return UseResult::Fail;
    };
    let Some(stack) = ctx.stack.read().as_deref().and_then(Stack::parse) else {
        return UseResult::Fail;
    };
    let Some(mut state) = State::decode(&stack) else {
        return UseResult::Fail;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return UseResult::Fail;
    };
    if ctx.sneaking() {
        return if Stack::of(ID)
            .and_then(|item| item.with_count(stack.count))
            .is_some_and(|bytes| ctx.stack.write(&bytes))
        {
            player.action_bar("Cleared regulator configuration");
            UseResult::Consume
        } else {
            UseResult::Fail
        };
    }
    let mut matches = [entity.player_selected_slot().filter(|s| *s < 9), Some(40)]
        .into_iter()
        .flatten()
        .filter(|slot| {
            entity
                .player_inventory_stack(*slot)
                .as_deref()
                .and_then(Stack::parse)
                .is_some_and(|live| live.same_item(&stack) && live.count == stack.count)
        });
    let Some(slot) = matches.next() else {
        return UseResult::Fail;
    };
    if matches.next().is_some() {
        player.action_bar("Hold only one identical regulator stack when editing");
        return UseResult::Consume;
    }
    state.nonce = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
    let Some(bytes) = state.encode(&stack) else {
        return UseResult::Fail;
    };
    let Some(expected) = Stack::parse(&bytes) else {
        return UseResult::Fail;
    };
    if !ctx.stack.write(&bytes) {
        return UseResult::Fail;
    }
    let _ = show(api, ctx.world, &player, owner.uuid, slot, expected);
    UseResult::Consume
}

pub fn action(api: Runtime, ctx: &Action<'_>) -> bool {
    let Some(view) = VIEWS
        .lock()
        .ok()
        .and_then(|views| views.get(&ctx.inventory).cloned())
    else {
        return false;
    };
    let Ok(_guard) = OPERATIONS.lock() else {
        return true;
    };
    if moddedmc_api::tick_count() > view.expires {
        return true;
    }
    let result = ctx
        .player
        .with_entity_context(|_, entity| {
            let owner = crate::security_card::actor(entity)?;
            if owner.uuid != view.owner {
                return None;
            }
            let before = entity.player_inventory_stack(view.slot)?;
            let stack = Stack::parse(&before)?;
            if !stack.same_item(&view.expected) || stack.count != view.expected.count {
                return None;
            }
            let mut state = State::decode(&stack)?;
            match ctx.tag {
                FILTER => {
                    state.set_filter(crate::cursor_ghost(&api, ctx)?)?;
                }
                RESOURCE_TYPE => state.fluid_edit = !state.fluid_edit,
                tag if (MINUS..MINUS + STEPS.len() as u64).contains(&tag) => {
                    state.adjust(-i128::from(STEPS[(tag - MINUS) as usize]) * 1000)
                }
                tag if (PLUS..PLUS + STEPS.len() as u64).contains(&tag) => {
                    state.adjust(i128::from(STEPS[(tag - PLUS) as usize]) * 1000)
                }
                tag if (DECIMAL..DECIMAL + crate::detector::DECIMAL_STEPS.len() as u64)
                    .contains(&tag) =>
                {
                    state.adjust(i128::from(
                        crate::detector::DECIMAL_STEPS[(tag - DECIMAL) as usize],
                    ))
                }
                _ => return None,
            }
            state.nonce = NEXT_SESSION.fetch_add(1, Ordering::Relaxed);
            let bytes = state.encode(&stack)?;
            if !api.player_transactions.compare(
                ctx.world,
                entity,
                &[SlotEdit {
                    slot: view.slot,
                    expected: &before,
                    replacement: &bytes,
                }],
                None,
            ) {
                return None;
            }
            Stack::parse(&bytes)
        })
        .flatten();
    if let Some(expected) = result {
        let _ = show(api, ctx.world, &ctx.player, view.owner, view.slot, expected);
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn first_positive_exact_resource_wins() {
        let regulator = Stack::of(ID).unwrap();
        let diamond = Stack::of("minecraft:diamond").unwrap();
        let emerald = Stack::of("minecraft:emerald").unwrap();
        let make = |amount, resource: Stack| {
            Stack::parse(
                &State {
                    amount,
                    resource: Some(resource),
                    nonce: 42,
                    ..State::default()
                }
                .encode(&regulator)
                .unwrap(),
            )
            .unwrap()
        };
        let upgrades = [
            make(0, diamond.clone()),
            make(11, diamond.clone()),
            make(99, diamond.clone()),
        ];
        assert_eq!(desired(&upgrades, &diamond), 11);
        assert_eq!(desired(&upgrades, &emerald), 0);
        assert_eq!(State::decode(&upgrades[1]).unwrap().nonce, 42);
    }

    #[test]
    fn fluid_regulator_is_distinct_from_bucket_item_and_retains_fraction() {
        let regulator = Stack::of(ID).unwrap();
        let bucket = Stack::of("minecraft:water_bucket").unwrap();
        let mut state = State {
            fluid_edit: true,
            ..Default::default()
        };
        state.set_filter(Some(bucket.clone())).unwrap();
        state.adjust(101);
        let encoded = Stack::parse(&state.encode(&regulator).unwrap()).unwrap();
        let mut state = State::decode(&encoded).unwrap();
        assert_eq!(state.fluid, Some(Resource::vanilla("minecraft:water")));
        assert_eq!(state.display_amount(), "1.101");
        assert_eq!(state.normalized_amount(), 1101);
        assert_eq!(desired(&[encoded], &bucket), 0);
        state.fluid_edit = false;
        state.set_filter(Some(bucket.clone())).unwrap();
        assert_eq!(state.normalized_amount(), 1);
        let encoded = Stack::parse(&state.encode(&regulator).unwrap()).unwrap();
        assert_eq!(desired(&[encoded], &bucket), 1);
        state.adjust(-10000);
        assert_eq!(state.display_amount(), "1");
    }
}
