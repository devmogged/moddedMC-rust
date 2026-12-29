//! The Destructor: `AbstractDestructorBlockEntity`, `DestructorNetworkNode` and its
//! strategies. It breaks the block it faces into the network with a diamond pickaxe
//! enchanted by its upgrade, and with item pickup on, inserts the item entities there.

use super::{Runtime, waiting_tasks};
use crate::{
    Role,
    bridge::{self, WiredGrid},
    fluid_storage::{
        self, BUCKET, Record, Resource,
        combined_banks::{Banks, MachinePayment},
    },
    item_exchange::ExternalSlots,
    network::{self, Network},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
    transfer::{self, Endpoint, Provider},
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    containers::{self, Container},
    content::{UNLOADED_STATE, World},
    entities::{ENTITY_ALIVE, ENTITY_ITEM},
    fluid_world::{self, LinkedNativeFluidCell, LinkedNativeSourceDrain},
    multi_entity_cas::Participant,
};

const KEY: &str = "refinedstorage_destructor";
const ACTOR: &str =
    "com.refinedmods.refinedstorage.common.constructordestructor.DestructorNetworkNode";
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

/// Charge the real Receiver link, harvest in the device's own world, then
/// deliver only what the exact owned storage still accepts. A late refusal
/// leaves the genuine unpaid loot where the block was broken.
pub fn work_receiver(api: Runtime, world: World<'_>, site: Pos, face: u8, config: &Destructor) {
    let Some(target) = network::neighbor(site, face) else {
        return;
    };
    if let Some((state, drops)) = harvest_drops(api, world, target, config)
        && world.entity_snapshot(target).is_none()
        && world.block_entity(target).is_none()
        && let Some(link) = with_linked(api, world, site, None, |destinations, link| {
            destinations.accepts(&drops).then_some(link)
        })
    {
        let mut observed = [UNLOADED_STATE];
        if world.read(&[target], &mut observed)
            && observed[0] == state
            && world.destroy(target, false)
        {
            for item in &drops {
                let paid = linked_credit(api, world, site, link, item, item.count);
                spill(api, world, target, item, item.count - paid);
            }
            return;
        }
    }
    if !drain_receiver(api, world, site, target, face ^ 1, config) && config.pickup {
        pickup_receiver(api, world, site, target, config);
    }
}

fn drain_receiver(
    api: Runtime,
    local: World<'_>,
    site: Pos,
    target: Pos,
    face: u8,
    config: &Destructor,
) -> bool {
    let Some(cell) = api
        .fluid_world
        .inspect(local, target)
        .filter(|cell| cell.source && cell.liquid_block && !cell.waterlogged)
    else {
        return false;
    };
    let Some(id) = cell.fluid else { return false };
    let resource = Resource::vanilla(&id);
    if !matches!(id.as_str(), "minecraft:water" | "minecraft:lava")
        || !config.allows_fluid(&resource)
    {
        return false;
    }
    let Ok(drain) = fluid_world::require_linked_machine_source_drain() else {
        return false;
    };
    let cohort = fluid_world::require_linked_machine_source_cohort().is_ok();
    let applied = bridge::with_receiver_fluid_machine(
        api,
        local,
        site,
        Role::Destructor,
        cohort,
        |remote, root, link| {
            let targets = storage_policy::targets(api, remote, root, true)?;
            if targets.iter().any(storage_policy::Target::is_interface)
                || transfer::external_connections(remote, root, true)
                    .iter()
                    .any(|(_, policy)| policy.can_insert)
            {
                return None;
            }
            if cohort && link.receiver_has_storage(api, local)? {
                let banks = Banks::owned(api, local, remote, root, link, true)?;
                match banks.pay_machine(
                    link,
                    site,
                    &resource,
                    LinkedNativeFluidCell {
                        position: target,
                        face,
                        expected_state: cell.state,
                        fluid: &id,
                        amount: BUCKET as u32,
                        insert: false,
                    },
                    ACTOR,
                ) {
                    MachinePayment::Paid => return Some(true),
                    MachinePayment::Refused => return Some(false),
                    MachinePayment::FarOnly => {}
                }
            }
            let edits = fluid_storage::BucketTargets::digital(targets).prepare(
                remote,
                &resource,
                true,
                Some(ACTOR),
            )?;
            let local_route = bridge::route_witnesses(local, [site, link.receiver_guard()])?;
            let remote_route = bridge::route_witnesses(remote, link.source_guards())?;
            let local_guards = bridge::route_participants(&local_route);
            let banks: Vec<_> = edits
                .iter()
                .map(|edit| Participant {
                    position: edit.site,
                    expected: &edit.before,
                    replacement: &edit.replacement,
                })
                .collect();
            let remote_cells = bridge::with_route(&banks, &remote_route);
            if 1 + local_guards.len() + remote_cells.len()
                > moddedmc_api::abi::MAX_MULTI_ENTITY_CAS_PARTICIPANTS
            {
                return None;
            }
            Some(drain.compare(
                local,
                LinkedNativeSourceDrain {
                    position: target,
                    face,
                    expected_state: cell.state,
                    fluid: &id,
                },
                &local_guards,
                remote,
                &remote_cells,
            ))
        },
    ) == Some(true);
    if applied {
        emit_source_drain(api, local, target, &id);
    }
    applied
}

