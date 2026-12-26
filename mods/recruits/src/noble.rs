//! Noble hire trades from RecruitsHireTradesRegistry.java and VillagerNobleEntity.java.
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Command,
    abi::Pos,
    commands::{Argument, Commands, Node},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    interaction::{UseMob, UseResult},
    mob_ai::goal_phase,
    tick_count, world_points,
};

use crate::{
    CONTENT, ENTITIES, MOB_AI, MOBS, ai,
    model::{CLASSES, Class, Order, Recruit},
    units,
};

pub(crate) const OFFERS: u64 = 905;
pub(crate) const SELECT: u64 = 906;
pub(crate) const SELECT_GROUP: u64 = 907;
const ADMIN_ADD: u64 = 1280;
const ADMIN_REMOVE: u64 = 1281;
const ADMIN_REFRESH: u64 = 1282;
const ADMIN_LEVEL: u64 = 1283;
const TYPES: [&str; 4] = ["infantry", "infantry2", "ranged", "ranged2"];
const TRADE_CLASSES: usize = CLASSES.len();

pub(crate) fn stock_roll(world: Option<World<'_>>) -> u32 {
    2 + world.and_then(|world| world.random_int(3)).unwrap_or(1) as u32
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Trader {
    kind: u8,
    level: u8,
    progress: u8,
    stock: [u32; TRADE_CLASSES],
    maximum: [u32; TRADE_CLASSES],
    restock: u16,
    sleep_cooldown: u16,
    pub(crate) home_bed: Option<Pos>,
}

fn index(class: Class) -> usize {
    CLASSES.iter().position(|c| *c == class).unwrap_or(0)
}

fn required_level(kind: u8, class: Class) -> Option<u8> {
    match (kind, class) {
        (0..=3, Class::Recruit)
        | (0 | 1, Class::Shieldman)
        | (2, Class::Bowman)
        | (3, Class::Crossbowman) => Some(1),
        (0, Class::Horseman) | (1, Class::Scout) | (2, Class::Nomad) | (3, Class::Shieldman) => {
            Some(2)
        }
        (0, Class::Captain | Class::PatrolLeader)
        | (1, Class::SiegeEngineer | Class::Messenger)
        | (2 | 3, Class::Messenger | Class::Scout) => Some(3),
        _ => None,
    }
}

fn price(class: Class) -> u16 {
    match class {
        Class::Captain | Class::PatrolLeader => 64,
        _ => crate::config::hire_cost(class),
    }
}

impl Trader {
    const LEGACY_SIZE: usize = 5 + 2 * TRADE_CLASSES;
    const STOCK_SIZE: usize = 5 + 8 * TRADE_CLASSES;
    const TIMED_SIZE: usize = Self::STOCK_SIZE + 2;
    const HOME_BED: u8 = 0x20;
    const SLEEP_COOLDOWN: u8 = 0x40;
    const EXTENDED: u8 = 0x80;

    pub(crate) fn encoded_size(first: u8) -> usize {
        if first & Self::HOME_BED != 0 {
            Self::TIMED_SIZE + 12
        } else if first & Self::SLEEP_COOLDOWN != 0 {
            Self::TIMED_SIZE
        } else if first & Self::EXTENDED != 0 {
            Self::STOCK_SIZE
        } else {
            Self::LEGACY_SIZE
        }
    }

    fn new(kind: u8, roll: impl FnMut() -> u32) -> Self {
        let mut value = Self {
            kind,
            level: 1,
            progress: 0,
            stock: [0; TRADE_CLASSES],
            maximum: [0; TRADE_CLASSES],
            restock: 600,
            sleep_cooldown: 0,
            home_bed: None,
        };
        value.unlock(roll);
        value
    }

    fn unlock(&mut self, mut roll: impl FnMut() -> u32) {
        for (i, class) in CLASSES.into_iter().enumerate() {
            if required_level(self.kind, class) == Some(self.level) && self.maximum[i] == 0 {
                let n = roll();
                self.stock[i] = n;
                self.maximum[i] = n;
            }
        }
    }

    fn buy(&mut self, class: Class, roll: impl FnMut() -> u32) -> bool {
        let i = index(class);
        if self.stock[i] == 0 {
            return false;
        }
        self.stock[i] -= 1;
        self.add_progress(15, roll);
        true
    }

    pub(crate) fn add_progress(&mut self, amount: u8, mut roll: impl FnMut() -> u32) {
        if self.level == 5 {
            self.progress = 100;
        } else {
            self.progress += amount;
            if self.progress >= 100 {
                self.progress -= 100;
                self.level += 1;
                for capacity in &mut self.maximum {
                    if *capacity > 0 {
                        *capacity = capacity.saturating_add(roll()).min(i32::MAX as u32);
                    }
                }
                self.unlock(roll);
            }
        }
    }

    fn advance(&mut self) {
        self.restock = self.restock.saturating_sub(1);
        self.sleep_cooldown = self.sleep_cooldown.saturating_sub(1);
        if self.restock == 0 {
            self.restock = 600;
            self.sleep_cooldown = 60;
            for (n, max) in self.stock.iter_mut().zip(self.maximum) {
                *n = n.saturating_add(1).min(max);
            }
        }
    }

    fn sleep_restock(&mut self, mut roll: impl FnMut() -> u32) {
        if self.sleep_cooldown != 0 {
            return;
        }
        self.sleep_cooldown = 60;
        for (stock, max) in self.stock.iter_mut().zip(self.maximum) {
            if max != 0 {
                *stock = stock.saturating_add(roll()).min(max);
            }
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        let home = if self.home_bed.is_some() {
            Self::HOME_BED
        } else {
            0
        };
        out.extend_from_slice(&[
            self.kind | Self::EXTENDED | Self::SLEEP_COOLDOWN | home,
            self.level,
            self.progress,
        ]);
        out.extend_from_slice(&self.restock.to_le_bytes());
        for count in self.stock.iter().chain(&self.maximum) {
            out.extend_from_slice(&count.to_le_bytes());
        }
        out.extend_from_slice(&self.sleep_cooldown.to_le_bytes());
        if let Some(home) = self.home_bed {
            for coordinate in [home.x, home.y, home.z] {
                out.extend_from_slice(&coordinate.to_le_bytes());
            }
        }
    }

    pub(crate) fn decode(raw: &[u8]) -> Option<Self> {
        let [kind, level, progress, ..] = raw else {
            return None;
        };
        if raw.len() != Self::encoded_size(*kind) {
            return None;
        }
        let extended = kind & Self::EXTENDED != 0;
        let timed = kind & Self::SLEEP_COOLDOWN != 0;
        let has_home = kind & Self::HOME_BED != 0;
        let kind = kind & !(Self::EXTENDED | Self::SLEEP_COOLDOWN | Self::HOME_BED);
        let home_bed = if has_home {
            let [x, y, z] = raw[Self::TIMED_SIZE..].as_chunks::<4>().0 else {
                return None;
            };
            Some(Pos {
                x: i32::from_le_bytes(*x),
                y: i32::from_le_bytes(*y),
                z: i32::from_le_bytes(*z),
            })
        } else {
            None
        };
        let restock = u16::from_le_bytes(raw[3..5].try_into().ok()?);
        let sleep_cooldown = if timed {
            u16::from_le_bytes(raw[Self::STOCK_SIZE..Self::TIMED_SIZE].try_into().ok()?)
        } else {
            // Older records inferred the sleep cooldown from the same timer.
            restock.saturating_sub(540)
        };
        if kind >= 4
            || (timed && !extended)
            || (has_home && !timed)
            || !(1..=5).contains(level)
            || *progress > 100
            || (*level < 5 && *progress == 100)
            || restock == 0
            || restock > 600
            || sleep_cooldown > 60
        {
            return None;
        }
        let mut counts = [0u32; 2 * TRADE_CLASSES];
        if extended {
            for (count, bytes) in counts
                .iter_mut()
                .zip(raw[5..Self::STOCK_SIZE].as_chunks::<4>().0)
            {
                *count = u32::from_le_bytes(*bytes);
            }
        } else {
            for (count, byte) in counts.iter_mut().zip(&raw[5..]) {
                *count = u32::from(*byte);
            }
        }
        let stock: [u32; TRADE_CLASSES] = counts[..TRADE_CLASSES].try_into().ok()?;
        let maximum: [u32; TRADE_CLASSES] = counts[TRADE_CLASSES..].try_into().ok()?;
        for (i, class) in CLASSES.into_iter().enumerate() {
            if stock[i] > maximum[i]
                || maximum[i] > i32::MAX as u32
                || (maximum[i] > 0 && !registered_trade(class))
            {
                return None;
            }
        }
        Some(Self {
            kind,
            level: *level,
            progress: *progress,
            stock,
            maximum,
            restock,
            sleep_cooldown,
            home_bed,
        })
    }

    fn set_offer(&mut self, class: Class, maximum: u32) -> bool {
        if !registered_trade(class) || maximum == 0 || maximum > i32::MAX as u32 {
            return false;
        }
        let slot = index(class);
        self.maximum[slot] = maximum;
        self.stock[slot] = maximum;
        true
    }

    fn remove_offer(&mut self, class: Class) -> bool {
        let slot = index(class);
        if self.maximum[slot] == 0 {
            return false;
        }
        self.maximum[slot] = 0;
        self.stock[slot] = 0;
        true
    }

    fn offers(&self) -> String {
        let mut result = format!(
            "Noble {} (level {}, {}/100):",
            TYPES[usize::from(self.kind)],
            self.level,
            self.progress
        );
        for (i, class) in CLASSES.into_iter().enumerate() {
            if self.maximum[i] > 0 {
                use std::fmt::Write as _;
                let _ = write!(
                    result,
                    " {}: {} {} ({}/{} available);",
                    class.profile().id,
                    price(class),
                    units::hire_currency(),
                    self.stock[i],
                    self.maximum[i]
                );
            }
        }
        result
    }
}

fn registered_trade(class: Class) -> bool {
    (0..4).any(|kind| required_level(kind, class).is_some())
}

pub(crate) fn register_admin(nodes: &mut Vec<Node<'static>>, root: u32) {
    let parent = nodes.len() as u32;
    nodes.push(Node {
        parent: Some(root),
        name: "nobleVillagerManager",
        argument: Argument::Literal,
        tag: None,
    });
    for (name, tag, args) in [
        (
            "addNobleTrade",
            ADMIN_ADD,
            &["Resource", "MaxUses", "VillagerNoble"][..],
        ),
        (
            "removeNobleTrade",
            ADMIN_REMOVE,
            &["Resource", "VillagerNoble"][..],
        ),
        ("refreshAllTrades", ADMIN_REFRESH, &["VillagerNoble"][..]),
        ("levelup", ADMIN_LEVEL, &["VillagerNoble"][..]),
    ] {
        let mut p = nodes.len() as u32;
        nodes.push(Node {
            parent: Some(parent),
            name,
            argument: Argument::Literal,
            tag: None,
        });
        for (i, &name) in args.iter().enumerate() {
            let next = nodes.len() as u32;
            nodes.push(Node {
                parent: Some(p),
                name,
                argument: match name {
                    "Resource" => Argument::String,
                    "MaxUses" => Argument::Integer {
                        min: 1,
                        max: i32::MAX,
                    },
                    _ => Argument::Entity,
                },
                tag: (i + 1 == args.len()).then_some(tag),
            });
            p = next;
        }
    }
}

pub(crate) fn handles_admin(tag: u64) -> bool {
    (ADMIN_ADD..=ADMIN_LEVEL).contains(&tag)
}

pub(crate) fn admin_command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let Some(mobs) = MOBS.get() else {
        return 0;
    };
    let class = commands.string(&command, "Resource").and_then(|name| {
        let id = if name.contains(':') {
            name
        } else {
            format!("recruits:{name}")
        };
        Class::from_id(&id)
    });
    let maximum = commands
        .integer(&command, "MaxUses")
        .and_then(|n| u32::try_from(n).ok());
    let mut changed = false;
    let selected = commands.select(
        &command,
        "VillagerNoble",
        Argument::Entity,
        |world, mob, _| {
            if mobs.kind(mob) != Some(Class::Noble.profile().id) || mob.flags() & ENTITY_ALIVE == 0
            {
                return;
            }
            let Some(mut state) = ai::state(mob) else {
                return;
            };
            if state.owner.is_some() || !initialize(world, mob, &mut state) {
                return;
            }
            let Some(trader) = state.noble.as_mut() else {
                return;
            };
            let accepted = match tag {
                ADMIN_ADD => class
                    .zip(maximum)
                    .is_some_and(|(class, maximum)| trader.set_offer(class, maximum)),
                ADMIN_REMOVE => class.is_some_and(|class| trader.remove_offer(class)),
                ADMIN_REFRESH => {
                    trader.stock = trader.maximum;
                    true
                }
                ADMIN_LEVEL => {
                    trader.add_progress(100, || stock_roll(Some(world)));
                    true
                }
                _ => false,
            };
            changed = accepted && mobs.set_state(mob, &state.encode());
        },
    );
    command.reply(if selected && changed {
        "Noble trades updated"
    } else {
        "Select a living noble and a valid registered trade"
    });
    i32::from(selected && changed)
}

pub(crate) fn new_trader(world: World<'_>) -> Option<Trader> {
    let kind = world.random_int(TYPES.len() as i32)?;
    Some(Trader::new(kind as u8, || stock_roll(Some(world))))
}

fn initialize(world: World<'_>, mob: Entity<'_>, state: &mut Recruit) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    if state.noble.is_none() {
        let Some(trader) = new_trader(world) else {
            return false;
        };
        state.noble = Some(trader);
        return mobs.set_state(mob, &state.encode());
    }
    true
}

