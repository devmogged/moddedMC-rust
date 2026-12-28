//! Create's built-in waits share the same saved progress as add-on conditions.
use super::{
    carriage::Train,
    schedule_cargo::Threshold,
    schedule_conditions::{Progress, Settings, resource_id},
    station,
};
use crate::release_factories::{
    DELAY, FLUID_THRESHOLD, IDLE, ITEM_THRESHOLD, PLAYER_COUNT, POWERED, REDSTONE_LINK,
    TIME_OF_DAY, UNLOADED,
};
use crate::{linked_controller::Key, redstone_link::Frequency};
use moddedmc_api::{
    Pos,
    content::{Content, World},
};

pub(super) enum Wait {
    Delay(u32),
    Idle(u32),
    Cargo(Threshold),
    Time { target: i64, rotation: i64 },
    Players { target: usize, at_least: bool },
    Powered,
    Link { key: Key, inverted: bool },
    Unloaded,
}

fn number(text: &str, max: u32) -> Option<u32> {
    if !text.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    text.parse::<u32>().ok().filter(|&n| n <= max)
}

fn frequency(text: &str) -> Option<Frequency> {
    if text == "-" {
        return Some(Frequency::of(&fastnbt::nbt!({})));
    }
    let (id, dye) = match text.split_once('#') {
        Some((item, rgb)) if rgb.len() == 6 && rgb.bytes().all(|b| b.is_ascii_hexdigit()) => {
            (item, i32::from_str_radix(rgb, 16).ok()?)
        }
        Some(_) => return None,
        None => (text, -1),
    };
    if !resource_id(id)
        || id == "minecraft:air"
        || crate::millstone::max_count(&fastnbt::nbt!({"id":id,"count":1i32})) <= 0
    {
        return None;
    }
    Some(Frequency::from_sample(
        &moddedmc_api::services::create_wireless_inputs::FrequencySample {
            item: Some(id.to_owned()),
            dye,
        },
    ))
}

impl Wait {
    pub(super) fn parse(settings: &Settings) -> Option<Self> {
        if settings.sample.is_some() && !Threshold::accepts_sample(&settings.id) {
            return None;
        }
        let text = settings.value.trim();
        if settings.id == DELAY.0 || settings.id == IDLE.0 {
            let (amount, unit) = [("t", 1), ("s", 20), ("min", 1200)]
                .into_iter()
                .find_map(|(suffix, unit)| text.strip_suffix(suffix).map(|n| (n, unit)))?;
            let ticks = number(amount, 120)? * unit;
            return Some(if settings.id == IDLE.0 {
                Self::Idle(ticks)
            } else {
                Self::Delay(ticks)
            });
        }
        if settings.id == ITEM_THRESHOLD.0 || settings.id == FLUID_THRESHOLD.0 {
            return Threshold::from_settings(settings, settings.id == FLUID_THRESHOLD.0)
                .map(Self::Cargo);
        }
        if settings.id == PLAYER_COUNT.0 {
            let (value, at_least) = match text.strip_prefix(">=") {
                Some(n) => (n, true),
                None => (text.strip_prefix('=').unwrap_or(text), false),
            };
            return Some(Self::Players {
                target: number(value, 20)? as usize,
                at_least,
            });
        }
        if settings.id == REDSTONE_LINK.0 {
            let mut fields = text.split_ascii_whitespace();
            let inverted = match fields.next()? {
                "powered" => false,
                "unpowered" => true,
                _ => return None,
            };
            let first = frequency(fields.next().unwrap_or("-"))?;
            let second = frequency(fields.next().unwrap_or("-"))?;
            return fields.next().is_none().then_some(Self::Link {
                key: (first, second),
                inverted,
            });
        }
        if settings.id == POWERED.0 && text.is_empty() {
            return Some(Self::Powered);
        }
        if settings.id == UNLOADED.0 && text.is_empty() {
            return Some(Self::Unloaded);
        }
        if settings.id != TIME_OF_DAY.0 {
            return None;
        }
        let (clock, frequency) = text.split_once(' ').unwrap_or((text, "24h"));
        let rotation = match frequency {
            "24h" => 24000,
            "12h" => 12000,
            "6h" => 6000,
            "4h" => 4000,
            "3h" => 3000,
            "2h" => 2000,
            "1h" => 1000,
            "45m" => 750,
            "30m" => 500,
            "15m" => 250,
            _ => return None,
        };
        let (hours, minutes) = clock.split_once(':')?;
        let hour = number(hours, 23)?;
        let minute = number(minutes, 59)?;
        // Minecraft starts the day at 06:00. Create rounds the minute up
        // before taking the remainder for the selected rotation.
        let target = i64::from((hour + 18) % 24 * 1000 + (minute * 1000).div_ceil(60)) % rotation;
        Some(Self::Time { target, rotation })
    }

    pub(super) fn tick(
        self,
        world: World<'_>,
        content: Content,
        train: &Train,
        station: Option<Pos>,
        progress: &mut Progress,
    ) -> bool {
        let (ready, status) = match self {
            Self::Unloaded => (
                station.and_then(|pos| world.entity_ticking(pos)) == Some(false),
                "Waiting for chunk unload".into(),
            ),
            Self::Players { target, at_least } => {
                let Some(present) = train.player_passengers(world) else {
                    return progress.set_error("Cannot count train passengers");
                };
                (
                    present == target || at_least && present > target,
                    format!("Passengers: {present}/{target}"),
                )
            }
            Self::Link { key, inverted } => (
                crate::redstone_link::any_loaded_power(world, &key) != inverted,
                if inverted {
                    "Waiting for link off"
                } else {
                    "Waiting for link on"
                }
                .into(),
            ),
            Self::Powered => {
                let powered = station.is_some_and(|pos| {
                    world
                        .block_state(pos)
                        .is_some_and(|id| station::is_station_state(content, id))
                        && world.has_neighbor_signal(pos)
                });
                (powered, "Waiting for redstone".into())
            }
            Self::Time { target, rotation } => {
                let Some(day) = world.day_time() else {
                    return false;
                };
                clock_status(day.ticks, target, rotation)
            }
            Self::Delay(ticks) => return delay(progress, ticks),
            Self::Idle(ticks) => return idle(progress, ticks),
            Self::Cargo(threshold) => return threshold.tick(train, progress),
        };
        let changed = ready || progress.status != status;
        progress.ready = ready;
        progress.status = status;
        changed
    }
}

