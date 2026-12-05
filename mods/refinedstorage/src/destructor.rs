//! The Destructor: `AbstractDestructorBlockEntity`, `DestructorNetworkNode` and its
//! strategies. It breaks the block it faces into the network with a diamond pickaxe
//! enchanted by its upgrade, and with item pickup on, inserts the item entities there.

use super::{Runtime, network_accepts, network_insert};
use crate::{
    fluid_storage::{self, BUCKET, Record, Resource},
    network::{self, Network},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    entities::{ENTITY_ALIVE, ENTITY_ITEM},
    multi_entity_cas::Participant,
};

const KEY: &str = "refinedstorage_destructor";
/// `ConstructorDestructorConstants.DEFAULT_WORK_TICK_RATE`.
const DEFAULT_WORK_TICK_RATE: u64 = 20;
/// The upgrade container's size.
pub const UPGRADE_SLOTS: usize = 4;
pub const FILTER_SLOTS: usize = 9;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Upgrade {
    Speed,
    SilkTouch,
    Fortune(u8),
}

impl Upgrade {
    pub fn from_item(id: &str) -> Option<Self> {
        Some(match id {
            "refinedstorage:speed_upgrade" => Self::Speed,
            "refinedstorage:silk_touch_upgrade" => Self::SilkTouch,
            "refinedstorage:fortune_1_upgrade" => Self::Fortune(1),
            "refinedstorage:fortune_2_upgrade" => Self::Fortune(2),
            "refinedstorage:fortune_3_upgrade" => Self::Fortune(3),
            _ => return None,
        })
    }