// RestGoal.java searches a half-open 50 by 13 by 50 box around the support block.
fn bed_in_range(origin: Pos, bed: Pos) -> bool {
    (-25..25).contains(&(bed.x - origin.x))
        && (-3..10).contains(&(bed.y - origin.y))
        && (-25..25).contains(&(bed.z - origin.z))
}

fn bed_center(bed: Pos) -> [f64; 3] {
    [
        f64::from(bed.x) + 0.5,
        f64::from(bed.y),
        f64::from(bed.z) + 0.5,
    ]
}

fn free_bed(world: World<'_>, bed: Pos) -> bool {
    static STATES: OnceLock<Vec<u32>> = OnceLock::new();
    let Some(content) = CONTENT.get() else {
        return false;
    };
    let states = STATES.get_or_init(|| {
        let colors = [
            "white",
            "orange",
            "magenta",
            "light_blue",
            "yellow",
            "lime",
            "pink",
            "gray",
            "light_gray",
            "cyan",
            "purple",
            "blue",
            "brown",
            "green",
            "red",
            "black",
        ];
        let mut states: Vec<_> = colors
            .into_iter()
            .flat_map(|color| ["north", "south", "west", "east"].map(|facing| (color, facing)))
            .filter_map(|(color, facing)| {
                content.state(&format!(
                    "minecraft:{color}_bed[facing={facing},occupied=false,part=head]"
                ))
            })
            .collect();
        states.sort_unstable();
        states
    });
    let mut state = [moddedmc_api::abi::UNLOADED_STATE];
    world.read(&[bed], &mut state) && states.binary_search(&state[0]).is_ok()
}

