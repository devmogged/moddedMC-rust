//! Released coordinate-linked Detonator, with bounded native loaded-chunk leases.
use std::{
    collections::HashMap,
    sync::{
        LazyLock, Mutex, PoisonError,
        atomic::{AtomicBool, Ordering},
    },
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    abi::SOUND_PLAYERS,
    carried_item_ticks::{self, CarriedItem, InventoryTick},
    chunks::{self, ChunkTicket},
    content::{Content, World, WorldExtension, loaded_worlds},
    effects,
    interaction::{self, UseItem, UseOnBlock, UseResult},
    mobs,
    player_transactions::{self, SlotEdit},
    projectile_world, stacks, tags,
};

pub(crate) const ID: &str = "alexscaves:remote_detonator";
const TARGET_TAG: &str = "alexscaves:remote_detonator_activates";
const ACTIVE_MODEL: &str = "alexscaves:moddedmc/remote_detonator_active";
const BOUND_TOOLTIP: &str = "item.alexscaves.remote_detonator.desc";
const REQUEST: &str = "moddedmc:remote_detonator_request";
const PRIOR_MODEL: &str = "moddedmc:remote_detonator_previous_model";
const WAIT_TICKS: i64 = 100;
const RELEASED_CREDIT_DISTANCE_SQUARED: f64 = 1_000.;
type Nbt = HashMap<String, Value>;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Target {
    dimension: String,
    position: Pos,
}

struct Pending {
    owner: [u8; 16],
    origin: &'static str,
    expires: i64,
    target: Target,
    _ticket: ChunkTicket,
}

#[derive(Default)]
struct Requests {
    pending: HashMap<i64, Pending>,
    active: Vec<Pending>,
}

static QUEUE: LazyLock<Mutex<Requests>> = LazyLock::new(|| Mutex::new(Requests::default()));
static HAS_REQUESTS: AtomicBool = AtomicBool::new(false);

fn compound(value: Option<&Value>) -> Option<&Nbt> {
    match value {
        Some(Value::Compound(map)) => Some(map),
        _ => None,
    }
}

fn compound_mut<'a>(map: &'a mut Nbt, key: &str) -> Option<&'a mut Nbt> {
    match map
        .entry(key.into())
        .or_insert_with(|| Value::Compound(Nbt::new()))
    {
        Value::Compound(row) => Some(row),
        _ => None,
    }
}

impl Target {
    fn read(data: &Nbt) -> Option<Self> {
        let Value::String(dimension) = data.get("BombDimension")? else {
            return None;
        };
        let pos = compound(data.get("BombPos"))?;
        let [
            Some(Value::Int(x)),
            Some(Value::Int(y)),
            Some(Value::Int(z)),
        ] = ["X", "Y", "Z"].map(|axis| pos.get(axis))
        else {
            return None;
        };
        Some(Self {
            dimension: dimension.clone(),
            position: Pos {
                x: *x,
                y: *y,
                z: *z,
            },
        })
    }

    fn tooltip(&self) -> Value {
        let p = self.position;
        let args = [p.x, p.y, p.z].map(|n| n.to_string());
        fastnbt::nbt!({
            "translate": BOUND_TOOLTIP,
            "fallback": "Bound to (%s, %s, %s)",
            "with": args.as_slice(),
            "color": "gray",
            "italic": 0i8
        })
    }

    fn grants_credit(&self, position: [f64; 3]) -> bool {
        let p = self.position;
        [p.x, p.y, p.z]
            .into_iter()
            .zip(position)
            .map(|(block, player)| (f64::from(block) + 0.5 - player).powi(2))
            .sum::<f64>()
            > RELEASED_CREDIT_DISTANCE_SQUARED
    }
}

fn get_data(fields: &Nbt) -> Option<&Nbt> {
    compound(compound(fields.get("components"))?.get("minecraft:custom_data"))
}

fn get_request(fields: &Nbt) -> Option<i64> {
    let Value::Long(token) = get_data(fields)?.get(REQUEST)? else {
        return None;
    };
    Some(*token)
}

