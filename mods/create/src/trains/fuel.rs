//! Add-on liquid fuel supplies the same persisted burn counter as Create trains.
use std::sync::OnceLock;

use moddedmc_api::services::create_tracks::FuelTicks;

use super::carriage::Train;
use crate::fluids::mounted_tank;

struct Policy {
    family: String,
    amount: u32,
    require_fuel: bool,
    ticks: FuelTicks,
}

static POLICY: OnceLock<Policy> = OnceLock::new();

const POWERED_TOP_SPEED: f64 = 2.0;
const POWERED_TURN_SPEED: f64 = 1.0;
const EMPTY_FUEL_DIVISOR: f64 = 20.0;

pub(super) fn declare(family: &str, amount: u32, require_fuel: bool, ticks: FuelTicks) -> bool {
    if !family.contains(':') || !(1..=i32::MAX as u32).contains(&amount) {
        return false;
    }
    POLICY
        .set(Policy {
            family: family.to_owned(),
            amount,
            require_fuel,
            ticks,
        })
        .is_ok()
}

pub(super) fn burn(train: &mut Train, backwards: bool) {
    if train.portable_definition().is_some() {
        return;
    }
    let Some(policy) = POLICY.get() else {
        return;
    };
    if train.fuel_ticks > 0 {
        train.fuel_ticks -= 1;
        return;
    }
    let count = train.carriages.len();
    for index in 0..count {
        let at = if backwards { count - index - 1 } else { index };
        let ticks = mounted_tank::burn_fuel(
            &mut train.carriages[at].blocks,
            &policy.family,
            policy.amount,
            |fluid| {
                // SAFETY: the declared callback borrows this ID for only the call.
                unsafe { (policy.ticks)(fluid.into()) }
            },
        );
        train.fuel_ticks = train.fuel_ticks.saturating_add(ticks).min(i32::MAX as u32);
    }
}

/// Stock powered limits and Railways' realistic empty-fuel reduction.
pub(super) fn speed_limit(train: &Train, turning: bool, base: f64) -> f64 {
    if let Some(vehicle) = train.portable_definition() {
        base * if turning {
            vehicle.turn_scale
        } else {
            vehicle.speed_scale
        }
    } else if train.fuel_ticks > 0 {
        if turning {
            POWERED_TURN_SPEED
        } else {
            POWERED_TOP_SPEED
        }
    } else if POLICY.get().is_some_and(|policy| policy.require_fuel) {
        base / EMPTY_FUEL_DIVISOR
    } else {
        base
    }
}

pub(super) fn acceleration(train: &Train, increasing: bool, base: f64) -> f64 {
    if increasing
        && train.portable_definition().is_none()
        && train.fuel_ticks == 0
        && POLICY.get().is_some_and(|policy| policy.require_fuel)
    {
        base / EMPTY_FUEL_DIVISOR
    } else {
        base
    }
}