enum RestProgress {
    Approaching(Pos),
    Sleeping(u8),
}

static BEDS: LazyLock<Mutex<HashMap<i32, RestProgress>>> = LazyLock::new(Mutex::default);

pub(crate) fn clear_bed(id: i32) {
    BEDS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&id);
}

fn tick_sleep(mob: Entity<'_>, state: &Recruit) {
    let Some(mobs) = MOBS.get() else {
        return;
    };
    // RestGoal.java heals 0.0025 HP and restores 0.0025 morale per sleeping tick.
    if mobs
        .health(mob)
        .is_some_and(|(current, maximum)| current < maximum)
    {
        let _ = mobs.heal(mob, 0.0025);
    }
    if state.morale_value() >= 60.0 {
        return;
    }
    let morale_point_due = {
        let mut beds = BEDS.lock().unwrap_or_else(PoisonError::into_inner);
        let progress = beds.entry(mob.id()).or_insert(RestProgress::Sleeping(0));
        let RestProgress::Sleeping(ticks) = progress else {
            return;
        };
        *ticks = (*ticks + 1) % 100;
        *ticks == 0
    };
    if morale_point_due {
        let mut next = state.clone();
        next.adjust_morale(1);
        let _ = mobs.set_state(mob, &next.encode());
    }
}

