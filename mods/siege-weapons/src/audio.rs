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
            draw(&ballista(0), &ballista(1), 0, true).as_deref(),
            Some("siegeweapons:ballista_draw_0")
        );
        assert_eq!(
            draw(&ballista(20), &ballista(21), 0, true).as_deref(),
            Some("siegeweapons:ballista_draw_1")
        );
        assert!(draw(&ballista(19), &ballista(20), 0, true).is_none());
        assert!(draw(&ballista(20), &ballista(20), 0, false).is_none());
        assert!(draw(&ballista(20), &ballista(21), 2, true).is_none());
    }

    #[test]
    fn catapult_cues_count_only_eligible_draw_ticks_and_repeat_grouped_samples() {
        use crate::physics::{Ammunition, Machine};
        let operator = [1; 16];
        let mut machine = Machine::new(WeaponKind::Catapult, operator, 0.0).unwrap();
        assert!(machine.load_ammunition(Ammunition::Cobble));
        machine.tick(true, [0.0; 3], operator);
        assert_eq!(machine.tick(true, [0.0; 3], operator).len(), 1);
        let mut cues = Vec::new();
        for tick in 1..=261 {
            let before = machine.weapon.clone();
            let cooldown = machine.cooldown;
            machine.tick(true, [0.0; 3], operator);
            if let Some(cue) = draw(&before, &machine.weapon, cooldown, machine.triggering) {
                cues.push((tick, cue));
            }
            if machine.ready_for_ammunition() {
                break;
            }
        }
        assert!(machine.ready_for_ammunition());
        assert_eq!(
            cues,
            [0, 1, 2, 3, 4, 4, 4, 5, 5, 5, 6, 7]
                .into_iter()
                .enumerate()
                .map(|(phase, sample)| (
                    30 + phase * 20,
                    format!("siegeweapons:catapult_draw_{sample}")
                ))
                .collect::<Vec<_>>()
        );
    }
}