fn replace_binding(fields: &mut Nbt, target: Option<&Target>) -> Option<()> {
    let components = compound_mut(fields, "components")?;
    let old_model = components.get("minecraft:item_model").cloned();
    let data = compound_mut(components, "minecraft:custom_data")?;
    data.remove(REQUEST);
    if let Some(target) = target {
        let p = target.position;
        data.insert(
            "BombPos".into(),
            fastnbt::nbt!({"X": p.x, "Y": p.y, "Z": p.z}),
        );
        data.insert(
            "BombDimension".into(),
            Value::String(target.dimension.clone()),
        );
        data.insert("BombTracked".into(), Value::Byte(1));
        if let Some(model) = old_model.filter(|model| model != &Value::String(ACTIVE_MODEL.into()))
        {
            data.entry(PRIOR_MODEL.into()).or_insert(model);
        }
        components.insert(
            "minecraft:item_model".into(),
            Value::String(ACTIVE_MODEL.into()),
        );
    } else {
        for key in ["BombDimension", "BombPos"] {
            data.remove(key);
        }
        let original = data.remove(PRIOR_MODEL);
        if let Some(model) = original {
            components.insert("minecraft:item_model".into(), model);
        } else if components.get("minecraft:item_model")
            == Some(&Value::String(ACTIVE_MODEL.into()))
        {
            components.remove("minecraft:item_model");
        }
    }
    let lore = components
        .entry("minecraft:lore".into())
        .or_insert_with(|| Value::List(Vec::new()));
    if let Value::List(lines) = lore {
        lines.retain(|line| {
            !matches!(compound(Some(line)).and_then(|entry| entry.get("translate")),
                Some(Value::String(key)) if key == BOUND_TOOLTIP)
        });
        if let Some(target) = target {
            // Named-root ItemStack NBT uses a homogeneous list, while a simple
            // existing lore component may have arrived as a literal string.
            for line in lines.iter_mut() {
                if let Value::String(text) = line {
                    *line = fastnbt::nbt!({"text": text.as_str()});
                }
            }
            lines.push(target.tooltip());
        }
        if lines.is_empty() {
            components.remove("minecraft:lore");
        }
    }
    Some(())
}

fn target_block(world: World<'_>, pos: Pos) -> Option<(u32, bool)> {
    let content = crate::CONTENT.get()?;
    let state = world.block_state(pos)?;
    let kind = content.describe_state(state)?;
    let kind = kind.split('[').next()?;
    let valid = matches!(kind, "minecraft:tnt" | crate::nuclear_bomb::ID)
        && tags::require().is_ok_and(|api| api.contains("block", TARGET_TAG, kind));
    Some((state, valid))
}