// RestGoal.canRest: nobles keep their own nighttime routine. A normal
// recruit needs either an injury or low morale, even on an explicit order.
fn can_rest(state: &Recruit, night: bool, injured: impl FnOnce() -> bool) -> bool {
    if state.class == Class::Noble {
        return state.owner.is_none() && night;
    }
    (state.rest_requested || night)
        && state.order == Order::Wander
        && state.mission.is_none()
        && state.route.is_none()
        && state.move_target.is_none()
        && (state.morale_value() < 45.0 || injured())
}

pub(crate) static ORDERED_REST: OnceLock<moddedmc_api::mob_ai::OrderedBedRest> = OnceLock::new();

fn ordered_rest_eligible(state: &Recruit, targeted: bool, injured: bool) -> bool {
    state.class != Class::Noble
        && state.owner.is_some()
        && state.rest_requested
        && state.army_leader.is_none()
        && !targeted
        && can_rest(state, false, || injured)
}

pub(crate) struct RecruitOrderedRest;

impl moddedmc_api::mob_ai::OrderedBedPolicy for RecruitOrderedRest {
    fn permits(world: World<'_>, mob: Entity<'_>) -> bool {
        let (Some(state), Some(ai), Some(mobs)) =
            (units::read_state(mob), MOB_AI.get(), MOBS.get())
        else {
            return false;
        };
        world.day_time().is_some_and(|time| !time.fixed_time)
            && ordered_rest_eligible(
                &state,
                ai.target(mob).is_some(),
                mobs.health(mob).is_some_and(|(hp, max)| hp < max),
            )
    }
}

