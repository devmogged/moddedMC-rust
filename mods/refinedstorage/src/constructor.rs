//! v3.2.1 Constructor configuration, scheduling and digital item-drop strategy.
//! Placement, fluids and fireworks need the host's native placement operation.
use crate::{
    Runtime, decorated, indicator,
    network::{self, Network},
    player_storage,
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
    transfer::Filters,
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::{EntitySnapshot, UNLOADED_STATE, World},
    interaction::{BlockUseResult, PlayerWillDestroy, UseBlock},
    inventory_menu::{Action, Control},
};

const KEY: &str = "refinedstorage_constructor";
const SCHEDULE: u64 = 1870;
const DROP: u64 = 1871;
pub const AUTOCRAFTING_UPGRADE: &str = "refinedstorage:autocrafting_upgrade";
const SPEED: &str = "refinedstorage:speed_upgrade";
const STACK: &str = "refinedstorage:stack_upgrade";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Scheduling {
    #[default]
    Default,
    RoundRobin,
    Random,
}

impl Scheduling {
    pub(crate) fn next(self) -> Self {
        match self {
            Self::Default => Self::RoundRobin,
            Self::RoundRobin => Self::Random,
            Self::Random => Self::Default,
        }
    }
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::RoundRobin => "Round robin",
            Self::Random => "Random",
        }
    }
    pub(crate) fn from_id(id: i8) -> Option<Self> {
        match id {
            0 => Some(Self::Default),
            1 => Some(Self::RoundRobin),
            2 => Some(Self::Random),
            _ => None,
        }
    }

    /// The released scheduler scans only the suffix for round robin and
    /// advances the original index, not the successful task's index.
    pub(crate) fn execute(
        self,
        index: &mut usize,
        count: usize,
        mut seed: u64,
        mut run: impl FnMut(usize) -> bool,
    ) -> bool {
        if count == 0 {
            return false;
        }
        let success = match self {
            Self::Default => (0..count).any(&mut run),
            Self::RoundRobin => (*index % count..count).any(&mut run),
            Self::Random => {
                let mut order: Vec<_> = (0..count).collect();
                for end in (1..order.len()).rev() {
                    seed = seed.wrapping_add(0x9e3779b97f4a7c15);
                    let mut value = seed;
                    value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
                    value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
                    value ^= value >> 31;
                    order.swap(end, (value % (end as u64 + 1)) as usize);
                }
                order.into_iter().any(run)
            }
        };
        if self == Self::RoundRobin {
            *index = if success {
                (*index % count + 1) % count
            } else {
                0
            };
        }
        success
    }
}

#[derive(Clone, Debug, Default)]
pub struct Constructor {
    pub filters: Filters,
    pub upgrades: Vec<Stack>,
    pub redstone: Redstone,
    pub fuzzy: bool,
    pub drop_items: bool,
    pub scheduling: Scheduling,
    pub index: usize,
}

impl Constructor {
    pub fn install_item(&mut self, item: &Stack) -> bool {
        let limit = match item.id.as_str() {
            SPEED => 4,
            STACK | AUTOCRAFTING_UPGRADE => 1,
            _ => return false,
        };
        if self.upgrades.len() == 4
            || self.upgrades.iter().filter(|u| u.id == item.id).count() >= limit
        {
            return false;
        }
        let Some(one) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.upgrades.push(one);
        true
    }
    pub fn work_tick_rate(&self) -> u64 {
        20 - 2 * self.upgrades.iter().filter(|u| u.id == SPEED).count() as u64
    }
    fn quota(&self) -> u32 {
        if self.upgrades.iter().any(|u| u.id == STACK) {
            64
        } else {
            1
        }
    }
    /// Default and random stop at the first success. Round robin scans only
    /// the suffix from its persisted index, increments the *old* index on
    /// success, and resets on failure, as in the released Java implementation.
    fn execute(&mut self, seed: u64, mut run: impl FnMut(&Stack) -> bool) -> bool {
        let tasks: Vec<_> = self.filters.iter().flatten().collect();
        self.scheduling
            .execute(&mut self.index, tasks.len(), seed, |i| run(tasks[i]))
    }
}

