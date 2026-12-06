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
pub(crate) const DRAKKAR: usize = 4;
pub(crate) const CAPACITY: usize = 10;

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
        if ship.kind != DRAKKAR {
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
    if kind != DRAKKAR {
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
        .is_some_and(|live| live.uuid == uuid && live.kind == DRAKKAR)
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
        .filter(|entry| entry.uuid == uuid && entry.kind == DRAKKAR)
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

#[cfg(test)]
#[expect(clippy::unwrap_used, reason = "fixture assertions")]
mod tests {
    use super::*;

    #[test]
    fn protection_matches_release_configuration() {
        // Shieldable.java:119-137; DrakkarEntity.java:155-156.
        let default = crate::config::Config::default().ship_general_shield_damage_reduction;
        assert!((factor(0, default) - 1.).abs() < 0.00001);
        assert!((factor(6, default) - 0.82).abs() < 0.00001);
        assert!((factor(CAPACITY, default) - 0.7).abs() < 0.00001);
        let configured: crate::config::Config =
            serde_json::from_str(r#"{"shipGeneralShieldDamageReduction":12.5}"#).unwrap();
        assert!((factor(4, configured.ship_general_shield_damage_reduction) - 0.5).abs() < 0.00001);
        assert!((factor(4, -5.) - 1.2).abs() < 0.00001);
        assert!(factor(10, 15.).abs() < 0.00001);
    }

    #[test]
    fn mounting_from_a_stack_preserves_components_on_one_shield() {
        let mut stack = Stack::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(3)),
            (
                "components".into(),
                fastnbt::Value::Compound(HashMap::from([(
                    "minecraft:max_stack_size".into(),
                    fastnbt::Value::Int(16),
                )])),
            ),
        ]);
        let mounted = single_shield(stack.clone()).unwrap();
        stack.insert("count".into(), fastnbt::Value::Int(1));
        assert_eq!(mounted, stack);
        assert!(is_shield(&mounted));
    }

    #[test]
    fn saved_shields_preserve_components_and_reject_invalid_slots() {
        // Shieldable.java:47-52,93-114 saves complete stacks per slot.
        let shield = HashMap::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
            (
                "components".into(),
                fastnbt::Value::Compound(HashMap::from([(
                    "minecraft:damage".into(),
                    fastnbt::Value::Int(17),
                )])),
            ),
        ]);
        let full = Shields {
            slots: vec![shield.clone(); CAPACITY],
            anchors: (0..CAPACITY as u8).collect(),
        };
        assert_eq!(decode(&fastnbt::to_bytes(&full).unwrap()), Some(full));
        let sparse = Shields {
            slots: vec![shield.clone(), shield.clone()],
            anchors: vec![2, 9],
        };
        assert_eq!(decode(&fastnbt::to_bytes(&sparse).unwrap()), Some(sparse));
        let duplicate = Shields {
            slots: vec![shield.clone(), shield.clone()],
            anchors: vec![2, 2],
        };
        assert!(decode(&fastnbt::to_bytes(&duplicate).unwrap()).is_none());
        let overfilled = Shields {
            slots: vec![shield.clone(); CAPACITY + 1],
            anchors: Vec::new(),
        };
        assert!(decode(&fastnbt::to_bytes(&overfilled).unwrap()).is_none());
        let mut invalid = shield;
        invalid.insert("count".into(), fastnbt::Value::Int(2));
        let malformed = Shields {
            slots: vec![invalid],
            anchors: Vec::new(),
        };
        assert!(decode(&fastnbt::to_bytes(&malformed).unwrap()).is_none());
        assert!(decode(b"null").is_none());
    }

    #[test]
    fn previously_mounted_addon_shield_remains_recoverable() {
        let stack = Stack::from([
            (
                "id".into(),
                fastnbt::Value::String("addon:painted_shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        // No registry in unit tests: an unregistered item cannot be installed.
        assert!(single_shield(stack.clone()).is_none());
        let saved = Shields {
            slots: vec![stack.clone()],
            anchors: vec![4],
        };
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let (updated, returned) = change_from(Some(&bytes), 4, None).unwrap();
        assert_eq!(decode(&updated), Some(Shields::default()));
        assert_eq!(
            fastnbt::from_bytes::<Stack>(&returned.unwrap()).unwrap(),
            stack
        );
    }

    #[test]
    fn paid_fitting_uses_escrowed_item_after_tag_membership_changes() {
        let stack = Stack::from([
            (
                "id".into(),
                fastnbt::Value::String("addon:painted_shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        assert!(plan_mount(None, stack.clone()).is_none());
        let (mounted, returned) = change_from(None, 4, Some(stack.clone())).unwrap();
        assert!(returned.is_none());
        assert_eq!(decode(&mounted).unwrap().slots, vec![stack]);
    }

    #[test]
    fn field_mount_uses_first_vacant_anchor_and_rejects_a_full_hull() {
        let shield = Stack::from([
            (
                "id".into(),
                fastnbt::Value::String("minecraft:shield".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        let saved = Shields {
            slots: vec![shield.clone(), shield.clone()],
            anchors: vec![0, 2],
        };
        let bytes = fastnbt::to_bytes(&saved).unwrap();
        let after = plan_mount(Some(&bytes), shield.clone()).unwrap();
        assert_eq!(decode(&after).unwrap().anchors, vec![0, 2, 1]);
        let full = Shields {
            slots: vec![shield.clone(); CAPACITY],
            anchors: (0..CAPACITY as u8).collect(),
        };
        assert!(plan_mount(Some(&fastnbt::to_bytes(&full).unwrap()), shield).is_none());
        assert_eq!(decode(&bytes), Some(saved));
    }
}