fn finish_request(mob: Entity<'_>, state: &Recruit) {
    if state.rest_requested {
        let mut next = state.clone();
        next.rest_requested = false;
        let _ = units::write_state(mob, &next);
    }
}

pub(crate) fn rest(phase: u32, world: World<'_>, mob: Entity<'_>, state: &Recruit) -> bool {
    let (Some(mobs), Some(ai)) = (MOBS.get(), MOB_AI.get()) else {
        return false;
    };
    let id = mob.id();
    match phase {
        goal_phase::STOP => {
            clear_bed(id);
            ai.stop(mob);
            if mobs.mob_sleeping(mob) == Some(true) {
                let _ = mobs.stop_bed_sleep(mob);
            }
            finish_request(mob, state);
            false
        }
        goal_phase::CAN_START | goal_phase::CONTINUE => {
            if phase == goal_phase::CAN_START && !ai::idle_start_due(tick_count(), id) {
                return false;
            }
            let night = world.day_time().is_some_and(|time| {
                !time.fixed_time && (13000..23000).contains(&time.ticks.rem_euclid(24000))
            });
            can_rest(state, night, || {
                mobs.health(mob)
                    .is_some_and(|(current, maximum)| current < maximum)
            }) && ai.target(mob).is_none()
        }
        goal_phase::TICK => {
            match mobs.mob_sleeping(mob) {
                Some(true) => {
                    tick_sleep(mob, state);
                    return false;
                }
                Some(false) if tick_count().wrapping_add(id as u64).is_multiple_of(20) => {}
                _ => return false,
            }
            let Some(view) = mob.view() else {
                return false;
            };
            let here = view.position;
            let previous = BEDS
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&id)
                .and_then(|progress| match progress {
                    RestProgress::Approaching(bed) => Some(*bed),
                    RestProgress::Sleeping(_) => None,
                });
            // Prefer the owner's explicit policy, including at night. If it is
            // unavailable, old hosts retain their ordinary nighttime rest.
            let start_bed = |bed: Pos| {
                (state.rest_requested && ORDERED_REST.get().is_some_and(|api| api.start(mob, bed)))
                    || mobs.start_bed_sleep(mob, bed)
            };
            let waiting_for_night = |bed: Pos| {
                state.rest_requested
                    && ai::distance_squared(here, bed.center()) < 4.0
                    && world.day_time().is_some_and(|time| {
                        !time.fixed_time && !(13000..23000).contains(&time.ticks.rem_euclid(24000))
                    })
            };
            if let Some(bed) = previous
                && free_bed(world, bed)
            {
                if start_bed(bed) {
                    clear_bed(id);
                    restock_after_sleep(world, mob, state.clone());
                    return false;
                }
                if ai.navigating(mob) || waiting_for_night(bed) {
                    return false;
                }
            }
            clear_bed(id);
            ai.stop(mob);
            let [x, y, z] = here.map(|v| v.floor() as i32);
            let origin = Pos { x, y: y - 1, z };
            let Some(mut candidates) = world_points::require()
                .ok()
                .and_then(|points| points.points(world, "minecraft:home", origin, 37))
            else {
                return false;
            };
            candidates.retain(|&bed| Some(bed) != previous && bed_in_range(origin, bed));
            // The Java goal pops the farthest bed from its sorted stack first.
            candidates.sort_unstable_by(|&a, &b| {
                ai::distance_squared(here, bed_center(b))
                    .total_cmp(&ai::distance_squared(here, bed_center(a)))
            });
            let home = state.noble.as_ref().and_then(|trader| trader.home_bed);
            let preferred = home.filter(|&bed| Some(bed) != previous && bed_in_range(origin, bed));
            for bed in preferred
                .into_iter()
                .chain(candidates.into_iter().filter(|&bed| Some(bed) != home))
            {
                if !free_bed(world, bed) {
                    continue;
                }
                if start_bed(bed) {
                    restock_after_sleep(world, mob, state.clone());
                    return false;
                }
                let target = bed_center(bed);
                if waiting_for_night(bed)
                    || (ai::distance_squared(here, target) >= 2.25
                        && ai.navigation_reaches(mob, target, 1.5) == Some(true)
                        && ai.walk_to(mob, target, 1.0))
                {
                    let _ = ai.look_at(mob, [target[0], target[1] + 1.0, target[2]]);
                    BEDS.lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .insert(id, RestProgress::Approaching(bed));
                    return false;
                }
            }
            // No reachable free bed: do not leave a daylight order latched
            // forever or walk back into a bed just taken by someone else.
            finish_request(mob, state);
            false
        }
        _ => false,
    }
}

