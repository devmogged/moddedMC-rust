//! Station sounds from Easy Villagers 1.1.49, played in the blocks category.
use crate::{RUNTIME, config};
use moddedmc_api::{Pos, content::World, effects::SOUND_BLOCKS};
use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{LazyLock, Mutex},
};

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

static INVENTORY_SAMPLE: LazyLock<Mutex<HashMap<&'static str, i64>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn inventory_opportunity(tick: i64, player: i32, slot: u32) -> bool {
    let mut seed = DefaultHasher::new();
    (tick, player, slot).hash(&mut seed);
    seed.finish().is_multiple_of(40)
}

pub(crate) fn inventory(world: World<'_>) {
    let settings = config::get();
    if !settings.villager_inventory_sounds {
        return;
    }
    let (Some(runtime), Some(now), Some(dimension)) =
        (RUNTIME.get(), world.game_time(), world.dimension_id())
    else {
        return;
    };
    if now < 0 || !(now as u64).is_multiple_of(settings.villager_sound_amount) {
        return;
    }
    // A frozen world can run repeated host callbacks at the same game time.
    {
        let Ok(mut last) = INVENTORY_SAMPLE.lock() else {
            return;
        };
        if last.insert(dimension, now) == Some(now) {
            return;
        }
    }
    for id in runtime.entities.players(world) {
        runtime.entities.with_entity(world, id, |player| {
            if player.flags() & moddedmc_api::entities::ENTITY_ALIVE == 0 {
                return;
            }
            let Some(view) = player.view() else { return };
            // Sample first; inspect only the selected slots. One independent
            // opportunity per capsule, including the offhand.
            for slot in 0..=40 {
                if inventory_opportunity(now, id, slot)
                    && player.player_inventory_item(slot).as_deref() == Some(crate::ITEM)
                {
                    runtime.effects.play_player_sound(
                        player,
                        view.position,
                        AMBIENT,
                        SOUND_BLOCKS,
                        1.0,
                        1.0,
                    );
                }
            }
        });
    }
}

pub(crate) fn work(world: World<'_>, pos: Pos, workstation: &str) {
    if let Some(id) = crate::station::workstation_profession(workstation)
        && let Some(profession) = id.strip_prefix("minecraft:").filter(|name| *name != "none")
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
            if crate::station::workstation_profession(id).as_deref() == profession
                && profession.is_some() =>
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
