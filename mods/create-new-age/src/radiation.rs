//! Release 1.2.0 radiation tick policy. The host must own effect lifetime,
//! persistence and application; this module does not substitute vanilla poison.

#[derive(Debug, PartialEq)]
pub struct Tick {
    pub geiger_pitch: Option<f32>,
    pub nausea: Option<(i32, i32)>,
    pub fatigue: Option<(i32, i32)>,
    pub magic_damage: Option<f32>,
}

pub fn tick(
    settings: &crate::config::Settings,
    amplifier: i32,
    entity_age: i32,
    player: bool,
    nausea_remaining: Option<i32>,
    fatigue_remaining: Option<i32>,
    mut random: impl FnMut() -> f32,
) -> Tick {
    let geiger_pitch = if settings.geiger && random() < 0.15 + amplifier as f32 * 0.10 && player {
        Some(0.95 + random() * 0.10)
    } else {
        None
    };
    Tick {
        geiger_pitch,
        nausea: (settings.nausea && nausea_remaining.is_none_or(|n| n < 100))
            .then_some((400, amplifier)),
        fatigue: fatigue_remaining
            .is_none_or(|n| n < 100)
            .then_some((300, amplifier + 1)),
        magic_damage: (entity_age % 40 == 0).then_some(1. + amplifier as f32),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn released_tick_thresholds() {
        let settings = crate::config::DEFAULT;
        let t = tick(&settings, 2, 40, true, Some(99), Some(100), || 0.);
        assert_eq!(t.geiger_pitch, Some(0.95));
        assert_eq!(t.nausea, Some((400, 2)));
        assert_eq!(t.fatigue, None);
        assert_eq!(t.magic_damage, Some(3.));
        let t = tick(&settings, 2, 39, false, Some(100), None, || 0.);
        assert_eq!(t.geiger_pitch, None);
        assert_eq!(t.nausea, None);
        assert_eq!(t.fatigue, Some((300, 3)));
        assert_eq!(t.magic_damage, None);
    }
}