fn bind(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != ID || !target_block(ctx.world, ctx.position).is_some_and(|(_, valid)| valid) {
        return UseResult::Pass;
    }
    let (Some(dimension), Some(raw), Some(player)) =
        (ctx.world.dimension_id(), ctx.stack.read(), ctx.player)
    else {
        return UseResult::Fail;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Nbt>(&raw) else {
        return UseResult::Fail;
    };
    let target = Target {
        dimension: dimension.into(),
        position: ctx.position,
    };
    if replace_binding(&mut fields, Some(&target)).is_none() {
        return UseResult::Fail;
    }
    let split = ctx.creative || ctx.stack.count() > 1;
    if split {
        fields.insert("count".into(), Value::Int(1));
    }
    let Ok(bound) = fastnbt::to_bytes(&fields) else {
        return UseResult::Fail;
    };
    if ctx.creative {
        // Preserve the previous Creative split until its outer hand semantics
        // and separate inventory admission have their own actual proof.
        let (Some(view), Ok(drops)) = (player.view(), stacks::require()) else {
            return UseResult::Fail;
        };
        if drops
            .spawn(ctx.world, view.position, [0.; 3], &bound)
            .is_none()
        {
            return UseResult::Fail;
        }
        ctx.stack.shrink(1);
    } else if split {
        // The release first shrinks the original stack, then offers the
        // separate bound unit to the player. The staged-hand give bridge
        // publishes the changed hand before ordinary insertion and refreshes it.
        ctx.stack.shrink(1);
        if !ctx.give(&bound) {
            // The give bridge refuses before changing the live inventory.
            // Restore this callback's exact original hand on refusal.
            let _ = ctx.stack.write(&raw);
            return UseResult::Fail;
        }
    } else if !ctx.stack.write(&bound) {
        return UseResult::Fail;
    }
    if let Ok(audio) = effects::require() {
        audio.play_sound(
            ctx.world,
            crate::cave_eggs::center(ctx.position),
            "minecraft:item.lodestone_compass.lock",
            SOUND_PLAYERS,
            1.,
            1.,
        );
    }
    UseResult::Success
}

pub(crate) fn request(ctx: &mut UseItem<'_>) -> UseResult {
    let (Some(player), Some(bytes), Some(origin), Some(now), Ok(mobs), Ok(tickets)) = (
        ctx.player,
        ctx.stack.read(),
        ctx.world.dimension_id(),
        ctx.world.game_time(),
        mobs::require(),
        chunks::require_tickets("alexscaves"),
    ) else {
        return UseResult::Pass;
    };
    let Ok(mut fields) = fastnbt::from_bytes::<Nbt>(&bytes) else {
        return UseResult::Pass;
    };
    let Some(target) = get_data(&fields).and_then(Target::read) else {
        return UseResult::Pass;
    };
    let (Some(owner), Some(nonce)) = (mobs.uuid(player), crate::abyssal_waves::new_uuid(ctx.world))
    else {
        return UseResult::Fail;
    };
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    // One in-flight click per player. Holding use must not retain a row of chunk tickets.
    if queue.pending.values().any(|entry| entry.owner == owner) {
        return UseResult::Consume;
    }
    let token = i64::from_be_bytes(nonce[..8].try_into().unwrap());
    if queue.pending.contains_key(&token) {
        return UseResult::Fail;
    }
    let p = target.position;
    let Some(ticket) = tickets.acquire(
        &target.dimension,
        p.x.div_euclid(16),
        p.z.div_euclid(16),
        1,
        true,
    ) else {
        return UseResult::Fail;
    };
    let Some(data) = compound_mut(&mut fields, "components")
        .and_then(|components| compound_mut(components, "minecraft:custom_data"))
    else {
        return UseResult::Fail;
    };
    data.insert(REQUEST.into(), Value::Long(token));
    if !fastnbt::to_bytes(&fields).is_ok_and(|armed| ctx.stack.write(&armed)) {
        return UseResult::Fail;
    }
    queue.pending.insert(
        token,
        Pending {
            owner,
            origin,
            expires: now + WAIT_TICKS,
            target,
            _ticket: ticket,
        },
    );
    HAS_REQUESTS.store(true, Ordering::Relaxed);
    UseResult::Consume
}

pub(crate) fn tick(world: World<'_>) {
    if !HAS_REQUESTS.load(Ordering::Relaxed) {
        return;
    }
    let (Some(dimension), Some(now)) = (world.dimension_id(), world.game_time()) else {
        return;
    };
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    queue
        .pending
        .retain(|_, entry| entry.origin != dimension || now < entry.expires);
    queue
        .active
        .retain(|entry| entry.origin != dimension || now < entry.expires);
    HAS_REQUESTS.store(
        !(queue.pending.is_empty() && queue.active.is_empty()),
        Ordering::Relaxed,
    );
}

fn compare(event: &InventoryTick<'_>, before: &[u8], fields: &Nbt) -> Option<Vec<u8>> {
    let after = fastnbt::to_bytes(fields).ok()?;
    player_transactions::require()
        .ok()?
        .compare(
            event.world,
            event.player,
            &[SlotEdit {
                slot: event.slot,
                expected: before,
                replacement: &after,
            }],
            None,
        )
        .then_some(after)
}

fn activate(
    event: &InventoryTick<'_>,
    target: &Target,
    before: &[u8],
    mut fields: Nbt,
    token: i64,
) {
    let (Ok(mobs), Ok(worlds), Some(now)) = (
        mobs::require(),
        loaded_worlds::require(),
        event.world.game_time(),
    ) else {
        return;
    };
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    if !queue.pending.get(&token).is_some_and(|entry| {
        Some(entry.owner) == mobs.uuid(event.player) && &entry.target == target
    }) {
        // A copied, dropped and transferred, or cold-interrupted pending marker
        // is not permission to activate an unrelated player's bound block.
        if let Some(data) = compound_mut(&mut fields, "components")
            .and_then(|components| compound_mut(components, "minecraft:custom_data"))
        {
            data.remove(REQUEST);
            compare(event, before, &fields);
        }
        return;
    }
    let p = target.position;
    let Some(Some((state, valid))) =
        worlds.with_world(&target.dimension, |world| target_block(world, p))
    else {
        return;
    };
    let owner =
        (event.world.dimension_id() == Some(target.dimension.as_str())).then(|| event.player.id());
    let mut entry = queue
        .pending
        .remove(&token)
        .expect("outcome was reserved under the queue lock");
    drop(queue);
    if !valid {
        if replace_binding(&mut fields, None).is_some() {
            compare(event, before, &fields);
        }
        return;
    }
    let mut cleared = fields.clone();
    if replace_binding(&mut cleared, None).is_none() {
        return;
    }
    let Some(after) = compare(event, before, &cleared) else {
        return;
    };
    let outcome = worlds
        .with_world(&target.dimension, |world| {
            if world.block_state(p) != Some(state) {
                return None;
            }
            if crate::CONTENT.get()?.state(crate::nuclear_bomb::ID) == Some(state) {
                crate::nuclear_bomb::prime(world, p, state, owner).then_some(320)
            } else {
                projectile_world::require()
                    .ok()?
                    .prime_tnt(world, p, 80, owner)
                    .then_some(100)
            }
        })
        .flatten();
    let Some(lease_ticks) = outcome else {
        // A simultaneous removal refused native activation. Preserve unrelated
        // held payload and re-arm this exact item if it still occupies the slot.
        if replace_binding(&mut fields, Some(target)).is_some() {
            compare(event, &after, &fields);
        }
        return;
    };
    if event
        .player
        .view()
        .is_some_and(|view| target.grants_credit(view.position))
    {
        mobs.award_advancement(
            event.player,
            "alexscaves:alexscaves/remote_detonation",
            "stalked_by_deep_one",
        );
    }
    entry.origin = event.world.dimension_id().unwrap_or(entry.origin);
    entry.expires = now + lease_ticks;
    let mut queue = QUEUE.lock().unwrap_or_else(PoisonError::into_inner);
    queue.active.push(entry);
    HAS_REQUESTS.store(true, Ordering::Relaxed);
}

struct Carried;
impl CarriedItem for Carried {
    fn inventory_tick(event: InventoryTick<'_>) {
        let Some(raw) = event.player.player_inventory_stack(event.slot) else {
            return;
        };
        let Ok(mut fields) = fastnbt::from_bytes::<Nbt>(&raw) else {
            return;
        };
        let Some(data) = get_data(&fields) else {
            return;
        };
        let Some(target) = Target::read(data) else {
            return;
        };
        if let Some(token) = get_request(&fields) {
            activate(&event, &target, &raw, fields, token);
            return;
        }
        if data.get("BombTracked") == Some(&Value::Byte(0))
            || event.world.dimension_id() != Some(target.dimension.as_str())
            || event
                .world
                .game_time()
                .is_none_or(|t| (t + i64::from(event.player.id())).rem_euclid(20) != 0)
        {
            return;
        }
        if target_block(event.world, target.position).is_some_and(|(_, valid)| !valid)
            && replace_binding(&mut fields, None).is_some()
        {
            compare(&event, &raw, &fields);
        }
    }
}

pub(crate) fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    content.require_extension(WorldExtension::DescribeState)?;
    loaded_worlds::require()?;
    chunks::require_tickets("alexscaves")?;
    player_transactions::require()?;
    projectile_world::require()?;
    carried_item_ticks::require()?;
    Ok(())
}

