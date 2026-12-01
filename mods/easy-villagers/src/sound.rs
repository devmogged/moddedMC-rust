//! Station sounds from Easy Villagers 1.1.49, played in the blocks category.
use crate::{RUNTIME, config};
use moddedmc_api::{Pos, content::World, effects::SOUND_BLOCKS};

pub(crate) const AMBIENT: &str = "minecraft:entity.villager.ambient";
pub(crate) const ZOMBIE: &str = "minecraft:entity.zombie.ambient";
pub(crate) const ZOMBIE_VILLAGER: &str = "minecraft:entity.zombie_villager.ambient";
pub(crate) const CELEBRATE: &str = "minecraft:entity.villager.celebrate";
pub(crate) const YES: &str = "minecraft:entity.villager.yes";
pub(crate) const NO: &str = "minecraft:entity.villager.no";
pub(crate) const FARMER: &str = "minecraft:entity.villager.work_farmer";

pub(crate) fn play(world: World<'_>, pos: Pos, sound: &str) {
    if let Some(runtime) = RUNTIME.get() {
        runtime.effects.play_sound(
            world,
            [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y) + 0.5,
                f64::from(pos.z) + 0.5,
            ],
            sound,
            SOUND_BLOCKS,
            1.0,
            1.0,
        );
    }
}

// Sample the source's one-in-forty chance at each eligible game tick covered
// by the existing batch. Distinct channels get independent draws.
fn ambient_count(pos: Pos, now: i64, step: u64, amount: u64, channel: u64) -> usize {
    if now < 0 {
        return 0;
    }
    let now = now as u64;
    let first = now.saturating_sub(step.saturating_sub(1));
    (first..=now)
        .filter(|tick| tick.is_multiple_of(amount))
        .filter(|tick| {
            let mut seed = tick.wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ (pos.x as u64).rotate_left(13)
                ^ (pos.y as u64).rotate_left(29)
                ^ (pos.z as u64).rotate_left(47)
                ^ channel.wrapping_mul(0xbf58_476d_1ce4_e5b9);
            seed = (seed ^ (seed >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            seed = (seed ^ (seed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
            (seed ^ (seed >> 31)).is_multiple_of(40)
        })
        .count()
}

pub(crate) fn ambient(world: World<'_>, pos: Pos, now: i64, step: u64, sound: &str) {
    let channel = match sound {
        ZOMBIE => 1,
        ZOMBIE_VILLAGER => 2,
        _ => 0,
    };
    for _ in 0..ambient_count(pos, now, step, config::get().villager_sound_amount, channel) {
        play(world, pos, sound);
    }
}

pub(crate) fn work(world: World<'_>, pos: Pos, workstation: &str) {
    if let Some(profession) = crate::station::workstation_profession(workstation)
        .and_then(|id| id.strip_prefix("minecraft:"))
    {
        play(
            world,
            pos,
            &format!("minecraft:entity.villager.work_{profession}"),
        );
    }
}

pub(crate) fn trader_install(
    world: World<'_>,
    pos: Pos,
    workstation: Option<&str>,
    profession: Option<&str>,
) {
    match workstation {
        None => play(world, pos, CELEBRATE),
        Some(id)
            if crate::station::workstation_profession(id) == profession && profession.is_some() =>
        {
            work(world, pos, id)
        }
        Some(_) => play(world, pos, NO),
    }
}

pub(crate) fn converter_phase(progress: i64, converting_time: i64) -> &'static str {
    if (60..120 + converting_time).contains(&progress) {
        ZOMBIE_VILLAGER
    } else {
        AMBIENT
    }
}

pub(crate) fn converter_cues(
    before: i64,
    after: i64,
    converting_time: i64,
) -> impl Iterator<Item = &'static str> {
    [
        (60, "minecraft:entity.zombie.infect"),
        (120, "minecraft:entity.zombie_villager.cure"),
        (
            120 + converting_time,
            "minecraft:entity.zombie_villager.converted",
        ),
    ]
    .into_iter()
    .filter_map(move |(threshold, sound)| {
        (before < threshold && after >= threshold).then_some(sound)
    })
}

pub(crate) fn iron_cues(
    before: i64,
    after: i64,
    duration: i64,
) -> impl Iterator<Item = &'static str> {
    let spawn = duration - 200;
    (before.saturating_add(1).max(spawn)..=after.min(duration)).filter_map(move |tick| {
        if tick == spawn {
            Some(ZOMBIE)
        } else if tick == duration {
            Some("minecraft:entity.iron_golem.death")
        } else if tick > spawn && tick < duration && tick % 20 == 0 {
            Some("minecraft:entity.iron_golem.hurt")
        } else {
            None
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ambient_batch_preserves_eligible_draws() {
        let pos = Pos { x: 4, y: 70, z: -3 };
        for amount in [1, 7, 20, 57] {
            let single: usize = (1..=2000)
                .map(|t| ambient_count(pos, t, 1, amount, 0))
                .sum();
            let batch: usize = (20..=2000)
                .step_by(20)
                .map(|t| ambient_count(pos, t, 20, amount, 0))
                .sum();
            assert_eq!(single, batch);
        }
    }

    #[test]
    fn source_phase_cues_cross_once() {
        assert_eq!(converter_phase(59, 6000), AMBIENT);
        assert_eq!(converter_phase(60, 6000), ZOMBIE_VILLAGER);
        assert_eq!(converter_phase(6120, 6000), AMBIENT);
        assert_eq!(
            converter_cues(55, 75, 6000).collect::<Vec<_>>(),
            ["minecraft:entity.zombie.infect"]
        );
        assert_eq!(converter_cues(75, 95, 6000).count(), 0);
        assert_eq!(iron_cues(4591, 4611, 4800).collect::<Vec<_>>(), [ZOMBIE]);
        assert_eq!(
            iron_cues(4611, 4631, 4800).collect::<Vec<_>>(),
            ["minecraft:entity.iron_golem.hurt"]
        );
        assert_eq!(
            iron_cues(4791, 4800, 4800).collect::<Vec<_>>(),
            ["minecraft:entity.iron_golem.death"]
        );
    }
}