    pub fn id(self) -> &'static str {
        match self {
            Self::Speed => "refinedstorage:speed_upgrade",
            Self::SilkTouch => "refinedstorage:silk_touch_upgrade",
            Self::Fortune(1) => "refinedstorage:fortune_1_upgrade",
            Self::Fortune(2) => "refinedstorage:fortune_2_upgrade",
            Self::Fortune(_) => "refinedstorage:fortune_3_upgrade",
        }
    }

    /// `UpgradeDestinations.DESTRUCTOR`: four speed upgrades, one of each other.
    fn max_amount(self) -> usize {
        if self == Self::Speed { 4 } else { 1 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Destructor {
    /// The source's filter mode; `Filter` defaults to `BLOCK`.
    pub allowlist: bool,
    pub filters: [Option<Stack>; FILTER_SLOTS],
    pub fluid_filters: [Option<Resource>; FILTER_SLOTS],
    pub fluid_edit: bool,
    pub redstone: Redstone,
    pub pickup: bool,
    pub upgrades: Vec<Stack>,
}

impl Destructor {
    /// `Filter.isAllowed`.
    pub fn allows(&self, item: &Stack) -> bool {
        let found = self
            .filters
            .iter()
            .flatten()
            .any(|entry| entry.same_item(item));
        if self.allowlist { found } else { !found }
    }

    pub fn add(&mut self, item: &Stack) -> bool {
        if self
            .filters
            .iter()
            .flatten()
            .any(|entry| entry.same_item(item))
        {
            return false;
        }
        let Some(index) = self
            .filters
            .iter()
            .zip(&self.fluid_filters)
            .position(|(item, fluid)| item.is_none() && fluid.is_none())
        else {
            return false;
        };
        self.set_filter(index, Some(item))
    }

    pub fn set_filter(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let Some(slot) = self.filters.get_mut(index) else {
            return false;
        };
        let Some(item) = item else {
            return slot.take().is_some() | self.fluid_filters[index].take().is_some();
        };
        let Some(item) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        if slot.as_ref().is_some_and(|old| old.same_item(&item)) {
            return false;
        }
        *slot = Some(item);
        self.fluid_filters[index] = None;
        true
    }

    pub fn allows_fluid(&self, fluid: &Resource) -> bool {
        self.fluid_filters
            .iter()
            .flatten()
            .any(|entry| entry == fluid)
            == self.allowlist
    }

    pub fn set_ghost(
        &mut self,
        index: usize,
        item: Option<&Stack>,
        registry: Option<moddedmc_api::fluid_world::FluidRegistration>,
    ) -> bool {
        if let Some(fluid) = item.filter(|_| self.fluid_edit).and_then(|item| {
            fluid_storage::from_bucket(item).or_else(|| {
                if item.count != 1 || !item.same_item(&Stack::of(&item.id)?) {
                    return None;
                }
                Some(Resource::vanilla(&registry?.by_bucket(&item.id)?.source))
            })
        }) {
            let Some(slot) = self.fluid_filters.get_mut(index) else {
                return false;
            };
            let changed = slot.as_ref() != Some(&fluid);
            *slot = Some(fluid);
            return self.filters[index].take().is_some() || changed;
        }
        self.set_filter(index, item)
    }

    pub fn clear_filters(&mut self) -> bool {
        let items = std::mem::take(&mut self.filters);
        let fluids = std::mem::take(&mut self.fluid_filters);
        items.iter().any(Option::is_some) || fluids.iter().any(Option::is_some)
    }

    /// `UpgradeContainer.canPlaceItem`.
    #[cfg(test)]
    fn install(&mut self, upgrade: Upgrade) -> bool {
        Stack::of(upgrade.id()).is_some_and(|item| self.install_item(&item))
    }

    pub fn install_item(&mut self, item: &Stack) -> bool {
        let Some(upgrade) = Upgrade::from_item(&item.id) else {
            return false;
        };
        let installed = self
            .upgrades
            .iter()
            .filter(|u| u.id == upgrade.id())
            .count();
        if self.upgrades.len() >= UPGRADE_SLOTS || installed >= upgrade.max_amount() {
            return false;
        }
        let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(one);
        true
    }

    /// `ThrottledNetworkNodeTicker`: work every `20 - 2 * speed` ticks.
    pub fn work_tick_rate(&self) -> u64 {
        let speed = self
            .upgrades
            .iter()
            .filter(|u| u.id == Upgrade::Speed.id())
            .count() as u64;
        DEFAULT_WORK_TICK_RATE - speed * 2
    }

    /// `BlockBreakDestructorStrategyFactory`: a diamond pickaxe with the first upgrade
    /// of silk touch, fortune III, II, I.
    pub fn tool(&self) -> Option<Vec<u8>> {
        let enchantment = [
            Upgrade::SilkTouch,
            Upgrade::Fortune(3),
            Upgrade::Fortune(2),
            Upgrade::Fortune(1),
        ]
        .into_iter()
        .find(|upgrade| self.upgrades.iter().any(|u| u.id == upgrade.id()))
        .map(|upgrade| match upgrade {
            Upgrade::Fortune(level) => ("minecraft:fortune", level),
            _ => ("minecraft:silk_touch", 1),
        });
        let mut tool = Compound::from([
            (
                "id".into(),
                Value::String("minecraft:diamond_pickaxe".into()),
            ),
            ("count".into(), Value::Int(1)),
        ]);
        if let Some((id, level)) = enchantment {
            tool.insert(
                "components".into(),
                Value::Compound(Compound::from([(
                    "minecraft:enchantments".into(),
                    Value::Compound(Compound::from([(id.into(), Value::Int(level.into()))])),
                )])),
            );
        }
        fastnbt::to_bytes(&tool).ok()
    }
}

impl Settings for Destructor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let flag = |name: &str| match saved.get(name) {
            Some(Value::Byte(value)) => Some(*value != 0),
            _ => None,
        };
        let (Some(Value::List(filters)), Some(Value::List(upgrades))) =
            (saved.get("filters"), saved.get("upgrades"))
        else {
            return None;
        };
        if filters.len() > FILTER_SLOTS || upgrades.len() > UPGRADE_SLOTS {
            return None;
        }
        let mut decoded = Self {
            allowlist: flag("allow")?,
            filters: Default::default(),
            fluid_filters: Default::default(),
            fluid_edit: match saved.get("fluid_edit") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
            redstone: match saved.get("signal") {
                Some(Value::Byte(id)) => Redstone::from_id(*id)?,
                _ => return None,
            },
            pickup: flag("pickup")?,
            upgrades: Vec::with_capacity(upgrades.len()),
        };
        for (index, entry) in filters.iter().enumerate() {
            let Value::Compound(raw) = entry else {
                return None;
            };
            if raw.is_empty() {
                continue;
            }
            let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
            if item.count != 1 || !decoded.set_filter(index, Some(&item)) {
                return None;
            }
        }
        for entry in upgrades {
            let item = crate::upgrade::decode_installed(entry)?;
            if !decoded.install_item(&item) {
                return None;
            }
        }
        if let Some(raw) = saved.get("fluid_filters") {
            let Value::List(entries) = raw else {
                return None;
            };
            if entries.len() != FILTER_SLOTS {
                return None;
            }
            for (index, entry) in entries.iter().enumerate() {
                let Value::Compound(fields) = entry else {
                    return None;
                };
                if fields.is_empty() {
                    continue;
                }
                if decoded.filters[index].is_some() {
                    return None;
                }
                let mut records = fluid_storage::decode_records(&Value::List(vec![entry.clone()]))?;
                let record = records.pop()?;
                if record.amount != BUCKET {
                    return None;
                }
                decoded.fluid_filters[index] = Some(record.resource);
            }
        }
        Some(decoded)
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut fluids = Vec::with_capacity(FILTER_SLOTS);
        for (fluid, item) in self.fluid_filters.iter().zip(&self.filters) {
            let value = if let Some(resource) = fluid {
                if item.is_some() || !resource.valid() {
                    return None;
                }
                let Value::List(mut records) = fluid_storage::encode_records(&[Record {
                    resource: resource.clone(),
                    amount: BUCKET,
                }]) else {
                    return None;
                };
                records.pop()?
            } else {
                Value::Compound(Compound::new())
            };
            fluids.push(value);
        }
        let filters = self
            .filters
            .iter()
            .map(|item| {
                let Some(item) = item else {
                    return Value::Compound(Compound::new());
                };
                let mut fields = item.key.clone();
                fields.insert("count".into(), Value::Int(1));
                Value::Compound(fields)
            })
            .collect();
        let upgrades = self
            .upgrades
            .iter()
            .map(crate::upgrade::encode_installed)
            .collect();
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("allow".into(), Value::Byte(i8::from(self.allowlist))),
                ("signal".into(), Value::Byte(self.redstone.id())),
                ("pickup".into(), Value::Byte(i8::from(self.pickup))),
                ("filters".into(), Value::List(filters)),
                ("fluid_filters".into(), Value::List(fluids)),
                ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
                ("upgrades".into(), Value::List(upgrades)),
            ])),
        );
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Destructor> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Destructor) -> bool) -> bool {
    settings::update(world, site, change)
}

