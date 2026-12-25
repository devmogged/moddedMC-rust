//! Field shield mounting and hull protection.

use crate::{API, Interfaces, LIVE, SHIP_ACTION_LOCK, dockyard, leash, supplies};
use moddedmc_api::{
    InterfaceUnavailable,
    abi::SOUND_NEUTRAL,
    content::World,
    entities::Entity,
    interaction::{UseMob, UseResult},
    native_entity::DataEdit,
    tags::{self, Tags},
};
use std::{collections::HashMap, sync::OnceLock};

pub(crate) const KEY: &str = "smallships:shields";
pub(crate) const CAPACITY: usize = 10;

pub(crate) fn supports(kind: usize) -> bool {
    crate::released_hull_trait(kind, "shield_mounts")
}

type Stack = HashMap<String, fastnbt::Value>;

// ShieldRegistry.java exposes an addon registration point. The native port
// uses a reloadable item tag so an addon need not link this mod's code.
const MOUNTABLE_SHIELDS: &str = "smallships:mountable_shields";
static TAGS: OnceLock<Tags> = OnceLock::new();

pub(crate) fn start() -> Result<(), InterfaceUnavailable> {
    let _ = TAGS.set(tags::require()?);
    Ok(())
}

fn mounted_id(stack: &Stack) -> Option<&str> {
    let Some(fastnbt::Value::String(id)) = stack.get("id") else {
        return None;
    };
    if stack.get("count") != Some(&fastnbt::Value::Int(1)) {
        return None;
    }
    let (namespace, path) = id.split_once(':')?;
    let valid = |s: &str, slash| {
        !s.is_empty()
            && s.bytes().all(|b| {
                b.is_ascii_lowercase()
                    || b.is_ascii_digit()
                    || matches!(b, b'_' | b'-' | b'.')
                    || (slash && b == b'/')
            })
    };
    (valid(namespace, false) && valid(path, true)).then_some(id.as_str())
}

fn is_shield(tag: &Stack) -> bool {
    mounted_id(tag).is_some_and(|id| {
        id == "minecraft:shield"
            || TAGS
                .get()
                .is_some_and(|tags| tags.contains("item", MOUNTABLE_SHIELDS, id))
    })
}

// Shieldable.java:153-154 mounts a single copy even if the held stack is larger.
pub(crate) fn single_shield(mut tag: Stack) -> Option<Stack> {
    if !matches!(tag.get("count"), Some(fastnbt::Value::Int(count)) if *count > 0) {
        return None;
    }
    tag.insert("count".into(), fastnbt::Value::Int(1));
    is_shield(&tag).then_some(tag)
}

#[derive(Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
struct Shields {
    slots: Vec<Stack>,
    #[serde(default)]
    anchors: Vec<u8>,
}

fn decode(bytes: &[u8]) -> Option<Shields> {
    let mut shields: Shields = fastnbt::from_bytes(bytes).ok()?;
    if shields.anchors.is_empty() && shields.slots.len() <= CAPACITY {
        shields.anchors = (0..shields.slots.len() as u8).collect();
    }
    let mut mask = 0u16;
    (shields.slots.len() <= CAPACITY
        // Previously admitted fittings remain removable after a tag reload or
        // an addon is disabled. Only new installations require membership.
        && shields.slots.iter().all(|stack| mounted_id(stack).is_some())
        && shields.anchors.len() == shields.slots.len()
        && shields.anchors.iter().all(|&anchor| {
            if usize::from(anchor) >= CAPACITY || mask & (1 << anchor) != 0 {
                return false;
            }
            mask |= 1 << anchor;
            true
        }))
    .then_some(shields)
}

fn load(actor: Entity<'_>) -> Option<Shields> {
    match actor.data(KEY) {
        None => Some(Shields::default()),
        Some(bytes) => decode(&bytes),
    }
}

/// Original fore locations and lateral offsets, in left/right pairs.
const ANCHORS: [[f32; 2]; 5] = [
    [2.1, 1.0],
    [0.9, 1.2],
    [-0.3, 1.2],
    [-1.5, 1.2],
    [-3.0, 1.0],
];

#[derive(Default)]
pub(crate) struct LiveShields {
    observed: Option<Vec<u8>>,
    stacks: [Option<Vec<u8>>; CAPACITY],
    displays: [crate::banner::LiveBanner; CAPACITY],
}