fn restock_after_sleep(world: World<'_>, mob: Entity<'_>, mut state: Recruit) {
    if state.class == Class::Noble
        && initialize(world, mob, &mut state)
        && let Some(trader) = state.noble.as_mut()
        && let Some(mobs) = MOBS.get()
    {
        trader
            .sleep_restock(|| 1 + world.random_int(3).unwrap_or((tick_count() % 3) as i32) as u32);
        let _ = mobs.set_state(mob, &state.encode());
    }
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>, mut state: Recruit) {
    if initialize(world, mob, &mut state)
        && let Some(trader) = state.noble.as_mut()
        && let Some(mobs) = MOBS.get()
    {
        trader.advance();
        let _ = mobs.set_state(mob, &state.encode());
    }
}

#[derive(Clone, Copy)]
struct Selection {
    merchant: [u8; 16],
    class: Class,
    group: units::NobleGroup,
    expires: u64,
}
type Selections = Mutex<HashMap<[u8; 16], Selection>>;
static SELECTIONS: OnceLock<Selections> = OnceLock::new();

pub(crate) fn command(tag: u64, command: Command<'_>, commands: Commands) -> i32 {
    let (Some(player), Some(mobs), Some(entities)) = (command.player, MOBS.get(), ENTITIES.get())
    else {
        return 0;
    };
    let mut merchant = None;
    if !commands.select(&command, "recruit", Argument::Entity, |_, e, _| {
        merchant = mobs.uuid(e);
    }) {
        return 0;
    }
    let Some(merchant) = merchant else {
        return 0;
    };
    let selected = if matches!(tag, SELECT | SELECT_GROUP) {
        let Some(name) = commands.string(&command, "class") else {
            return 0;
        };
        let id = if name.contains(':') {
            name
        } else {
            format!("recruits:{name}")
        };
        let Some(class) = Class::from_id(&id) else {
            command.reply("Unknown recruit class");
            return 0;
        };
        Some(class)
    } else {
        None
    };
    let group = units::NobleGroup(if tag == SELECT_GROUP {
        let Some(color) = commands
            .string(&command, "color")
            .and_then(|color| units::banner_color(&format!("minecraft:{color}_banner")))
        else {
            command.reply("Choose a valid banner color");
            return 0;
        };
        Some(color)
    } else {
        None
    });
    let result = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let id = mobs.by_uuid(world, &merchant)?;
            let center = sender.view()?.position;
            entities
                .with_entity(world, id, |mob| {
                    let mut state = ai::state(mob)?;
                    let position = mob.view()?.position;
                    if state.class != Class::Noble
                        || state.owner.is_some()
                        || mob.flags() & ENTITY_ALIVE == 0
                        || position
                            .into_iter()
                            .zip(center)
                            .map(|(a, b)| (a - b).powi(2))
                            .sum::<f64>()
                            > 32.0_f64.powi(2)
                        || !initialize(world, mob, &mut state)
                    {
                        return None;
                    }
                    if trade_embargoed(world, mob, owner) {
                        return Some("Faction embargo prevents trading with this noble".to_owned());
                    }
                    let trader = state.noble.as_ref()?;
                    if let Some(class) = selected {
                        Some(select_offer(owner, merchant, class, group, trader).to_owned())
                    } else {
                        Some(trader.offers())
                    }
                })
                .flatten()
        })
        .flatten();
    if let Some(message) = result {
        command.reply(&message);
        1
    } else {
        command.reply("Select a living noble within 32 blocks");
        0
    }
}

fn select_offer(
    owner: [u8; 16],
    merchant: [u8; 16],
    class: Class,
    group: units::NobleGroup,
    trader: &Trader,
) -> &'static str {
    if trader.stock[index(class)] == 0 {
        return "Offer unavailable or out of stock";
    }
    let Ok(mut map) = SELECTIONS.get_or_init(Default::default).lock() else {
        return "Recruitment unavailable";
    };
    let now = tick_count();
    map.retain(|_, value| value.expires > now);
    if map.len() >= 1024 && !map.contains_key(&owner) {
        return "Recruitment unavailable";
    }
    map.insert(
        owner,
        Selection {
            merchant,
            class,
            group,
            expires: now.saturating_add(1200),
        },
    );
    "Offer selected. Hold payment and right-click this noble within 60 seconds."
}

