//! Bridge the opt-in melee gates to synchronous SDK callbacks.

use std::{ptr, sync::OnceLock};

use moddedmc_api::abi;
use pumpkin_core::entity::{
    EntityBase,
    player::{
        Player,
        melee_admission::{
            SwingDecision, install_player_attack_permission, install_player_swing_policy,
            player_swing_progress,
        },
    },
};
use pumpkin_data::attributes::Attributes;
use pumpkin_util::Hand;

static CALLBACKS: crate::native::HookList<abi::PlayerMeleeActionFn> =
    crate::native::HookList::new();
static HOOKS_INSTALLED: OnceLock<bool> = OnceLock::new();

pub(super) unsafe extern "C" fn register(reg: abi::Reg, callback: abi::PlayerMeleeActionFn) -> i32 {
    // SAFETY: the host lends the active mod's staging registry for this call.
    let slot = &mut unsafe { crate::native::staging(reg) }
        .pre_actions
        .melee_admission;
    if slot.is_some() {
        return abi::code::DUPLICATE_ID;
    }
    *slot = Some(callback);
    abi::code::OK
}

pub(super) fn commit(callback: Option<abi::PlayerMeleeActionFn>) {
    let Some(callback) = callback else {
        return;
    };
    if *HOOKS_INSTALLED.get_or_init(|| {
        install_player_attack_permission(permits_attack)
            && install_player_swing_policy(swing_policy)
    }) {
        CALLBACKS.push(callback);
    } else {
        tracing::error!("moddedmc: native melee admission hooks are already installed");
    }
}

fn permits_attack(player: &Player, target: &dyn EntityBase) -> bool {
    dispatch(player, Hand::Right, Some(target)) != SwingDecision::Suppress
}

fn swing_policy(player: &Player, hand: Hand) -> SwingDecision {
    dispatch(player, hand, None)
}

fn dispatch(player: &Player, hand: Hand, target: Option<&dyn EntityBase>) -> SwingDecision {
    let Some(callbacks) = CALLBACKS.snapshot() else {
        return SwingDecision::Vanilla;
    };
    let world = player.world();
    let Some(server) = world.server.upgrade() else {
        return SwingDecision::Vanilla;
    };
    let speed = player
        .living_entity
        .get_attribute_value(&Attributes::ATTACK_SPEED);
    let entity: &dyn EntityBase = player;
    let context = abi::PlayerMeleeAction {
        world: ptr::from_ref(world.as_ref()).cast(),
        player: ptr::from_ref(&entity).cast(),
        target: target
            .as_ref()
            .map_or(ptr::null(), |entity| ptr::from_ref(entity).cast()),
        attack_strength: player.get_attack_cooldown_progress(
            f64::from(server.basic_config.tps),
            0.0,
            speed,
        ),
        swing_progress: player_swing_progress(player),
        main_hand: hand == Hand::Right,
    };

    let mut decision = SwingDecision::Vanilla;
    for callback in callbacks.iter() {
        // SAFETY: context, world and borrowed entity handles remain live for this dispatch.
        match unsafe { callback(&raw const context) } {
            abi::player_melee_action::SUPPRESS => return SwingDecision::Suppress,
            abi::player_melee_action::RESTART if target.is_none() => {
                decision = SwingDecision::Restart;
            }
            _ => {}
        }
    }
    decision
}