impl LiveShields {
    pub fn remove(&mut self, api: &Interfaces, world: World<'_>) {
        for display in &mut self.displays {
            display.remove(api.item_displays, world);
        }
    }

    pub fn draw(
        &mut self,
        api: &Interfaces,
        world: World<'_>,
        actor: Entity<'_>,
        ship: &crate::Ship,
        position: [f64; 3],
    ) {
        if !supports(ship.kind) {
            return;
        }
        let saved = actor.data(KEY);
        if saved != self.observed {
            self.stacks = Default::default();
            if let Some(shields) = saved.as_deref().and_then(decode) {
                for (anchor, stack) in shields.anchors.into_iter().zip(shields.slots) {
                    self.stacks[usize::from(anchor)] = fastnbt::to_bytes(&stack).ok();
                }
            }
            self.observed = saved;
        }
        for (slot, display) in self.displays.iter_mut().enumerate() {
            let [fore, beam] = ANCHORS[slot / 2];
            let side = if slot.is_multiple_of(2) { -1. } else { 1. };
            let mut frame = crate::banner::fitting_frame(
                ship,
                position,
                [side * beam * 1.3, 1.04, -fore * 1.3],
                side * 90.,
                1.04,
            );
            frame.context = 8; // FIXED
            display.show(
                api.item_displays,
                world,
                self.stacks[slot].as_deref(),
                frame,
            );
        }
    }
}

pub(crate) fn mask(actor: Entity<'_>) -> Option<u16> {
    Some(
        load(actor)?
            .anchors
            .iter()
            .fold(0, |mask, &slot| mask | (1 << slot)),
    )
}

/// Plan one exact anchor edit from an already admitted fitting and return the
/// removed stack, without writing. Paid dockyard jobs own their fitted item;
/// do not require it to remain in the live admission tag until completion.
type ShieldChange = (Vec<u8>, Option<Vec<u8>>);

pub(crate) fn change_from(
    before: Option<&[u8]>,
    anchor: u8,
    fitted: Option<Stack>,
) -> Option<ShieldChange> {
    if usize::from(anchor) >= CAPACITY {
        return None;
    }
    let mut shields = match before {
        Some(bytes) => decode(bytes)?,
        None => Shields::default(),
    };
    let occupied = shields.anchors.iter().position(|&slot| slot == anchor);
    let returned = match (occupied, fitted) {
        (None, Some(stack)) if mounted_id(&stack).is_some() => {
            shields.anchors.push(anchor);
            shields.slots.push(stack);
            None
        }
        (Some(index), None) => {
            shields.anchors.remove(index);
            Some(fastnbt::to_bytes(&shields.slots.remove(index)).ok()?)
        }
        _ => return None,
    };
    Some((fastnbt::to_bytes(&shields).ok()?, returned))
}

// Shieldable.java:119-137; SmallShipsConfig.java:290-291.
fn factor(count: usize, reduction: f64) -> f32 {
    // The saved hull model cannot represent negative damage or healing wrecks.
    (1. - (count as f64 * reduction / 100.) as f32).max(0.)
}

pub(crate) fn damage_factor(actor: Entity<'_>, kind: usize) -> f32 {
    if !supports(kind) {
        return 1.;
    }
    load(actor).map_or(1., |shields| {
        factor(
            shields.slots.len(),
            crate::config::get().ship_general_shield_damage_reduction,
        )
    })
}

pub(crate) fn use_actor(ctx: &mut UseMob<'_>) -> UseResult {
    match crate::ground_cannon::use_actor(ctx) {
        UseResult::Pass => {}
        result => return result,
    }
    // Ship.java:1225-1236 handles leads and sail interactions before shields.
    match leash::use_actor(ctx) {
        UseResult::Pass => {}
        result => return result,
    }
    let (Some(api), Some(actor), Some(player)) = (API.get(), ctx.mob, ctx.player) else {
        return UseResult::Pass;
    };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(uuid) = api.mobs.uuid(actor) else {
        return UseResult::Pass;
    };
    if !LIVE
        .lock()
        .unwrap()
        .get(&actor.id())
        .is_some_and(|live| live.uuid == uuid && supports(live.kind))
        || dockyard::working(ctx.world, actor)
    {
        return UseResult::Pass;
    }
    mount(ctx, api, actor, player)
}