const OFFER_ACTION: &str = "recruits:offer/";

pub(crate) fn menu_click(player: moddedmc_api::Player<'_>, action: &str) {
    let Some((merchant, class)) = action
        .strip_prefix(OFFER_ACTION)
        .and_then(|s| s.split_once('/'))
    else {
        return;
    };
    let (Some(merchant), Ok(class)) = (crate::unit_counts::parse_id(merchant), class.parse::<u8>())
    else {
        return;
    };
    let (Some(class), Some(mobs), Some(entities)) =
        (Class::deserialize(class), MOBS.get(), ENTITIES.get())
    else {
        return;
    };
    let message = player
        .with_entity_context(|world, sender| {
            let owner = mobs.uuid(sender)?;
            let id = mobs.by_uuid(world, &merchant)?;
            let center = sender.view()?.position;
            entities
                .with_entity(world, id, |mob| {
                    let mut state = ai::state(mob)?;
                    let position = mob.view()?.position;
                    if state.class != Class::Noble
                        || state.owner.is_some()
                        || mob.flags() & ENTITY_ALIVE == 0
                        || position
                            .into_iter()
                            .zip(center)
                            .map(|(a, b)| (a - b).powi(2))
                            .sum::<f64>()
                            > 32_f64.powi(2)
                        || !initialize(world, mob, &mut state)
                    {
                        return None;
                    }
                    if trade_embargoed(world, mob, owner) {
                        return Some("Faction embargo prevents trading with this noble");
                    }
                    let trader = state.noble.as_ref()?;
                    Some(select_offer(
                        owner,
                        merchant,
                        class,
                        units::NobleGroup(None),
                        trader,
                    ))
                })
                .flatten()
        })
        .flatten();
    player.send_message(message.unwrap_or("Move within 32 blocks of the noble to recruit."));
}

fn show_offers(player: moddedmc_api::Player<'_>, merchant: [u8; 16], trader: &Trader) {
    let merchant = crate::unit_counts::id(merchant);
    let mut buttons: Vec<_> = CLASSES
        .into_iter()
        .filter(|class| trader.stock[index(*class)] != 0)
        .map(|class| moddedmc_api::MenuButton {
            label: format!(
                "{} ? {} {}",
                class.profile().id.trim_start_matches("recruits:"),
                price(class),
                units::hire_currency().trim_start_matches("minecraft:")
            ),
            tooltip: format!("{} available", trader.stock[index(class)]),
            action: format!("{OFFER_ACTION}{merchant}/{}", class.serialized()),
        })
        .collect();
    buttons.push(moddedmc_api::MenuButton {
        label: "Close".into(),
        tooltip: String::new(),
        action: "recruits:close".into(),
    });
    player.show_menu(&moddedmc_api::Menu {
        title: "Recruitment".into(),
        body: trader.offers(),
        buttons,
    });
}

fn trade_embargoed(
    world: moddedmc_api::content::World<'_>,
    mob: Entity<'_>,
    owner: [u8; 16],
) -> bool {
    MOBS.get()
        .and_then(|mobs| mobs.team(mob))
        .is_some_and(|team| {
            crate::factions::load(world).is_none_or(|factions| factions.embargoed(&team, owner))
        })
}

