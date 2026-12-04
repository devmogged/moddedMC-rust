//! Noble hire trades from RecruitsHireTradesRegistry.java and VillagerNobleEntity.java.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    Command,
    abi::Pos,
    commands::{Argument, Commands},
    content::World,
    entities::{ENTITY_ALIVE, Entity},
    interaction::{UseMob, UseResult},
    tick_count,
};

use crate::{
    ENTITIES, MOB_AI, MOBS, ai,
    model::{CLASSES, Class, Recruit},
    units,
};

pub(crate) const OFFERS: u64 = 905;
pub(crate) const SELECT: u64 = 906;
pub(crate) const SELECT_GROUP: u64 = 907;
const TYPES: [&str; 4] = ["infantry", "infantry2", "ranged", "ranged2"];
const TRADE_CLASSES: usize = CLASSES.len();

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Trader {
    kind: u8,
    level: u8,
    progress: u8,
    stock: [u8; TRADE_CLASSES],
    maximum: [u8; TRADE_CLASSES],
    restock: u16,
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
    pub(crate) const SIZE: usize = 5 + 2 * TRADE_CLASSES;

    fn new(kind: u8) -> Self {
        let mut value = Self {
            kind,
            level: 1,
            progress: 0,
            stock: [0; TRADE_CLASSES],
            maximum: [0; TRADE_CLASSES],
            restock: 600,
        };
        value.unlock();
        value
    }

    fn unlock(&mut self) {
        for (i, class) in CLASSES.into_iter().enumerate() {
            if required_level(self.kind, class) == Some(self.level) {
                // Stable initial quantity in the upstream random 2–4 range.
                let n = 2 + ((i + usize::from(self.kind) + usize::from(self.level)) % 3) as u8;
                self.stock[i] = n;
                self.maximum[i] = n;
            }
        }
    }

    fn buy(&mut self, class: Class) -> bool {
        let i = index(class);
        if self.stock[i] == 0 {
            return false;
        }
        self.stock[i] -= 1;
        self.add_progress(15);
        true
    }

    pub(crate) fn add_progress(&mut self, amount: u8) {
        if self.level == 5 {
            self.progress = 100;
        } else {
            self.progress += amount;
            if self.progress >= 100 {
                self.progress -= 100;
                self.level += 1;
                for (i, n) in self.maximum.iter_mut().enumerate() {
                    if *n > 0 {
                        *n += 2 + ((i + usize::from(self.level)) % 3) as u8;
                    }
                }
                self.unlock();
            }
        }
    }

    fn advance(&mut self) {
        self.restock = self.restock.saturating_sub(1);
        if self.restock == 0 {
            self.restock = 600;
            for (n, max) in self.stock.iter_mut().zip(self.maximum) {
                *n = n.saturating_add(1).min(max);
            }
        }
    }

    fn sleep_restock(&mut self, seed: u64) {
        if self.restock > 540 {
            return;
        }
        self.restock = 600;
        for (i, (stock, max)) in self.stock.iter_mut().zip(self.maximum).enumerate() {
            let count = 1 + (seed.wrapping_add(i as u64) % 3) as u8;
            *stock = stock.saturating_add(count).min(max);
        }
    }

    pub(crate) fn encode(&self, out: &mut Vec<u8>) {
        out.extend_from_slice(&[self.kind, self.level, self.progress]);
        out.extend_from_slice(&self.restock.to_le_bytes());
        out.extend_from_slice(&self.stock);
        out.extend_from_slice(&self.maximum);
    }

    pub(crate) fn decode(raw: &[u8]) -> Option<Self> {
        if raw.len() != Self::SIZE {
            return None;
        }
        let [kind, level, progress, ..] = raw else {
            return None;
        };
        let restock = u16::from_le_bytes(raw[3..5].try_into().ok()?);
        if *kind >= 4
            || !(1..=5).contains(level)
            || *progress > 100
            || (*level < 5 && *progress == 100)
            || restock == 0
            || restock > 600
        {
            return None;
        }
        let stock: [u8; TRADE_CLASSES] = raw[5..5 + TRADE_CLASSES].try_into().ok()?;
        let maximum: [u8; TRADE_CLASSES] = raw[5 + TRADE_CLASSES..].try_into().ok()?;
        for (i, class) in CLASSES.into_iter().enumerate() {
            let unlocked = required_level(*kind, class).is_some_and(|l| l <= *level);
            if stock[i] > maximum[i] || maximum[i] > 20 || unlocked != (maximum[i] > 0) {
                return None;
            }
        }
        Some(Self {
            kind: *kind,
            level: *level,
            progress: *progress,
            stock,
            maximum,
            restock,
        })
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

fn initialize(mob: Entity<'_>, state: &mut Recruit) -> bool {
    let Some(mobs) = MOBS.get() else {
        return false;
    };
    if state.noble.is_none() {
        let Some(uuid) = mobs.uuid(mob) else {
            return false;
        };
        state.noble = Some(Trader::new(uuid[15] % 4));
        return mobs.set_state(mob, &state.encode());
    }
    true
}

fn try_sleep(world: World<'_>, mob: Entity<'_>) -> Option<bool> {
    let mobs = MOBS.get()?;
    let time = world.day_time()?;
    if time.fixed_time
        || !(13000..23000).contains(&time.ticks.rem_euclid(24000))
        || MOB_AI.get()?.target(mob).is_some()
        || mobs.mob_sleeping(mob)?
    {
        return Some(false);
    }
    let [x, y, z] = mob.view()?.position.map(|v| v.floor() as i32);
    for dy in -1..=1 {
        for dx in -2..=2 {
            for dz in -2..=2 {
                if mobs.start_bed_sleep(
                    mob,
                    Pos {
                        x: x + dx,
                        y: y + dy,
                        z: z + dz,
                    },
                ) {
                    return Some(true);
                }
            }
        }
    }
    Some(false)
}

pub(crate) fn tick(world: World<'_>, mob: Entity<'_>, mut state: Recruit) {
    if !initialize(mob, &mut state) {
        return;
    }
    if let Some(trader) = state.noble.as_mut() {
        trader.advance();
        if try_sleep(world, mob) == Some(true) {
            trader.sleep_restock(tick_count());
        }
    }
    if let Some(mobs) = MOBS.get() {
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
    let result = player.with_entity_context(|world, sender| {
        let owner = mobs.uuid(sender)?;
        let id = mobs.by_uuid(world, &merchant)?;
        let center = sender.view()?.position;
        entities.with_entity(world, id, |mob| {
            let mut state = ai::state(mob)?;
            let position = mob.view()?.position;
            if state.class != Class::Noble || state.owner.is_some() || mob.flags() & ENTITY_ALIVE == 0
                || position.into_iter().zip(center).map(|(a,b)| (a-b).powi(2)).sum::<f64>() > 32.0_f64.powi(2)
                || !initialize(mob, &mut state) { return None; }
            if trade_embargoed(world, mob, owner) {
                return Some("Faction embargo prevents trading with this noble".to_owned());
            }
            let trader = state.noble.as_ref()?;
            if let Some(class) = selected {
                if trader.stock[index(class)] == 0 { return Some("Offer unavailable or out of stock".to_owned()); }
                let mut map = SELECTIONS.get_or_init(Default::default).lock().ok()?;
                let now = tick_count();
                map.retain(|_, value| value.expires > now);
                if map.len() >= 1024 && !map.contains_key(&owner) { return None; }
                map.insert(owner, Selection { merchant, class, group, expires: now.saturating_add(1200) });
                Some(format!("Selected {} for {} {}. Right-click this noble while holding payment within 60 seconds.", class.profile().id, price(class), units::hire_currency()))
            } else { Some(trader.offers()) }
        }).flatten()
    }).flatten();
    if let Some(message) = result {
        command.reply(&message);
        1
    } else {
        command.reply("Select a living noble within 32 blocks");
        0
    }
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
    if !initialize(mob, &mut state) {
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
        let _ = mobs.message(player, &trader.offers(), false);
        let _ = mobs.message(
            player,
            "Use /recruits noble <noble> select <class> then click with payment",
            false,
        );
        return UseResult::Success;
    };
    let class = selection.class;
    let cost = u32::from(price(class));
    let currency = units::hire_currency();
    if !ctx.creative && cost > 0 && (held != Some(currency) || ctx.stack.count() < cost) {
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
    let previous = state.clone();
    if !state.noble.as_mut().is_some_and(|trader| trader.buy(class))
        || !mobs.set_state(mob, &state.encode())
    {
        let _ = mobs.message(player, "Offer sold out", true);
        return UseResult::Success;
    }
    let hired = if let Some((source_id, source)) = source {
        units::convert_villager(
            ctx.world,
            class,
            owner,
            source_id,
            source,
            Some(selection.group),
        )
    } else {
        player.view().is_some_and(|v| {
            units::spawn_noble_hire(ctx.world, class, owner, v.position, selection.group)
        })
    };
    if !hired {
        let _ = mobs.set_state(mob, &previous.encode());
        return UseResult::Fail;
    }
    if !ctx.creative && cost > 0 {
        ctx.stack.shrink(cost);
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
mod tests {
    use super::*;

    #[test]
    fn progression_unlocks_stock_and_roundtrips() {
        let mut trader = Trader::new(1);
        assert!(!trader.buy(Class::Scout));
        for _ in 0..7 {
            trader.stock[index(Class::Recruit)] = 1;
            assert!(trader.buy(Class::Recruit));
        }
        assert_eq!(trader.level, 2);
        assert!(trader.buy(Class::Scout));
        trader.stock[index(Class::Recruit)] = 0;
        trader.restock = 1;
        trader.advance();
        assert_eq!(trader.stock[index(Class::Recruit)], 1);
        let mut noble = Recruit::new(Class::Noble, [0.; 3]);
        noble.noble = Some(trader);
        assert_eq!(Recruit::decode(&noble.encode()), Some(noble));
    }

    #[test]
    fn noble_recruit_xp_level_advances_trade_progress() {
        let mut noble = Recruit::new(Class::Noble, [0.; 3]);
        noble.noble = Some(Trader::new(0));
        for _ in 0..5 {
            assert!(noble.gain_xp(250, 250));
        }
        let trader = noble.noble.as_ref().unwrap();
        assert_eq!(trader.level, 2);
        assert_eq!(trader.progress, 0);
    }

    #[test]
    fn sleep_restock_respects_cooldown_and_capacity() {
        let mut trader = Trader::new(0);
        let slot = index(Class::Recruit);
        trader.stock[slot] = 0;
        trader.sleep_restock(1);
        assert_eq!(trader.stock[slot], 0);
        trader.restock = 540;
        trader.sleep_restock(1);
        let restored = trader.stock[slot];
        assert!((1..=3).contains(&restored));
        assert!(restored <= trader.maximum[slot]);
        trader.sleep_restock(2);
        assert_eq!(trader.stock[slot], restored);
    }
}
