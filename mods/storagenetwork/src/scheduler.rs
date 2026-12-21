//! Bound the live automation window without moving IO transfers off their release phase.

use moddedmc_api::Pos;
use std::collections::HashMap;

const WINDOW: usize = 128;

#[derive(Default)]
pub(crate) struct Cable {
    next_due: u64,
    last_checked: Option<u64>,
    last_phase: Option<i64>,
}

impl Cable {
    pub(crate) fn new(tick: u64) -> Self {
        Self {
            next_due: tick,
            ..Self::default()
        }
    }

    pub(crate) fn reconsider(&mut self) {
        self.next_due = 0;
    }

    pub(crate) fn take(&mut self, tick: u64, world_phase: Option<i64>, interval: u64) -> bool {
        if tick < self.next_due {
            return false;
        }
        let interval = interval.max(1);
        if let Some(clock) = world_phase {
            // Upstream CapabilityImportExportDefault.canRunNow uses game time
            // modulo its speed ratio, not the age of this cable.
            let elapsed = clock.rem_euclid(interval as i64) as u64;
            self.next_due = tick.saturating_add(interval - elapsed);
            if elapsed != 0 || self.last_phase == Some(clock) {
                return false;
            }
            self.last_phase = Some(clock);
        } else {
            // Processing retains its separate relative scheduler.
            self.next_due = tick.saturating_add(interval);
        }
        true
    }
}

/// Repeated synchronized phases must not favor the same first 128 ports.
/// Select the least recently examined (new cables first), and keep the
/// existing compute cap. The rest keep their next check rather than moving
/// work into an off-phase tick.
pub(crate) fn candidates(ports: &mut HashMap<Pos, Cable>, tick: u64) -> Vec<Pos> {
    let mut due = ports
        .iter()
        .filter(|(_, cable)| tick >= cable.next_due)
        .map(|(&pos, cable)| (pos, cable.last_checked))
        .collect::<Vec<_>>();
    if due.len() > WINDOW {
        due.select_nth_unstable_by_key(WINDOW, |(p, age)| (*age, p.x, p.y, p.z));
        due.truncate(WINDOW);
    }
    due.into_iter()
        .map(|(pos, _)| {
            ports
                .get_mut(&pos)
                .expect("candidate is registered")
                .last_checked = Some(tick);
            pos
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installed_cables_wait_for_phase_and_live_speed_edits_reconsider() {
        let mut cable = Cable::new(7);
        assert!(!cable.take(7, Some(7), 90));
        assert!(!cable.take(89, Some(89), 90));
        assert!(cable.take(90, Some(90), 90));

        cable.reconsider();
        assert!(!cable.take(92, Some(92), 45));
        assert!(!cable.take(134, Some(134), 45));
        assert!(cable.take(135, Some(135), 45));
        cable.reconsider();
        assert!(!cable.take(135, Some(135), 45));
    }

    #[test]
    fn synchronized_cables_keep_the_bound_and_do_not_starve() {
        let mut ports = (0..300)
            .map(|x| (Pos { x, y: 0, z: 0 }, Cable::default()))
            .collect::<HashMap<_, _>>();
        let mut visited = std::collections::HashSet::new();
        for tick in [90, 180, 270] {
            let group = candidates(&mut ports, tick);
            assert_eq!(group.len(), WINDOW);
            visited.extend(group);
        }
        assert_eq!(visited.len(), 300);
    }
}