fn with_linked<R>(
    api: Runtime,
    local: World<'_>,
    device: Pos,
    expected: Option<WiredGrid>,
    visit: impl FnOnce(&DropDestinations<'_>, WiredGrid) -> Option<R>,
) -> Option<R> {
    bridge::with_receiver_device(
        api,
        local,
        device,
        Role::Destructor,
        expected,
        |source, root, link| {
            // Do not bypass an unqualified physical inventory on the other side.
            if !root.external.is_empty() {
                return None;
            }
            let destinations = DropDestinations {
                api,
                world: source,
                net: root,
                digital: storage_policy::targets(api, source, root, true)?,
                external: Vec::new(),
            };
            (!destinations.digital.is_empty()).then(|| visit(&destinations, link))?
        },
    )
}

fn linked_credit(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    link: WiredGrid,
    item: &Stack,
    count: u32,
) -> u32 {
    with_linked(api, world, site, Some(link), |destinations, _| {
        Some(destinations.offer(item, count, false).0)
    })
    .unwrap_or(0)
}

fn pickup_receiver(api: Runtime, world: World<'_>, site: Pos, target: Pos, config: &Destructor) {
    let Ok(ground) = moddedmc_api::stacks::require_ground_entities() else {
        return;
    };
    let min = [
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z),
    ];
    for id in ground.query(world, min, min.map(|v| v + 1.0), false) {
        let Some(Some(raw)) = api
            .entities
            .with_entity(world, id, |entity| api.stacks.entity_stack(entity))
        else {
            continue;
        };
        let Some(item) = Stack::parse(&raw).filter(|item| config.allows(item)) else {
            continue;
        };
        let Some((count, link)) = with_linked(api, world, site, None, |destinations, link| {
            let count = destinations.offer(&item, item.count, true).0;
            (count != 0).then_some((count, link))
        }) else {
            continue;
        };
        // Claim the exact native entity preimage first. Another player or
        // collector can invalidate it without receiving a duplicate credit.
        if api.entities.with_entity(world, id, |entity| {
            ground.take_items(entity, &raw, count, true)
        }) != Some(true)
        {
            continue;
        }
        let paid = linked_credit(api, world, site, link, &item, count);
        spill(api, world, target, &item, count - paid);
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
    let Some(targets) = fluid_storage::BucketTargets::network(api, world, net, true) else {
        return false;
    };
    // The released NetworkNodeActor names its node by the Java class name.
    let Some(edits) = targets.prepare(world, &resource, true, Some(ACTOR)) else {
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
    emit_source_drain(api, world, target, &id);
    true
}

fn emit_source_drain(api: Runtime, world: World<'_>, target: Pos, id: &str) {
    if let Some(sound) = match id {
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
}

/// Current Root Storage output routes for harvest and loose-item pickup.
struct DropDestinations<'a> {
    api: Runtime,
    world: World<'a>,
    net: &'a Network,
    digital: Vec<storage_policy::Target>,
    external: Vec<(Endpoint, transfer::External)>,
}

impl<'a> DropDestinations<'a> {
    fn new(api: Runtime, world: World<'a>, net: &'a Network) -> Option<Self> {
        Some(Self {
            api,
            world,
            net,
            digital: storage_policy::targets(api, world, net, true)?,
            external: transfer::external_connections(world, net, true),
        })
    }

    fn accepts(&self, items: &[Stack]) -> bool {
        // Fabric 3.2.1 probes each loot stack with Action.SIMULATE against
        // unchanged Root Storage, then executes in the same order. When two
        // probes share the same remaining slot, the unpaid output stays on
        // the ground; a shared batch quote would refuse that real harvest.
        items
            .iter()
            .all(|item| self.offer(item, item.count, true).0 == item.count)
    }

    fn offer(&self, item: &Stack, amount: u32, simulate: bool) -> (u32, u32) {
        let mut remaining = amount;
        let mut stored = 0;
        let mut used = std::collections::HashSet::new();
        for provider in transfer::providers(&self.external, &self.digital, true) {
            if remaining == 0 {
                break;
            }
            let (paid, retained) = match provider {
                Provider::Physical(at, policy) if policy.permits_item(item, true) => {
                    if used.contains(&at.pos) {
                        continue;
                    }
                    let (owner, moved) = if self.world.entity_snapshot(at.pos).is_some() {
                        let moved = ExternalSlots::open_readonly(self.api, self.world, at)
                            .and_then(|slots| slots.retained_return(self.api, item, remaining))
                            .filter(|(_, before, after)| {
                                simulate || self.world.compare_entity(at.pos, before, after)
                            })
                            .map_or(0, |(count, _, _)| count);
                        (at.pos, moved)
                    } else {
                        let Some((owner, container)) =
                            native_drop_destination(self.api, self.world, at)
                        else {
                            continue;
                        };
                        if used.contains(&owner) {
                            continue;
                        }
                        let moved =
                            native_drop_offer(container, item, remaining, simulate).unwrap_or(0);
                        (owner, moved)
                    };
                    if moved > 0 {
                        used.insert(owner);
                    }
                    (moved, moved)
                }
                Provider::Digital(target) => {
                    let move_ = if simulate {
                        target
                            .prepare_move(self.world, item, remaining, true)
                            .map(|(_, _, moved)| moved)
                            .unwrap_or_default()
                    } else {
                        target.move_items(self.world, item, remaining, true)
                    };
                    (move_.accepted, move_.stored)
                }
                _ => continue,
            };
            remaining -= paid;
            stored += retained;
        }
        (amount - remaining, stored)
    }

    fn insert(&self, item: &Stack) -> u32 {
        let mut waiting = waiting_tasks(self.world, self.net);
        let key = crate::autocrafting::Resource::Item(item.clone());
        let claimed = waiting.as_mut().map_or(0, |waiting| {
            waiting.notify(&key, u64::from(item.count), |task, item, left| {
                task.before_insert(item, left)
            })
        });
        let claimed = u32::try_from(claimed).unwrap_or(item.count);
        let (accepted, stored) = self.offer(item, item.count - claimed, false);
        if let Some(mut waiting) = waiting {
            if stored > 0 {
                waiting.notify(&key, u64::from(stored), |task, item, left| {
                    task.after_insert(item, left)
                });
            }
            waiting.save(self.world);
        }
        claimed + accepted
    }
}

/// Resolve both-sided Chest aliases to the same actual inventory payment.
fn native_drop_destination<'w>(
    api: Runtime,
    world: World<'w>,
    endpoint: Endpoint,
) -> Option<(Pos, Container<'w>)> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[endpoint.pos], &mut state) {
        return None;
    }
    let description = api.content.describe_state(state[0])?;
    if !description.starts_with("minecraft:") {
        return None;
    }
    let paired = description.contains("type=left") || description.contains("type=right");
    let owner = if paired {
        containers::chest_pair(api.content, world, endpoint.pos, &description)?[0]
    } else {
        endpoint.pos
    };
    ExternalSlots::readable(api, world, endpoint)?;
    let container = api.containers.at(world, endpoint.pos, endpoint.face)?;
    if paired && container.slots()? != 54 {
        return None;
    }
    Some((owner, container))
}