/// `DestructorNetworkNode.doWork`: break the block, drain a source, then pick up items.
pub fn work(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    face: u8,
    net: &Network,
    destructor: &Destructor,
) {
    let Some(target) = network::neighbor(site, face) else {
        return;
    };
    if break_block(api, world, target, net, destructor)
        || drain_source(api, world, target, face ^ 1, net, destructor)
    {
        return;
    }
    if destructor.pickup {
        pick_up(api, world, target, net, destructor);
    }
}

/// A source is indivisible: stage the full bucket across digital cells, then
/// commit the world drain and their exact replacements in one journal entry.
fn drain_source(
    api: Runtime,
    world: World<'_>,
    target: Pos,
    face: u8,
    net: &Network,
    destructor: &Destructor,
) -> bool {
    let Some(cell) = api.fluid_world.inspect(world, target) else {
        return false;
    };
    if !cell.source || !cell.liquid_block || cell.waterlogged {
        return false;
    }
    let Some(id) = cell.fluid else {
        return false;
    };
    let resource = Resource::vanilla(&id);
    if !destructor.allows_fluid(&resource) {
        return false;
    }
    let Some(targets) = storage_policy::targets(api, world, net, true) else {
        return false;
    };
    // The released NetworkNodeActor names its node by the Java class name.
    let Some(edits) = fluid_storage::prepare_bucket(
        world,
        &targets,
        &resource,
        true,
        Some("com.refinedmods.refinedstorage.common.constructordestructor.DestructorNetworkNode"),
    ) else {
        return false;
    };
    let participants: Vec<_> = edits
        .iter()
        .map(|cell| Participant {
            position: cell.site,
            expected: &cell.before,
            replacement: &cell.replacement,
        })
        .collect();
    if !api.mixed_fluid.compare(
        world,
        target,
        face,
        cell.state,
        None,
        &id,
        &[],
        1000,
        false,
        &participants,
    ) {
        return false;
    }
    if let Some(sound) = match id.as_str() {
        "minecraft:water" => Some("minecraft:item.bucket.fill"),
        "minecraft:lava" => Some("minecraft:item.bucket.fill_lava"),
        _ => None,
    } {
        api.effects.play_sound(
            world,
            center(target),
            sound,
            moddedmc_api::abi::SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
    api.effects
        .emit_game_event(world, "minecraft:fluid_pickup", center(target), None);
    true
}

/// `BlockBreakDestructorStrategy.apply`.
fn break_block(
    api: Runtime,
    world: World<'_>,
    target: Pos,
    net: &Network,
    destructor: &Destructor,
) -> bool {
    let mut state = [moddedmc_api::content::UNLOADED_STATE];
    if !world.read(&[target], &mut state) || state[0] == moddedmc_api::content::UNLOADED_STATE {
        return false;
    }
    // `getBlockAsItemStack` is empty for air and liquids, the source's fast exit.
    let Some(block) = api
        .content
        .block_item(state[0])
        .filter(|id| id != "minecraft:air")
        .and_then(|id| Stack::of(&id))
    else {
        return false;
    };
    if world.destroy_speed(target).is_none_or(|speed| speed < 0.0) || !destructor.allows(&block) {
        return false;
    }
    let Some(tool) = destructor.tool() else {
        return false;
    };
    let Some(drops) = world.block_drops_with_player_actor(target, &tool) else {
        return false;
    };
    let drops: Vec<Stack> = drops.iter().filter_map(|raw| Stack::parse(raw)).collect();
    if !network_accepts(api, world, net, &drops) || !world.destroy(target, false) {
        return false;
    }
    for drop in &drops {
        let stored = network_insert(api, world, net, drop);
        // The broken block may have been the network's own storage.
        if stored < drop.count
            && let Some(rest) = drop.with_count(drop.count - stored)
            && api
                .stacks
                .spawn(world, center(target), [0.0; 3], &rest)
                .is_none()
        {
            moddedmc_api::error("refinedstorage: Destructor drop could not be spawned");
        }
    }
    true
}

/// `ItemPickupDestructorStrategy.apply`: the item entities touching the target block.
fn pick_up(api: Runtime, world: World<'_>, target: Pos, net: &Network, destructor: &Destructor) {
    let min = [
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z),
    ];
    let max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
    for id in api.entities.entities_in(world, min, max, 0) {
        let Some(Some(raw)) = api.entities.with_entity(world, id, |entity| {
            let alive = entity.flags() & ENTITY_ALIVE != 0;
            let item = entity
                .view()
                .is_some_and(|view| view.kind & ENTITY_ITEM != 0);
            (alive && item)
                .then(|| api.stacks.entity_stack(entity))
                .flatten()
        }) else {
            continue;
        };
        let Some(stack) = Stack::parse(&raw) else {
            continue;
        };
        if !destructor.allows(&stack) {
            continue;
        }
        let stored = network_insert(api, world, net, &stack);
        if stored == 0 {
            continue;
        }
        let rest = stack.with_count(stack.count - stored).unwrap_or_default();
        let shrunk = api.entities.with_entity(world, id, |entity| {
            api.stacks.set_entity_stack(entity, &rest)
        });
        if shrunk != Some(true) {
            moddedmc_api::error("refinedstorage: Destructor picked up an item it could not remove");
        }
    }
}

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ghost_filters_preserve_positions_components_and_legacy_saves() {
        let plain = Stack::of("minecraft:diamond_sword").unwrap();
        let mut named = plain.key.clone();
        named.insert("count".into(), Value::Int(1));
        named.insert(
            "components".into(),
            Value::Compound(Compound::from([("minecraft:damage".into(), Value::Int(3))])),
        );
        let damaged = Stack::parse(&fastnbt::to_bytes(&named).unwrap()).unwrap();
        let mut state = Destructor {
            allowlist: true,
            ..Default::default()
        };
        assert!(state.set_filter(7, Some(&damaged)));
        assert!(state.set_filter(2, Some(&plain)));
        assert!(state.set_filter(2, None));
        assert!(state.allows(&damaged));
        assert!(!state.allows(&plain));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let loaded = Destructor::decode(&root).unwrap();
        assert!(loaded.filters[0].is_none());
        assert!(loaded.filters[2].is_none());
        assert!(loaded.filters[7].as_ref().unwrap().same_item(&damaged));
        assert!(loaded.allows(&damaged));
        let Value::Compound(saved) = root.get_mut(KEY).unwrap() else {
            panic!()
        };
        saved.insert("filters".into(), Value::List(vec![Value::Compound(named)]));
        let legacy = Destructor::decode(&root).unwrap();
        assert!(legacy.filters[0].as_ref().unwrap().same_item(&damaged));
        assert!(legacy.filters[7].is_none());
    }

    #[test]
    fn typed_fluid_ghosts_are_distinct_from_bucket_items_and_persist() {
        let mut state = Destructor {
            allowlist: true,
            ..Default::default()
        };
        let bucket = Stack::of("minecraft:water_bucket").unwrap();
        let water = Resource::vanilla("minecraft:water");
        let lava = Resource::vanilla("minecraft:lava");
        assert!(state.set_ghost(7, Some(&bucket), None));
        assert!(state.allows(&bucket));
        assert!(!state.allows_fluid(&water));
        state.fluid_edit = true;
        assert!(state.set_ghost(7, Some(&bucket), None));
        assert!(!state.allows(&bucket));
        assert!(state.allows_fluid(&water));
        assert!(!state.allows_fluid(&lava));
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut restored = Destructor::decode(&root).unwrap();
        assert_eq!(restored.fluid_filters[7], Some(water.clone()));
        assert!(restored.filters[7].is_none());
        assert!(restored.fluid_edit);
        assert!(restored.set_ghost(7, None, None));
        assert!(!restored.allows_fluid(&water));
        assert!(!restored.clear_filters());
    }

    #[test]
    fn redstone_modes_preserve_legacy_values_and_low() {
        for redstone in [Redstone::Ignore, Redstone::High, Redstone::Low] {
            let state = Destructor {
                redstone,
                ..Destructor::default()
            };
            let mut root = Compound::new();
            state.encode(&mut root).unwrap();
            assert_eq!(Destructor::decode(&root).unwrap().redstone, redstone);
        }
    }

    #[test]
    fn upgrades_follow_the_destination_limits_and_pick_the_tool() {
        let mut destructor = Destructor::default();
        assert!(destructor.install(Upgrade::Fortune(1)));
        assert!(!destructor.install(Upgrade::Fortune(1)));
        assert!(destructor.install(Upgrade::SilkTouch));
        assert!(destructor.install(Upgrade::Speed));
        assert!(destructor.install(Upgrade::Speed));
        assert!(!destructor.install(Upgrade::Speed), "four slots");
        assert_eq!(destructor.work_tick_rate(), 16);
        let tool: Compound = fastnbt::from_bytes(&destructor.tool().unwrap()).unwrap();
        let enchantments = match tool.get("components") {
            Some(Value::Compound(components)) => components.get("minecraft:enchantments"),
            _ => None,
        };
        // Silk touch wins over fortune, as the factory checks it first.
        assert!(matches!(
            enchantments,
            Some(Value::Compound(levels))
                if levels.len() == 1 && levels.contains_key("minecraft:silk_touch")
        ));
        let mut root = Compound::new();
        destructor.encode(&mut root).unwrap();
        let decoded = Destructor::decode(&root).unwrap();
        assert_eq!(decoded.upgrades.len(), destructor.upgrades.len());
        assert!(
            decoded
                .upgrades
                .iter()
                .zip(&destructor.upgrades)
                .all(|(a, b)| a.same_item(b))
        );
    }
}