fn clock_status(time: i64, target: i64, rotation: i64) -> (bool, String) {
    let diff = time % rotation - target;
    let departure = (time.rem_euclid(24000) + (-diff).rem_euclid(rotation)) % 24000;
    let hour = (departure / 1000 + 6) % 24;
    let minute = departure % 1000 * 60 / 1000;
    (
        (0..=40).contains(&diff),
        format!("Departs at {hour:02}:{minute:02}"),
    )
}

fn delay(progress: &mut Progress, ticks: u32) -> bool {
    let Some(elapsed) = progress.counter() else {
        return progress.set_error("Invalid schedule delay");
    };
    // ScheduledDelay tests the previous counter before incrementing.
    if elapsed >= ticks {
        progress.ready = true;
    } else {
        progress.saved = (elapsed + 1).to_string();
        progress.status = format!("Departs in {}", remaining(ticks - elapsed - 1));
    }
    true
}

fn idle(progress: &mut Progress, ticks: u32) -> bool {
    let Some(elapsed) = progress.counter() else {
        return progress.set_error("Invalid cargo idle time");
    };
    // IdleCargoCondition reads the minimum before the runtime advances each carriage clock.
    if elapsed > ticks {
        progress.ready = true;
    } else {
        progress.status = format!("Cargo Idle for {}", remaining(ticks - elapsed));
        progress.saved = (elapsed + 1).to_string();
    }
    true
}

fn remaining(left: u32) -> String {
    let (n, unit) = if left >= 1200 {
        (left / 1200, "minute")
    } else {
        (left.div_ceil(100) * 5, "second")
    };
    let plural = if n == 1 { "" } else { "s" };
    format!("{n} {unit}{plural}")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn settings(id: &str, value: &str) -> Settings {
        Settings {
            id: id.into(),
            value: value.into(),
            sample: None,
        }
    }

    #[test]
    fn passenger_count_distinguishes_exact_and_at_least_and_bounds_the_scroll_input() {
        let parse = |value| Wait::parse(&settings(PLAYER_COUNT.0, value));
        assert!(matches!(
            parse("=0"),
            Some(Wait::Players {
                target: 0,
                at_least: false
            })
        ));
        assert!(matches!(
            parse(">=20"),
            Some(Wait::Players {
                target: 20,
                at_least: true
            })
        ));
        for value in ["", "-1", ">=21", ">1", "1.5", "=1 mob"] {
            assert!(parse(value).is_none());
        }
    }

    #[test]
    fn scheduled_delay_resumes_at_the_pre_increment_boundary() {
        let mut progress = Progress::new(settings(DELAY.0, "2t"));
        assert!(delay(&mut progress, 2) && !progress.ready);
        let bytes = fastnbt::to_bytes(&progress).unwrap();
        let mut resumed: Progress = fastnbt::from_bytes(&bytes).unwrap();
        assert!(delay(&mut resumed, 2) && !resumed.ready);
        assert!(delay(&mut resumed, 2) && resumed.ready);
        resumed.reset();
        assert!(delay(&mut resumed, 0) && resumed.ready);
        assert!(matches!(
            Wait::parse(&settings(DELAY.0, "120min")),
            Some(Wait::Delay(144000))
        ));
        for value in ["121s", "-1t", "NaN", "0.1min", "1m"] {
            assert!(Wait::parse(&settings(DELAY.0, value)).is_none());
        }
    }

    #[test]
    fn cargo_idle_has_a_strict_boundary_and_exchange_resets_the_saved_counter() {
        let mut progress = Progress::new(settings(IDLE.0, "2t"));
        for _ in 0..3 {
            assert!(idle(&mut progress, 2) && !progress.ready);
        }
        let bytes = fastnbt::to_bytes(&progress).unwrap();
        let mut resumed: Progress = fastnbt::from_bytes(&bytes).unwrap();
        assert!(idle(&mut resumed, 2) && resumed.ready);
        progress.reset();
        assert!(idle(&mut progress, 0) && !progress.ready);
        assert!(idle(&mut progress, 0) && progress.ready);
    }

    #[test]
    fn clock_rounds_up_and_does_not_wrap_the_forty_tick_grace_period() {
        let Some(Wait::Time { target, rotation }) =
            Wait::parse(&settings(TIME_OF_DAY.0, "07:01 2h"))
        else {
            panic!("valid clock");
        };
        assert_eq!((target, rotation), (1017, 2000));
        assert!(!clock_status(3016, target, rotation).0);
        assert!(clock_status(3017, target, rotation).0);
        assert!(clock_status(3057, target, rotation).0);
        assert!(!clock_status(3058, target, rotation).0);
        assert!(!clock_status(0, 249, 250).0);
        assert_eq!(clock_status(23999, 0, 24000).1, "Departs at 06:00");
        for value in ["24:00", "6:60", "7:15 5h", "08:00 2h invalid"] {
            assert!(Wait::parse(&settings(TIME_OF_DAY.0, value)).is_none());
        }
    }
}