fn native_drop_offer(
    container: Container<'_>,
    item: &Stack,
    amount: u32,
    simulate: bool,
) -> Option<u32> {
    let offered = crate::mixed_export::native_stack(item, amount)?;
    let rest = container.insert_stacked(&offered, simulate)?;
    if rest.is_empty() {
        return Some(amount);
    }
    let rest = Stack::parse(&rest)?;
    (rest.same_item(item) && rest.count <= amount).then_some(amount - rest.count)
}

/// `BlockBreakDestructorStrategy.apply`.
fn break_block(
    api: Runtime,
    world: World<'_>,
    target: Pos,
    net: &Network,
    destructor: &Destructor,
) -> bool {
    let Some((_, drops)) = harvest_drops(api, world, target, destructor) else {
        return false;
    };
    let Some(destinations) = DropDestinations::new(api, world, net) else {
        return false;
    };
    if !destinations.accepts(&drops) || !world.destroy(target, false) {
        return false;
    }
    for drop in &drops {
        let stored = destinations.insert(drop);
        // The broken block may have been the network's own storage.
        spill(api, world, target, drop, drop.count - stored);
    }
    true
}

fn harvest_drops(
    api: Runtime,
    world: World<'_>,
    target: Pos,
    destructor: &Destructor,
) -> Option<(u32, Vec<Stack>)> {
    let mut state = [UNLOADED_STATE];
    if !world.read(&[target], &mut state) || state[0] == UNLOADED_STATE {
        return None;
    }
    // The release skips air and liquids before touching its actual block loot.
    let block = api
        .content
        .block_item(state[0])
        .filter(|id| id != "minecraft:air")
        .and_then(|id| Stack::of(&id))?;
    if world.destroy_speed(target).is_none_or(|speed| speed < 0.0) || !destructor.allows(&block) {
        return None;
    }
    let tool = destructor.tool()?;
    let drops = world.block_drops_with_player_actor(target, &tool)?;
    Some((
        state[0],
        drops
            .iter()
            .map(|raw| Stack::parse(raw))
            .collect::<Option<Vec<_>>>()?,
    ))
}

