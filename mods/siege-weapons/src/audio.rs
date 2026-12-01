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
pub fn draw(before: &Weapon, after: &Weapon, cooldown: u16) -> Option<String> {
    if cooldown > 1 {
        return None;
    }
    let (kind, old, new) = match (before, after) {
        (
            Weapon::Catapult {
                phase: CatapultPhase::Shot | CatapultPhase::Loading,
                loading_ticks: old,
                ..
            },
            Weapon::Catapult {
                phase: CatapultPhase::Loading,
                loading_ticks: new,
                ..
            },
        ) => (WeaponKind::Catapult, *old, *new),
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
        ) => (WeaponKind::Ballista, *old, *new),
        _ => return None,
    };
    if new <= old {
        return None;
    }
    if old != 0 && old / 20 == new / 20 && cooldown != 1 {
        return None;
    }
    let phase = draw_index(kind, new / 20)?;
    let weapon = match kind {
        WeaponKind::Catapult => "catapult",
        WeaponKind::Ballista => "ballista",
    };
    Some(format!("siegeweapons:{weapon}_draw_{phase}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_release_draw_id_has_an_alias_and_progress_does_not_repeat() {
        let aliases: serde_json::Value =
            serde_json::from_str(include_str!("../resources/assets/siegeweapons/sounds.json"))
                .unwrap();
        assert_eq!(aliases.as_object().unwrap().len(), 24);
        for (kind, name, count) in [
            (WeaponKind::Catapult, "catapult", 16),
            (WeaponKind::Ballista, "ballista", 6),
        ] {
            for phase in 0..count {
                let index = draw_index(kind, phase).unwrap();
                assert!(aliases[format!("{name}_draw_{index}")].is_object());
            }
        }
        let ballista = |loading_ticks| Weapon::Ballista {
            phase: BallistaPhase::Unloaded,
            ammunition: None,
            loading_ticks,
        };
        assert_eq!(
            draw(&ballista(0), &ballista(1), 0).as_deref(),
            Some("siegeweapons:ballista_draw_0")
        );
        assert_eq!(
            draw(&ballista(19), &ballista(20), 0).as_deref(),
            Some("siegeweapons:ballista_draw_1")
        );
        assert!(draw(&ballista(20), &ballista(21), 0).is_none());
        assert!(draw(&ballista(20), &ballista(20), 0).is_none());
        assert!(draw(&ballista(19), &ballista(20), 2).is_none());
    }
}