pub(crate) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let unavailable = |_| RegistrationError::InvalidDefinition;
    interaction::require()
        .map_err(unavailable)?
        .on_use_on_block(reg, bind)?;
    carried_item_ticks::require()
        .map_err(unavailable)?
        .register::<Carried>(reg, ID)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn target() -> Target {
        Target {
            dimension: "minecraft:the_nether".into(),
            position: Pos {
                x: -18,
                y: 70,
                z: 21,
            },
        }
    }

    #[test]
    fn released_credit_is_strict_squared_distance_from_block_center() {
        let at = [-17.5, 70.5, 21.5];
        let target = target();
        assert!(!target.grants_credit([at[0] + 10., at[1], at[2] + 30.]));
        assert!(target.grants_credit([at[0], at[1], at[2] + 32.]));
    }

    #[test]
    fn binding_and_clearing_the_item_preserve_unrelated_components_and_lore() {
        let target = target();
        let raw = fastnbt::nbt!({
            "id": ID,
            "count": 1i32,
            "components": {
                "minecraft:item_model": "minecraft:compass",
                "minecraft:lore": ["Other lore"],
                "minecraft:custom_data": {"marker": 712i32}
            }
        });
        let Value::Compound(mut fields) = raw else {
            panic!("a canonical stack is a compound")
        };
        replace_binding(&mut fields, Some(&target)).unwrap();
        let encoded = fastnbt::to_bytes(&fields).unwrap();
        fields = fastnbt::from_bytes(&encoded).unwrap();
        assert_eq!(Target::read(get_data(&fields).unwrap()), Some(target));
        replace_binding(&mut fields, None).unwrap();
        assert!(Target::read(get_data(&fields).unwrap()).is_none());
        assert_eq!(
            get_data(&fields).unwrap().get("marker"),
            Some(&Value::Int(712))
        );
        let components = compound(fields.get("components")).unwrap();
        assert_eq!(
            components.get("minecraft:item_model"),
            Some(&Value::String("minecraft:compass".into()))
        );
        assert_eq!(
            components.get("minecraft:lore"),
            Some(&Value::List(vec![fastnbt::nbt!({"text": "Other lore"})]))
        );
    }
}