fn spill(api: Runtime, world: World<'_>, target: Pos, item: &Stack, count: u32) {
    if let Some(rest) = item.with_count(count)
        && api
            .stacks
            .spawn(world, center(target), [0.0; 3], &rest)
            .is_none()
    {
        moddedmc_api::error("refinedstorage: Destructor drop could not be spawned");
    }
}

/// `ItemPickupDestructorStrategy.apply`: the item entities touching the target block.
fn pick_up(api: Runtime, world: World<'_>, target: Pos, net: &Network, destructor: &Destructor) {
    let min = [
        f64::from(target.x),
        f64::from(target.y),
        f64::from(target.z),
    ];
    let max = [min[0] + 1.0, min[1] + 1.0, min[2] + 1.0];
    let mut destinations = None;
    for id in api.entities.entities_matching(
        world,
        min,
        max,
        0,
        moddedmc_api::entities::ENTITY_HANGING
            | moddedmc_api::entities::ENTITY_PUSH_IGNORED
            | moddedmc_api::entities::ENTITY_IS_PLAYER,
    ) {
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
        if destinations.is_none() {
            destinations = DropDestinations::new(api, world, net);
        }
        let Some(destinations) = &destinations else {
            return;
        };
        let stored = destinations.insert(&stack);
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
    pos.center()
}
