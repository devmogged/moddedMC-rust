//! Released Storage Monitor settings and exact item transfers. The stock
//! menu provides withdrawal controls until the host supports block attack.
use crate::{
    Runtime, graph, network_insert_debit, player_storage,
    security_manager::{self, Permission},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::{self, Redstone},
};
use fastnbt::Value;
use moddedmc_api::{Player, Pos, content::World, interaction::UseBlock};

const KEY: &str = "refinedstorage_storage_monitor";
pub const WITHDRAW_STACK: u64 = 1800;
pub const WITHDRAW_ONE: u64 = 1801;
pub const FUZZY: u64 = 1802;
pub const REDSTONE: u64 = 1803;

#[derive(Clone, Debug, Default)]
pub struct Monitor {
    pub filter: Option<Stack>,
    pub fuzzy: bool,
    pub redstone: Redstone,
}

impl Monitor {
    pub fn enabled(&self, world: World<'_>, site: Pos) -> bool {
        self.redstone.active(world.has_neighbor_signal(site))
    }

    pub fn set_filter(&mut self, item: Option<&Stack>) -> bool {
        let next = match item {
            Some(item) => match item.with_count(1).and_then(|raw| Stack::parse(&raw)) {
                Some(item) => Some(item),
                None => return false,
            },
            None => None,
        };
        if match (&self.filter, &next) {
            (Some(a), Some(b)) => a.same_item(b),
            (None, None) => true,
            _ => false,
        } {
            return false;
        }
        self.filter = next;
        true
    }

    pub fn accepts(&self, item: &Stack) -> bool {
        // Fuzzy mode changes the displayed total, not the transfer resource.
        self.filter
            .as_ref()
            .is_some_and(|filter| filter.same_item(item))
    }
}

impl Settings for Monitor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let filter = match saved.get("filter") {
            None => None,
            Some(Value::Compound(raw)) => {
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                Some((item.count == 1).then_some(item)?)
            }
            _ => return None,
        };
        Some(Self {
            filter,
            fuzzy: match saved.get("fuzzy") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
            redstone: match saved.get("redstone") {
                None => Redstone::Ignore,
                Some(Value::Byte(id)) => Redstone::from_id(*id)?,
                _ => return None,
            },
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut saved = Compound::from([
            ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
            ("redstone".into(), Value::Byte(self.redstone.id())),
        ]);
        if let Some(filter) = &self.filter {
            let mut fields = filter.key.clone();
            fields.insert("count".into(), Value::Int(1));
            saved.insert("filter".into(), Value::Compound(fields));
        }
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Monitor> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Monitor) -> bool) -> bool {
    settings::update(world, site, change)
}

pub fn insert(api: Runtime, ctx: &UseBlock<'_>, player: &Player<'_>, item: &Stack) -> u32 {
    if !load(ctx.world, ctx.position)
        .is_some_and(|config| config.enabled(ctx.world, ctx.position) && config.accepts(item))
        || !security_manager::allowed(api, ctx.world, ctx.position, player, Permission::Insert)
    {
        return 0;
    }
    let Ok(net) = graph(api, ctx.world, ctx.position) else {
        return 0;
    };
    // The released monitor replaces the hand with the insertion remainder
    // even in creative mode, unlike creative Grid deposits.
    let Some(mut held) = player_storage::HeldDebit::new_consuming(ctx, item) else {
        return 0;
    };
    network_insert_debit(api, ctx.world, &net, item, player.name(), &mut held).0
}

pub fn extract(api: Runtime, world: World<'_>, site: Pos, player: &Player<'_>, full: bool) -> u32 {
    if !security_manager::allowed(api, world, site, player, Permission::Extract) {
        return 0;
    }
    let Some(filter) = load(world, site)
        .filter(|config| config.enabled(world, site))
        .and_then(|config| config.filter)
    else {
        return 0;
    };
    let Ok(net) = graph(api, world, site) else {
        return 0;
    };
    let Some(targets) = storage_policy::targets(api, world, &net, false) else {
        return 0;
    };
    let Some(limit) = filter
        .with_count(1)
        .and_then(|raw| api.stacks.info(&raw))
        .map(|info| info.max_count)
    else {
        return 0;
    };
    let wanted = if full { limit } else { 1 };
    let mut remaining = wanted;
    for target in targets {
        if remaining == 0 {
            break;
        }
        let Some((snapshot, replacement, moved)) =
            target.prepare_move_as(world, &filter, remaining, false, Some(player.name()))
        else {
            continue;
        };
        let Some(item) = filter
            .with_count(moved.accepted)
            .and_then(|raw| Stack::parse(&raw))
        else {
            break;
        };
        let accepted = player_storage::receive_up_to(
            api,
            player,
            world,
            target.site,
            &snapshot,
            &item,
            |amount| {
                if amount == moved.accepted {
                    return Some(replacement);
                }
                let (fresh, bytes, actual) =
                    target.prepare_move_as(world, &filter, amount, false, Some(player.name()))?;
                (fresh.state == snapshot.state
                    && fresh.incarnation == snapshot.incarnation
                    && fresh.nbt == snapshot.nbt
                    && actual.accepted == amount)
                    .then_some(bytes)
            },
        );
        remaining -= accepted;
        if accepted < moved.accepted {
            break;
        }
    }
    wanted - remaining
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn settings_roundtrip_and_fuzzy_never_changes_transfer_identity() {
        let mut state = Monitor::default();
        let item = Stack::of("minecraft:iron_ingot").unwrap();
        assert!(state.set_filter(Some(&item)));
        state.fuzzy = true;
        state.redstone = Redstone::High;
        let mut root = Compound::new();
        state.encode(&mut root).unwrap();
        let mut saved = Monitor::decode(&root).unwrap();
        assert!(saved.fuzzy && saved.redstone == Redstone::High);
        assert!(saved.accepts(&item));
        assert!(!saved.accepts(&Stack::of("minecraft:gold_ingot").unwrap()));
        assert!(saved.set_filter(None));
        assert!(!saved.accepts(&item));
    }
}
