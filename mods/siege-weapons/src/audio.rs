//! Release event identifiers with independently authored vanilla sound aliases.
use crate::physics::{BallistaPhase, CatapultPhase, Weapon, WeaponKind};

pub fn shot(kind: WeaponKind) -> (&'static str, f32) {
    match kind {
        WeaponKind::Catapult => ("siegeweapons:catapult_shot", 5.0),
        WeaponKind::Ballista => ("siegeweapons:ballista_shot", 3.0),
    }
}

pub fn loaded(kind: WeaponKind) -> (&'static str, f32) {
    match kind {
        WeaponKind::Catapult => ("siegeweapons:catapult_loaded", 5.0),
        WeaponKind::Ballista => ("siegeweapons:ballista_loaded", 3.0),
    }
}

fn draw_index(kind: WeaponKind, phase: u16) -> Option<u16> {
    match kind {
        WeaponKind::Ballista => (phase <= 5).then_some(phase),
        WeaponKind::Catapult => match phase {
            0..=3 => Some(phase),
            4..=6 => Some(4),
            7..=9 => Some(5),
            10..=15 => Some(phase - 4),
            _ => None,
        },
    }
}

/// Cue only on a progress boundary, never every tick or on a paused draw.
pub fn draw(before: &Weapon, after: &Weapon, cooldown: u16, triggering: bool) -> Option<String> {
    if cooldown > 1 || !triggering {
        return None;
    }
    let (kind, old, new, finished) = match (before, after) {
        (
            Weapon::Catapult {
                phase: CatapultPhase::Shot,
                loading_ticks: old,
                ..
            },
            Weapon::Catapult {
                phase,
                loading_ticks: new,
                ..
            },
        ) if matches!(phase, CatapultPhase::Shot | CatapultPhase::Loaded) => (
            WeaponKind::Catapult,
            *old,
            *new,
            *phase == CatapultPhase::Loaded,
        ),
        (
            Weapon::Ballista {
                phase: BallistaPhase::Unloaded,
                loading_ticks: old,
                ..
            },
            Weapon::Ballista {
                phase: BallistaPhase::Unloaded,
                loading_ticks: new,
                ..
            },
        ) => (WeaponKind::Ballista, *old, *new, false),
        _ => return None,
    };
    // The source plays before incrementing the ballista counter. For the
    // catapult the post-shot counter starts at -1, so our count of eligible
    // ticks likewise gives the sound phase before incrementing.
    if (!finished && new <= old) || old % 20 != 0 {
        return None;
    }
    let phase = draw_index(kind, old / 20)?;
    let weapon = match kind {
        WeaponKind::Catapult => "catapult",
        WeaponKind::Ballista => "ballista",
    };
    Some(format!("siegeweapons:{weapon}_draw_{phase}"))
}