impl Settings for Constructor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let flag = |key| match raw.get(key)? {
            Value::Byte(0) => Some(false),
            Value::Byte(1) => Some(true),
            _ => None,
        };
        let (
            Value::Byte(signal),
            Value::Byte(scheduling),
            Value::Int(index),
            Value::List(filters),
            Value::List(upgrades),
        ) = (
            raw.get("signal")?,
            raw.get("schedule")?,
            raw.get("index")?,
            raw.get("filters")?,
            raw.get("upgrades")?,
        )
        else {
            return None;
        };
        let mut state = Self {
            redstone: Redstone::from_id(*signal)?,
            fuzzy: flag("fuzzy")?,
            drop_items: flag("drop")?,
            scheduling: Scheduling::from_id(*scheduling)?,
            index: usize::try_from(*index).ok()?,
            filters: Filters::decode(filters)?,
            upgrades: Vec::new(),
        };
        for entry in upgrades {
            let item = crate::upgrade::decode_installed(entry)?;
            if !state.install_item(&item) {
                return None;
            }
        }
        Some(state)
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("signal".into(), Value::Byte(self.redstone.id())),
                ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
                ("drop".into(), Value::Byte(i8::from(self.drop_items))),
                ("schedule".into(), Value::Byte(self.scheduling as i8)),
                ("index".into(), Value::Int(i32::try_from(self.index).ok()?)),
                ("filters".into(), Value::List(self.filters.encode())),
                (
                    "upgrades".into(),
                    Value::List(
                        self.upgrades
                            .iter()
                            .map(crate::upgrade::encode_installed)
                            .collect(),
                    ),
                ),
            ])),
        );
        Some(())
    }
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if matches!(item.id.as_str(), SPEED | STACK | AUTOCRAFTING_UPGRADE) {
            let prepared = settings::prepare::<Constructor, _>(ctx.world, ctx.position, |state| {
                state.install_item(item).then_some(())
            });
            let installed = prepared.is_some_and(|(before, bytes, ())| {
                player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
            });
            ctx.action_bar(if installed {
                "Constructor upgrade installed"
            } else {
                "No room for upgrade or inventory changed"
            });
            return BlockUseResult::Success;
        }
        return BlockUseResult::TryEmptyHand;
    }
    let _ = crate::show(player, ctx.world, ctx.position, 0, crate::Opened::AtBlock);
    BlockUseResult::Success
}

pub fn render(
    world: World<'_>,
    site: Pos,
    slots: &mut [Option<Vec<u8>>],
    controls: &mut Vec<Control>,
) -> Option<String> {
    let state = settings::load::<Constructor>(world, site)?;
    for (index, item) in state.filters.iter().enumerate() {
        slots[index] = item.as_ref().and_then(|item| item.with_count(1));
        controls.push(Control {
            slot: index as u8,
            tag: crate::REMOVE_FILTER + index as u64,
        });
    }
    for (index, item) in state.upgrades.iter().enumerate() {
        slots[18 + index] = Some(item.raw.clone());
        controls.push(Control {
            slot: (18 + index) as u8,
            tag: crate::REMOVE_UPGRADE + index as u64,
        });
    }
    for (slot, tag, icon, label) in [
        (45, SCHEDULE, "minecraft:clock", state.scheduling.name()),
        (
            47,
            DROP,
            "minecraft:dropper",
            if state.drop_items {
                "Drop items"
            } else {
                "Place resources"
            },
        ),
        (
            49,
            crate::PORT_POWER,
            state.redstone.icon(),
            state.redstone.name(),
        ),
        (
            51,
            crate::PORT_FUZZY,
            "minecraft:gray_dye",
            if state.fuzzy {
                "Fuzzy: On"
            } else {
                "Fuzzy: Off"
            },
        ),
    ] {
        slots[slot] = Stack::of(icon).and_then(|item| decorated(&item, Some(label), &[], false));
        controls.push(Control {
            slot: slot as u8,
            tag,
        });
    }
    slots[53] = indicator("minecraft:barrier");
    controls.push(Control {
        slot: 53,
        tag: crate::PORT_CLEAR,
    });
    Some("Constructor".into())
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if (crate::REMOVE_FILTER..crate::REMOVE_FILTER + 9).contains(&ctx.tag) {
        let Some(item) = crate::cursor_ghost(&api, ctx) else {
            return false;
        };
        return settings::update::<Constructor>(ctx.world, site, |state| {
            state
                .filters
                .set((ctx.tag - crate::REMOVE_FILTER) as usize, item.as_ref())
        });
    }
    if (crate::REMOVE_UPGRADE..crate::REMOVE_UPGRADE + 4).contains(&ctx.tag) {
        let edit = settings::prepare::<Constructor, _>(ctx.world, site, |state| {
            let index = (ctx.tag - crate::REMOVE_UPGRADE) as usize;
            (index < state.upgrades.len()).then(|| state.upgrades.remove(index))
        });
        return edit.is_some_and(|(before, bytes, item)| {
            player_storage::receive(
                api,
                &ctx.player,
                ctx.world,
                site,
                &before,
                &bytes,
                &item.raw,
            )
        });
    }
    settings::update::<Constructor>(ctx.world, site, |state| {
        match ctx.tag {
            SCHEDULE => {
                state.scheduling = state.scheduling.next();
                state.index = 0;
            }
            DROP => state.drop_items = !state.drop_items,
            crate::PORT_POWER => state.redstone = state.redstone.next(),
            crate::PORT_FUZZY => state.fuzzy = !state.fuzzy,
            crate::PORT_CLEAR => return state.filters.clear(),
            _ => return false,
        }
        true
    })
}