pub(crate) struct MountRequest {
    player: i32,
    player_uuid: [u8; 16],
    creative: bool,
    payment: supplies::Debit,
    fitted: Stack,
}

fn plan_mount(before: Option<&[u8]>, stack: Stack) -> Option<Vec<u8>> {
    if !is_shield(&stack) {
        return None;
    }
    let shields = match before {
        Some(bytes) => decode(bytes)?,
        None => Shields::default(),
    };
    let anchor = (0..CAPACITY as u8).find(|slot| !shields.anchors.contains(slot))?;
    let (replacement, _) = change_from(before, anchor, Some(stack))?;
    Some(replacement)
}

fn mount(ctx: &UseMob<'_>, api: &Interfaces, actor: Entity<'_>, player: Entity<'_>) -> UseResult {
    if ctx.stack.count() == 0 || api.mobs.game_mode(player) == Some(3) {
        return UseResult::Pass;
    }
    let Some(before_hand) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Some(stack) = fastnbt::from_bytes::<Stack>(&before_hand)
        .ok()
        .and_then(single_shield)
    else {
        return UseResult::Pass;
    };
    let Some(shields) = load(actor) else {
        return UseResult::Fail;
    };
    if shields.slots.len() == CAPACITY {
        return UseResult::Pass;
    }
    let Some(slot) = (if ctx.main_hand {
        player.player_selected_slot()
    } else {
        Some(supplies::OFFHAND)
    }) else {
        return UseResult::Fail;
    };
    let Some(payment) = supplies::Slot::read(player, slot)
        .filter(|slot| slot.before == before_hand)
        .and_then(|slot| slot.debit(1))
    else {
        return UseResult::Fail;
    };
    let Some(player_uuid) = api.mobs.uuid(player).filter(|uuid| *uuid != [0; 16]) else {
        return UseResult::Fail;
    };
    let mut live = LIVE.lock().unwrap();
    let Some(entry) = live.get_mut(&actor.id()) else {
        return UseResult::Fail;
    };
    if entry.shield_mount.is_some() {
        return UseResult::Fail;
    }
    // Like two-material hand repairs, defer until the host releases the
    // staged hand so the named shield record and exact slot can commit together.
    entry.shield_mount = Some(MountRequest {
        player: player.id(),
        player_uuid,
        creative: ctx.creative,
        payment,
        fitted: stack,
    });
    UseResult::Success
}

pub(crate) fn finish_mount(api: &Interfaces, world: World<'_>, actor: Entity<'_>, uuid: [u8; 16]) {
    let request = LIVE
        .lock()
        .unwrap()
        .get_mut(&actor.id())
        .filter(|entry| entry.uuid == uuid && supports(entry.kind))
        .and_then(|entry| entry.shield_mount.take());
    let Some(request) = request else { return };
    if dockyard::working(world, actor) {
        return;
    }
    api.entities.with_entity(world, request.player, |player| {
        let Some(mode) = api.mobs.game_mode(player) else {
            return;
        };
        if api.mobs.uuid(player) != Some(request.player_uuid)
            || mode == 3
            || (mode == 1) != request.creative
        {
            return;
        }
        let (Some(hull), Some(rider)) = (actor.view(), player.view()) else {
            return;
        };
        let distance: f64 = hull
            .position
            .iter()
            .zip(rider.position)
            .map(|(a, b)| (a - b).powi(2))
            .sum();
        if !distance.is_finite() || distance > 64. {
            return;
        }
        let before = actor.data(KEY);
        let Some(after) = plan_mount(before.as_deref(), request.fitted) else {
            return;
        };
        let edits = [request.payment.edit()];
        if !api.transactions.compare(
            world,
            actor,
            uuid,
            (!request.creative).then_some(player),
            if request.creative { &[] } else { &edits },
            None,
            &[DataEdit {
                key: KEY,
                expected: before.as_deref(),
                replacement: Some(&after),
            }],
        ) {
            return;
        }
        let [x, y, z] = hull.position;
        api.effects.play_sound(
            world,
            [x, y + 4., z],
            "minecraft:block.wood.hit",
            SOUND_NEUTRAL,
            15.,
            1.5,
        );
    });
}