pub(crate) fn interact(
    ctx: &mut UseMob<'_>,
    mob: Entity<'_>,
    player: Entity<'_>,
    mut state: Recruit,
    held: Option<&str>,
) -> UseResult {
    let Some(mobs) = MOBS.get() else {
        return UseResult::Fail;
    };
    let (Some(owner), Some(merchant), Some(view)) = (mobs.uuid(player), mobs.uuid(mob), mob.view())
    else {
        return UseResult::Fail;
    };
    if !initialize(ctx.world, mob, &mut state) {
        return UseResult::Fail;
    }
    if trade_embargoed(ctx.world, mob, owner) {
        let _ = mobs.message(
            player,
            "Faction embargo prevents trading with this noble",
            true,
        );
        return UseResult::Success;
    }
    let Some(trader) = state.noble.as_ref() else {
        return UseResult::Fail;
    };
    let selection = SELECTIONS
        .get_or_init(Default::default)
        .lock()
        .ok()
        .and_then(|map| map.get(&owner).copied())
        .filter(|s| s.merchant == merchant && s.expires > tick_count());
    let Some(selection) = selection else {
        if let Some(viewer) = player.as_player() {
            show_offers(viewer, merchant, trader);
        } else {
            let _ = mobs.message(player, &trader.offers(), false);
        }
        return UseResult::Success;
    };
    let class = selection.class;
    let cost = u32::from(price(class));
    let currency = units::hire_currency();
    if !ctx.creative && cost > 0 && held != Some(currency) {
        let _ = mobs.message(player, &format!("Need {cost} {currency}"), true);
        return UseResult::Success;
    }
    let source = if crate::config::noble_needs_villagers() {
        let Some(source) = units::eligible_villager(ctx.world, view.position, mob.id(), 32., 3)
        else {
            let _ = mobs.message(
                player,
                "Need at least three loaded adult unmounted villagers within 32 blocks",
                true,
            );
            return UseResult::Success;
        };
        Some(source)
    } else {
        None
    };
    let Some(expected) = mobs
        .state(mob)
        .filter(|bytes| Recruit::decode(bytes).as_ref() == Some(&state))
    else {
        return UseResult::Fail;
    };
    if !state
        .noble
        .as_mut()
        .is_some_and(|trader| trader.buy(class, || stock_roll(Some(ctx.world))))
    {
        let _ = mobs.message(player, "Offer sold out", true);
        return UseResult::Success;
    }
    if !units::journal_noble_hire(
        ctx,
        player,
        class,
        owner,
        source,
        selection.group,
        cost,
        moddedmc_api::native_entity::PayloadEdit {
            expected: &expected,
            replacement: &state.encode(),
        },
    ) {
        return UseResult::Fail;
    }
    if let Ok(mut map) = SELECTIONS.get_or_init(Default::default).lock() {
        map.remove(&owner);
    }
    let _ = mobs.message(
        player,
        &format!("Noble hired {} for {cost} {currency}", class.profile().id),
        false,
    );
    UseResult::Success
}

#[cfg(test)]
mod rest_tests {
    use super::*;

    #[test]
    fn ordered_rest_checks_the_actual_owner_order_target_need_and_role() {
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        state.rest_requested = true;
        assert!(!ordered_rest_eligible(&state, false, true));
        state.owner = Some([1; 16]);
        assert!(ordered_rest_eligible(&state, false, true));
        assert!(!ordered_rest_eligible(&state, true, true));
        state.morale = 45;
        assert!(!ordered_rest_eligible(&state, false, false));
        state.adjust_morale(-1);
        assert!(ordered_rest_eligible(&state, false, false));
        state.order = Order::Hold;
        assert!(!ordered_rest_eligible(&state, false, true));
        state.order = Order::Wander;
        state.move_target = Some([3; 3]);
        assert!(!ordered_rest_eligible(&state, false, true));
        state.move_target = None;
        state.army_leader = Some(([4; 16], 2));
        assert!(!ordered_rest_eligible(&state, false, true));
        state.army_leader = None;
        state.mission = Some(crate::special::Mission::Scout { seconds: 4 });
        assert!(!ordered_rest_eligible(&state, false, true));
        state.mission = None;
        state.rest_requested = false;
        assert!(!ordered_rest_eligible(&state, false, true));
        state.rest_requested = true;
        assert!(!state.transfer([2; 16], [3; 16]));
        assert!(ordered_rest_eligible(&state, false, true));
        assert!(state.transfer([1; 16], [3; 16]));
        assert!(!ordered_rest_eligible(&state, false, true));
        assert!(!state.rest_requested);
        state.rest_requested = true;
        state.order = Order::Wander;
        state.class = Class::Noble;
        assert!(!ordered_rest_eligible(&state, false, true));
    }

    #[test]
    fn sleep_requires_a_need_and_free_orders_except_for_nobles() {
        let mut state = Recruit::new(Class::Recruit, [0.; 3]);
        assert!(!can_rest(&state, false, || true));
        assert!(!can_rest(&state, true, || false));
        assert!(can_rest(&state, true, || true));
        state.rest_requested = true;
        assert!(!can_rest(&state, false, || false));
        assert!(can_rest(&state, false, || true));
        state.morale = 45;
        assert!(!can_rest(&state, false, || false));
        state.adjust_morale(-1);
        assert!(can_rest(&state, false, || false));
        state.order = Order::Hold;
        assert!(!can_rest(&state, true, || true));
        let noble = Recruit::new(Class::Noble, [0.; 3]);
        assert!(can_rest(&noble, true, || false));
        assert!(!can_rest(&noble, false, || true));
    }
}