pub fn drop_upgrades(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    let Some((before, bytes, items)) =
        settings::prepare::<Constructor, _>(ctx.world, ctx.position, |state| {
            (!state.upgrades.is_empty()).then(|| std::mem::take(&mut state.upgrades))
        })
    else {
        return;
    };
    if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
        return;
    }
    for item in items {
        if api
            .stacks
            .spawn(ctx.world, center(ctx.position), [0.0, 0.05, 0.0], &item.raw)
            .is_none()
            && !settings::update::<Constructor>(ctx.world, ctx.position, |state| {
                state.install_item(&item)
            })
        {
            moddedmc_api::error("refinedstorage: Constructor upgrade drop and recovery failed");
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

/// The constructor calls vanilla DefaultDispenseItemBehavior.spawnItem with
/// spread 6, using the incoming direction and the center of its target cell.
struct DispenseMotion {
    position: [f64; 3],
    direction: [f64; 3],
    seed: u64,
}

impl DispenseMotion {
    fn new(site: Pos, target: Pos, seed: u64) -> Self {
        let direction = [
            f64::from(site.x) - f64::from(target.x),
            f64::from(site.y) - f64::from(target.y),
            f64::from(site.z) - f64::from(target.z),
        ];
        let mut position = center(target);
        if direction[1] < 0.0 {
            position[1] -= 0.05;
        }
        position[1] -= if direction[1] != 0.0 { 0.125 } else { 0.15625 };
        Self {
            position,
            direction,
            seed,
        }
    }

    fn next(&mut self) -> [f64; 3] {
        // SplitMix64 samples independent uniform values without another crate
        // or a global RNG lock. The source uses the world's RandomSource;
        // the distribution is identical, not its particular seeded sequence.
        let seed = &mut self.seed;
        dispense_velocity(self.direction, || {
            *seed = seed.wrapping_add(0x9e3779b97f4a7c15);
            let mut value = *seed;
            value = (value ^ (value >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
            value = (value ^ (value >> 27)).wrapping_mul(0x94d049bb133111eb);
            value ^= value >> 31;
            (value >> 11) as f64 / ((1u64 << 53) as f64)
        })
    }
}

fn dispense_velocity(direction: [f64; 3], mut uniform: impl FnMut() -> f64) -> [f64; 3] {
    let speed = uniform() * 0.1 + 0.2;
    let mut triangle = |mode| mode + 0.0172275 * 6.0 * (uniform() - uniform());
    [
        triangle(direction[0] * speed),
        triangle(0.2),
        triangle(direction[2] * speed),
    ]
}

/// Each accepted digital extraction owns the exact stack until it becomes
/// an entity. A rejected spawn restores the guarded preimage. This does not
/// claim cross-owner crash atomicity or support external storage.
fn dispense(
    api: Runtime,
    world: World<'_>,
    net: &Network,
    motion: &mut DispenseMotion,
    filter: &Stack,
    quota: u32,
) -> bool {
    let Some(sources) = storage_policy::targets(api, world, net, false) else {
        return false;
    };
    let mut remaining = quota;
    for source in sources {
        if remaining == 0 {
            break;
        }
        let Some((before, bytes, moved)) = source.prepare_move(world, filter, remaining, false)
        else {
            continue;
        };
        let Some(raw) = filter.with_count(moved.accepted) else {
            continue;
        };
        if !world.compare_entity(source.site, &before, &bytes) {
            break;
        }
        let velocity = motion.next();
        if api
            .stacks
            .spawn(world, motion.position, velocity, &raw)
            .is_none()
        {
            let after = EntitySnapshot {
                state: before.state,
                incarnation: before.incarnation,
                nbt: bytes,
            };
            if !world.compare_entity(source.site, &after, &before.nbt) {
                moddedmc_api::error(
                    "refinedstorage: Constructor spawn failed and extraction could not be restored",
                );
            }
            break;
        }
        remaining -= moved.accepted;
    }
    remaining < quota
}

/// The Constructor's autocrafting upgrade asks for one missing resource,
/// not the stack-upgrade quota. An existing live task suffices.
fn ensure_one(api: Runtime, world: World<'_>, site: Pos, net: &Network, filter: &Stack) {
    let resource = crate::autocrafting::Item(filter.clone());
    let Some(stored) = (crate::Digital { api, world, net }).stored() else {
        return;
    };
    if stored.get(&resource) > 0 {
        return;
    }
    for provider in crate::autocrafters(net) {
        let Some(state) = crate::autocrafting::load(world, provider) else {
            return;
        };
        if state.tasks.iter().any(|task| {
            !task.cancelled
                && task.state != crate::task::TaskState::Completed
                && task.resource == resource
        }) {
            return;
        }
    }
    // The same released calculator used by a Grid request chooses the
    // provider and persists the task before the Constructor can retry it.
    let _ = crate::request::start(api, world, site, filter, 1);
}

pub fn work(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    face: u8,
    net: &Network,
    mut state: Constructor,
    now: u64,
) {
    if !state.drop_items || !net.external.is_empty() {
        return;
    }
    let Some(target) = network::neighbor(site, face) else {
        return;
    };
    let mut loaded = [UNLOADED_STATE];
    if !world.read(&[target], &mut loaded) || loaded[0] == UNLOADED_STATE {
        return;
    }
    let quota = state.quota();
    let autocraft = state.upgrades.iter().any(|u| u.id == AUTOCRAFTING_UPGRADE);
    let index = state.index;
    let seed =
        now ^ (site.x as u64).rotate_left(17) ^ (site.z as u64).rotate_left(39) ^ site.y as u64;
    let mut motion = DispenseMotion::new(site, target, seed ^ 0x4b60_04e2_f00d_2259);
    state.execute(seed, |filter| {
        if dispense(api, world, net, &mut motion, filter, quota) {
            true
        } else {
            if autocraft {
                ensure_one(api, world, site, net, filter);
            }
            false
        }
    });
    if index != state.index {
        settings::update::<Constructor>(world, site, |current| {
            if current.scheduling != Scheduling::RoundRobin || current.index != index {
                return false;
            }
            current.index = state.index;
            true
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dispense_uses_vanilla_position_and_triangular_velocity_on_every_axis() {
        let site = Pos {
            x: 10,
            y: 80,
            z: -20,
        };
        for face in 0..6 {
            let target = network::neighbor(site, face).unwrap();
            let mut motion = DispenseMotion::new(site, target, 42);
            let expected_y = f64::from(target.y)
                + match face {
                    1 => 0.325, // Incoming down: 0.45 - 0.125
                    0 => 0.375, // Incoming up: 0.5 - 0.125
                    _ => 0.34375,
                };
            assert!((motion.position[1] - expected_y).abs() < 1e-12);
            let center = dispense_velocity(motion.direction, || 0.5);
            assert_eq!(
                center,
                [motion.direction[0] * 0.25, 0.2, motion.direction[2] * 0.25]
            );
            let mut distinct = false;
            for _ in 0..64 {
                let velocity = motion.next();
                distinct |= velocity != center;
                assert!((velocity[1] - 0.2).abs() <= 0.0172275 * 6.0);
                for axis in [0, 2] {
                    assert!((velocity[axis] - center[axis]).abs() <= 0.153365);
                }
            }
            assert!(distinct);
        }
        let mut samples = [0.5, 0.75, 0.25, 0.0, 0.5, 0.25, 0.75].into_iter();
        let actual = dispense_velocity([1.0, 0.0, 0.0], || samples.next().unwrap());
        let deviation = 0.0172275 * 6.0 * 0.5;
        assert_eq!(actual, [0.25 + deviation, 0.2 - deviation, -deviation]);
    }

    #[test]
    fn released_scheduling_and_upgrade_limits_survive_restart() {
        let mut state = Constructor::default();
        let diamond = Stack::of("minecraft:diamond").unwrap();
        let emerald = Stack::of("minecraft:emerald").unwrap();
        assert!(state.filters.set(0, Some(&diamond)));
        assert!(state.filters.set(7, Some(&emerald)));
        assert!(state.install_item(&Stack::of(SPEED).unwrap()));
        assert!(state.install_item(&Stack::of(STACK).unwrap()));
        assert!(!state.install_item(&Stack::of(STACK).unwrap()));
        assert!(state.install_item(&Stack::of(AUTOCRAFTING_UPGRADE).unwrap()));
        assert!(!state.install_item(&Stack::of(AUTOCRAFTING_UPGRADE).unwrap()));
        assert_eq!(state.work_tick_rate(), 18);
        assert_eq!(state.quota(), 64);
        state.scheduling = Scheduling::RoundRobin;
        state.drop_items = true;
        assert!(state.execute(0, |item| item.same_item(&emerald)));
        assert_eq!(state.index, 1);
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut state = Constructor::decode(&root).unwrap();
        assert!(state.drop_items);
        assert_eq!(state.index, 1);
        assert!(!state.execute(0, |item| item.same_item(&diamond)));
        assert_eq!(state.index, 0);
        assert!(state.execute(0, |item| item.same_item(&diamond)));
        assert_eq!(state.index, 1);
    }
}
