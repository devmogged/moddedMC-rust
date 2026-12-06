//! The released Security Manager's 18 player cards and single fallback.
//! Across active managers, explicit actor decisions take precedence over
//! fallback decisions. Deny wins within either group; no matching fallback
//! on an active network means denial. No active manager means default allow.
use crate::{
    Runtime, Stack, blocks, decorated, energy,
    network::{self, Role},
    player_storage, raw_graph,
    security_card::{self, Card},
    settings::{self, Compound, Settings},
    storage_policy::Redstone,
};
use fastnbt::Value;
use moddedmc_api::{
    Player, Pos,
    content::World,
    entities::Entity,
    interaction::{
        BlockUseResult, PlayerBlockAction, PlayerBlockPermission, PlayerWillDestroy, UseBlock,
    },
    inventory_menu::{Action, Control},
};

pub const ID: &str = "refinedstorage:security_manager";
const KEY: &str = "refinedstorage_security_manager";
const CARDS: usize = 18;
const FALLBACK_SLOT: usize = CARDS;
const EJECT: u64 = 1800;
const REDSTONE: u64 = 1820;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Permission {
    Insert,
    Extract,
    Autocrafting,
    Open,
    Build,
    Security,
}
impl Permission {
    fn index(self) -> usize {
        match self {
            Self::Insert => 0,
            Self::Extract => 1,
            Self::Autocrafting => 2,
            Self::Open => 3,
            Self::Build => 4,
            Self::Security => 5,
        }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Manager {
    owner: Option<String>,
    cards: [Option<Stack>; CARDS],
    fallback: Option<Stack>,
    pub redstone: Redstone,
}

fn read_stack(value: &Value) -> Option<Stack> {
    let Value::Compound(root) = value else {
        return None;
    };
    Stack::parse(&fastnbt::to_bytes(root).ok()?)
}

fn write_stack(stack: &Stack) -> Option<Value> {
    Some(Value::Compound(
        fastnbt::from_bytes::<Compound>(&stack.raw).ok()?,
    ))
}

fn valid_player_card(stack: &Stack) -> bool {
    stack.id == security_card::CARD && Card::decode(stack).is_some_and(|card| card.bound.is_some())
}

fn valid_fallback(stack: &Stack) -> bool {
    stack.id == security_card::FALLBACK && Card::decode(stack).is_some()
}

impl Settings for Manager {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(raw) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(raw) = raw else {
            return None;
        };
        let owner = match raw.get("owner") {
            None => None,
            Some(Value::String(id))
                if id.len() == 32 && id.bytes().all(|b| b.is_ascii_hexdigit()) =>
            {
                Some(id.clone())
            }
            _ => return None,
        };
        let redstone = match raw.get("redstone") {
            None => Redstone::Ignore,
            Some(Value::Byte(id)) => Redstone::from_id(*id)?,
            _ => return None,
        };
        let mut cards = std::array::from_fn(|_| None);
        if let Some(value) = raw.get("cards") {
            let Value::Compound(entries) = value else {
                return None;
            };
            for (index, value) in entries {
                let index = index.parse::<usize>().ok()?;
                let slot = cards.get_mut(index)?;
                let stack = read_stack(value)?;
                if slot.is_some() || !valid_player_card(&stack) {
                    return None;
                }
                *slot = Some(stack);
            }
        }
        let fallback = match raw.get("fallback") {
            None => None,
            Some(value) => {
                let stack = read_stack(value)?;
                if !valid_fallback(&stack) {
                    return None;
                }
                Some(stack)
            }
        };
        Some(Self {
            owner,
            cards,
            fallback,
            redstone,
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut raw = Compound::from([("redstone".into(), Value::Byte(self.redstone.id()))]);
        if let Some(owner) = &self.owner {
            raw.insert("owner".into(), Value::String(owner.clone()));
        }
        let mut cards = Compound::new();
        for (index, stack) in self.cards.iter().enumerate() {
            if let Some(stack) = stack {
                if !valid_player_card(stack) {
                    return None;
                }
                cards.insert(index.to_string(), write_stack(stack)?);
            }
        }
        raw.insert("cards".into(), Value::Compound(cards));
        if let Some(stack) = &self.fallback {
            if !valid_fallback(stack) {
                return None;
            }
            raw.insert("fallback".into(), write_stack(stack)?);
        }
        root.insert(KEY.into(), Value::Compound(raw));
        Some(())
    }
}

impl Manager {
    pub fn installed(&self) -> (i64, bool) {
        (
            self.cards.iter().flatten().count() as i64,
            self.fallback.is_some(),
        )
    }
    fn install(&mut self, stack: &Stack) -> bool {
        if valid_player_card(stack) {
            let Some(slot) = self.cards.iter_mut().find(|slot| slot.is_none()) else {
                return false;
            };
            *slot = Some(stack.clone());
            true
        } else if valid_fallback(stack) && self.fallback.is_none() {
            self.fallback = Some(stack.clone());
            true
        } else {
            false
        }
    }
    fn slot(&mut self, index: usize) -> Option<&mut Option<Stack>> {
        if index == FALLBACK_SLOT {
            Some(&mut self.fallback)
        } else {
            self.cards.get_mut(index)
        }
    }
    fn actor_decision(&self, uuid: &str, permission: Permission) -> Option<bool> {
        // Source invalidation iterates slots in order and overwrites the actor's
        // earlier policy, so the highest occupied matching slot wins.
        self.cards
            .iter()
            .rev()
            .flatten()
            .filter_map(Card::decode)
            .find(|card| card.bound.as_ref().is_some_and(|actor| actor.uuid == uuid))
            .map(|card| card.allowed(permission.index()))
    }
    fn fallback_decision(&self, permission: Permission) -> Option<bool> {
        self.fallback
            .as_ref()
            .and_then(Card::decode)
            .map(|card| card.allowed(permission.index()))
    }
}

fn combine(decisions: impl IntoIterator<Item = Option<bool>>) -> Option<bool> {
    let mut allowed = false;
    for decision in decisions.into_iter().flatten() {
        if !decision {
            return Some(false);
        }
        allowed = true;
    }
    allowed.then_some(true)
}

fn decide(managers: &[Manager], uuid: Option<&str>, permission: Permission) -> bool {
    if managers.is_empty() {
        return true;
    }
    let Some(uuid) = uuid else {
        return false;
    };
    combine(
        managers
            .iter()
            .map(|manager| manager.actor_decision(uuid, permission)),
    )
    .or_else(|| {
        combine(
            managers
                .iter()
                .map(|manager| manager.fallback_decision(permission)),
        )
    })
    .unwrap_or(false)
}

pub fn player_uuid(player: &Player<'_>) -> Option<String> {
    player
        .with_entity_context(|_, entity| security_card::actor(entity))
        .flatten()
        .map(|actor| actor.uuid)
}

/// Inspect all reachable managers. Invalid manager records deny even when an
/// energy-budget filter would otherwise hide the malformed provider.
pub fn allowed_uuid(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    uuid: Option<&str>,
    permission: Permission,
) -> bool {
    let net = match raw_graph(api, world, site) {
        Ok(net) => net,
        // The native graph has no active network without a Controller.
        Err(network::Error::MissingController | network::Error::MultipleControllers) => {
            return true;
        }
        Err(_) => return false,
    };
    let managers: Vec<_> = net
        .nodes
        .iter()
        .filter(|(_, node)| node.role == Role::SecurityManager)
        .map(|(&pos, _)| pos)
        .collect();
    if managers.is_empty() {
        return true;
    }
    let controller = net.controller;
    let Ok(active) = energy::usable(api, world, net, controller) else {
        return false;
    };
    let mut policies = Vec::new();
    for site in managers {
        let Some(manager) = settings::load::<Manager>(world, site) else {
            return false;
        };
        if active.nodes.contains_key(&site)
            && manager.redstone.active(world.has_neighbor_signal(site))
        {
            policies.push(manager);
        }
    }
    decide(&policies, uuid, permission)
}

pub fn allowed(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    player: &Player<'_>,
    permission: Permission,
) -> bool {
    allowed_uuid(api, world, site, player_uuid(player).as_deref(), permission)
}

pub fn can_open(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    role: Role,
    player: &Player<'_>,
) -> bool {
    let uuid = player_uuid(player);
    if role == Role::SecurityManager
        && settings::load::<Manager>(world, site)
            .is_some_and(|manager| manager.owner.is_some() && manager.owner == uuid)
    {
        return true;
    }
    allowed_uuid(api, world, site, uuid.as_deref(), Permission::Open)
        && (role != Role::SecurityManager
            || allowed_uuid(api, world, site, uuid.as_deref(), Permission::Security))
}

/// Source NetworkNodeContainerProvider.canBuild checks BUILD against the
/// live network. Only a Security Manager's own provider grants its placer
/// an override; owning a manager does not bypass other providers.
pub(crate) fn provider_can_build(
    api: Runtime,
    world: World<'_>,
    site: Pos,
    role: Role,
    uuid: &str,
) -> bool {
    if role == Role::SecurityManager
        && settings::load::<Manager>(world, site)
            .is_some_and(|manager| manager.owner.as_deref() == Some(uuid))
    {
        return true;
    }
    allowed_uuid(api, world, site, Some(uuid), Permission::Build)
}

/// The generic host calls this before any player placement/debit or break/
/// drop. The Fabric provider lookup is direction-independent: on placement
/// consult all six adjacent providers, even when their network faces would
/// not connect to the new node. Do not discover from the not-yet-placed block.
pub fn block_permission(ctx: &PlayerBlockPermission<'_>) -> bool {
    let Some(api) = crate::RUNTIME.get().copied() else {
        return false;
    };
    let node = blocks::node(api.content, ctx.state);
    if node.is_none() && !crate::release_catalog::contains_state(api.content, ctx.state) {
        return false;
    }
    let Some(actor) = security_card::actor(ctx.player) else {
        return false;
    };
    // This is a read-only decision. Never block a world callback waiting for
    // another mod operation that may itself need the same world.
    let Ok(_guard) = crate::OPERATIONS.try_lock() else {
        return false;
    };
    match ctx.action {
        PlayerBlockAction::Destroy => {
            let mut state = [moddedmc_api::content::UNLOADED_STATE];
            ctx.world.read(&[ctx.position], &mut state)
                && state[0] == ctx.state
                && node.is_none_or(|node| {
                    provider_can_build(api, ctx.world, ctx.position, node.role, &actor.uuid)
                })
        }
        PlayerBlockAction::Place => {
            for face in 0..6 {
                let Some(site) = network::neighbor(ctx.position, face) else {
                    return false;
                };
                let mut state = [moddedmc_api::content::UNLOADED_STATE];
                if !ctx.world.read(&[site], &mut state)
                    || state[0] == moddedmc_api::content::UNLOADED_STATE
                {
                    return false;
                }
                if let Some(adjacent) = blocks::node(api.content, state[0])
                    && !provider_can_build(api, ctx.world, site, adjacent.role, &actor.uuid)
                {
                    return false;
                }
            }
            true
        }
    }
}

pub fn placed(world: World<'_>, player: Entity<'_>, site: Pos, state: u32) {
    let Some(api) = crate::RUNTIME.get().copied() else {
        return;
    };
    if !blocks::node(api.content, state).is_some_and(|node| node.role == Role::SecurityManager) {
        return;
    }
    let Some(actor) = security_card::actor(player) else {
        return;
    };
    let _ = settings::update::<Manager>(world, site, |manager| {
        manager.owner = Some(actor.uuid);
        true
    });
}

pub fn use_block(
    api: Runtime,
    ctx: &mut UseBlock<'_>,
    player: &Player<'_>,
    held: Option<&Stack>,
) -> BlockUseResult {
    if let Some(item) = held {
        if !security_card::is_card(&item.id) {
            return BlockUseResult::TryEmptyHand;
        }
        let prepared = settings::prepare::<Manager, _>(ctx.world, ctx.position, |manager| {
            manager.install(item).then_some(())
        });
        if prepared.is_some_and(|(before, bytes, ())| {
            player_storage::debit_held(api, ctx, item, 1, ctx.position, &before, &bytes)
        }) {
            ctx.action_bar("Security card installed");
        } else {
            ctx.action_bar("Invalid card, full manager or inventory changed");
        }
        return BlockUseResult::Success;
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
    let manager = settings::load::<Manager>(world, site)?;
    for (index, stack) in manager
        .cards
        .iter()
        .chain(std::iter::once(&manager.fallback))
        .enumerate()
    {
        if let Some(stack) = stack {
            let card = Card::decode(stack)?;
            let label = card
                .bound
                .as_ref()
                .map_or("Fallback Security Card", |actor| actor.name.as_str());
            slots[index] = decorated(stack, Some(label), &[], false);
            controls.push(Control {
                slot: index as u8,
                tag: EJECT + index as u64,
            });
        }
    }
    slots[49] = Stack::of(manager.redstone.icon())
        .and_then(|icon| decorated(&icon, Some(manager.redstone.name()), &[], false));
    controls.push(Control {
        slot: 49,
        tag: REDSTONE,
    });
    Some("Security Manager".into())
}

pub fn menu_action(api: Runtime, ctx: &Action<'_>, site: Pos) -> bool {
    if ctx.tag == REDSTONE {
        return settings::update::<Manager>(ctx.world, site, |manager| {
            manager.redstone = manager.redstone.next();
            true
        });
    }
    let Some(index) = ctx
        .tag
        .checked_sub(EJECT)
        .and_then(|index| usize::try_from(index).ok())
        .filter(|index| *index <= FALLBACK_SLOT)
    else {
        return false;
    };
    let Some((before, bytes, card)) =
        settings::prepare::<Manager, _>(ctx.world, site, |manager| manager.slot(index)?.take())
    else {
        return false;
    };
    if player_storage::receive(
        api,
        &ctx.player,
        ctx.world,
        site,
        &before,
        &bytes,
        &card.raw,
    ) {
        true
    } else {
        ctx.player
            .action_bar("Inventory full or security card changed");
        false
    }
}

pub fn drop_cards(api: Runtime, ctx: &PlayerWillDestroy<'_>) {
    for index in 0..=FALLBACK_SLOT {
        let Some((before, bytes, card)) =
            settings::prepare::<Manager, _>(ctx.world, ctx.position, |manager| {
                manager.slot(index)?.take()
            })
        else {
            continue;
        };
        if !ctx.world.compare_entity(ctx.position, &before, &bytes) {
            continue;
        }
        if api
            .stacks
            .spawn(
                ctx.world,
                [
                    f64::from(ctx.position.x) + 0.5,
                    f64::from(ctx.position.y) + 0.5,
                    f64::from(ctx.position.z) + 0.5,
                ],
                [0.0, 0.05, 0.0],
                &card.raw,
            )
            .is_none()
        {
            let restored = settings::update::<Manager>(ctx.world, ctx.position, |manager| {
                let Some(slot) = manager.slot(index) else {
                    return false;
                };
                if slot.is_some() {
                    return false;
                }
                *slot = Some(card.clone());
                true
            });
            if !restored {
                moddedmc_api::error("refinedstorage: security card drop failed");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn card(id: &str, uuid: Option<&str>, decision: bool) -> Stack {
        card_for(id, uuid, "insert", decision)
    }

    fn card_for(id: &str, uuid: Option<&str>, permission: &str, decision: bool) -> Stack {
        let mut data = Compound::from([(
            "permissions".into(),
            Value::Compound(Compound::from([(
                permission.into(),
                Value::Byte(i8::from(decision)),
            )])),
        )]);
        if let Some(uuid) = uuid {
            data.insert("playerId".into(), Value::String(uuid.into()));
            data.insert("playerName".into(), Value::String("Player".into()));
        }
        Stack::parse(
            &fastnbt::to_bytes(&Compound::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
                (
                    "components".into(),
                    Value::Compound(Compound::from([(
                        "minecraft:custom_data".into(),
                        Value::Compound(Compound::from([(
                            "refinedstorage:security_card".into(),
                            Value::Compound(data),
                        )])),
                    )])),
                ),
            ]))
            .unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn actor_decisions_precede_fallback_and_deny_wins_between_managers() {
        let alice = "a".repeat(32);
        let bob = "b".repeat(32);
        let mut a = Manager::default();
        let mut b = Manager::default();
        assert!(decide(&[], Some(&alice), Permission::Insert));
        assert!(!decide(&[a.clone()], Some(&alice), Permission::Insert));
        assert!(a.install(&card(security_card::CARD, Some(&alice), true)));
        assert!(a.install(&card(security_card::FALLBACK, None, false)));
        assert!(b.install(&card(security_card::FALLBACK, None, true)));
        assert!(decide(
            &[a.clone(), b.clone()],
            Some(&alice),
            Permission::Insert
        ));
        assert!(!decide(
            &[a.clone(), b.clone()],
            Some(&bob),
            Permission::Insert
        ));
        assert!(b.install(&card(security_card::CARD, Some(&alice), false)));
        assert!(!decide(&[a.clone(), b], Some(&alice), Permission::Insert));
        assert!(a.install(&card(security_card::CARD, Some(&alice), false)));
        assert!(!decide(&[a.clone()], Some(&alice), Permission::Insert));
        let mut root = Compound::new();
        a.encode(&mut root).unwrap();
        let loaded = Manager::decode(&root).unwrap();
        assert_eq!(loaded.installed(), (2, true));
        assert!(!decide(&[loaded], Some(&alice), Permission::Insert));
        assert!(!a.install(&Stack::of(security_card::CARD).unwrap()));
    }

    #[test]
    fn build_permission_is_independent_and_actor_override_persists() {
        let alice = "a".repeat(32);
        let bob = "b".repeat(32);
        let mut manager = Manager::default();
        assert!(manager.install(&card_for(security_card::FALLBACK, None, "build", false)));
        assert!(manager.install(&card_for(security_card::CARD, Some(&alice), "build", true)));
        let mut root = Compound::new();
        manager.encode(&mut root).unwrap();
        let managers = [Manager::decode(&root).unwrap()];
        assert!(decide(&managers, Some(&alice), Permission::Build));
        assert!(!decide(&managers, Some(&bob), Permission::Build));
        assert!(decide(&managers, Some(&bob), Permission::Open));
        assert!(decide(&managers, Some(&bob), Permission::Insert));
    }
}
