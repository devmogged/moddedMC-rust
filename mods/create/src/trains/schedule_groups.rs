//! ScheduleRuntime.tickConditions advances one step per alternative per tick.
use super::{
    carriage::Train,
    schedule_cargo::Threshold,
    schedule_conditions::{Progress, Settings},
};
use crate::release_factories::IDLE;
use moddedmc_api::{
    Pos,
    content::{Content, World},
};
use serde::{Deserialize, Serialize};

const MAX_GROUP_SAMPLE_BYTES: usize = 4096;

// Keep the original on-disk shape for existing single-condition schedules.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(super) enum Waits<T> {
    Single(T),
    Group { columns: Vec<Vec<T>> },
}

impl<T> Waits<T> {
    fn map<U>(&self, mut f: impl FnMut(&T) -> U) -> Waits<U> {
        match self {
            Self::Single(step) => Waits::Single(f(step)),
            Self::Group { columns } => Waits::Group {
                columns: columns
                    .iter()
                    .map(|steps| steps.iter().map(&mut f).collect())
                    .collect(),
            },
        }
    }
}

impl Waits<Settings> {
    /// ScheduleRuntime.estimateStayDuration uses the first all-delay alternative,
    /// not the shortest alternative or a guess at a redstone/cargo condition.
    pub(super) fn predicted_dwell(&self) -> Option<i32> {
        fn delay(step: &Settings) -> Option<i32> {
            if step.id != crate::release_factories::DELAY.0 {
                return None;
            }
            match super::schedule_wait::Wait::parse(step)? {
                super::schedule_wait::Wait::Delay(ticks) => i32::try_from(ticks).ok(),
                _ => None,
            }
        }
        match self {
            Self::Single(step) => delay(step),
            Self::Group { columns } => columns.iter().find_map(|column| {
                column
                    .iter()
                    .try_fold(0_i32, |sum, step| sum.checked_add(delay(step)?))
            }),
        }
    }

    pub(super) fn parse(text: &str) -> Option<Self> {
        if text.encode_utf16().count() > 128 || text.chars().any(char::is_control) {
            return None;
        }
        let mut columns = Vec::new();
        for column in text.split('|') {
            let mut steps = Vec::new();
            for step in column.split('&') {
                let step = step.trim();
                let (id, value) = step.split_once(' ').unwrap_or((step, ""));
                let id = if id.contains(':') {
                    id.to_owned()
                } else {
                    format!("create:{id}")
                };
                let settings = Settings {
                    id,
                    value: value.trim().into(),
                    sample: None,
                };
                if !settings.valid() {
                    return None;
                }
                steps.push(settings);
            }
            columns.push(steps);
        }
        Some(Self::Group { columns })
    }

    pub(super) fn valid(&self) -> bool {
        match self {
            Self::Single(step) => step.valid(),
            Self::Group { columns } => {
                !columns.is_empty()
                    && columns
                        .iter()
                        .all(|c| !c.is_empty() && c.iter().all(Settings::valid))
                    && self.text().encode_utf16().count() <= 128
                    && self.sample_bytes() <= MAX_GROUP_SAMPLE_BYTES
            }
        }
    }

    pub(super) fn sample_bytes(&self) -> usize {
        let size = |settings: &Settings| settings.sample.as_ref().map_or(0, Vec::len);
        match self {
            Self::Single(step) => size(step),
            Self::Group { columns } => columns.iter().flatten().map(size).sum(),
        }
    }

    pub(super) fn edit_cargo_sample(
        &mut self,
        column: usize,
        row: usize,
        sample: Option<Vec<i8>>,
    ) -> bool {
        let before = self.sample_bytes();
        let Self::Group { columns } = self else {
            return false;
        };
        let Some(step) = columns.get_mut(column).and_then(|steps| steps.get_mut(row)) else {
            return false;
        };
        if !Threshold::accepts_sample(&step.id) {
            return false;
        }
        let old = step.sample.as_ref().map_or(0, Vec::len);
        let new = sample.as_ref().map_or(0, Vec::len);
        if before.saturating_sub(old).saturating_add(new) > MAX_GROUP_SAMPLE_BYTES {
            return false;
        }
        let next = Settings {
            sample,
            ..step.clone()
        };
        if !next.valid() {
            return false;
        }
        *step = next;
        true
    }
    pub(super) fn text(&self) -> String {
        fn describe(step: &Settings) -> String {
            let id = step.id.strip_prefix("create:").unwrap_or(&step.id);
            if step.value.is_empty() {
                id.to_owned()
            } else {
                format!("{id} {}", step.value)
            }
        }
        match self {
            Self::Single(step) => describe(step),
            Self::Group { columns } => columns
                .iter()
                .map(|steps| steps.iter().map(describe).collect::<Vec<_>>().join("&"))
                .collect::<Vec<_>>()
                .join("|"),
        }
    }

    pub(super) fn start(&self) -> Waits<Progress> {
        self.map(|step| Progress::new(step.clone()))
    }
}

impl Waits<Progress> {
    pub(super) fn settings(&self) -> Waits<Settings> {
        self.map(|step| step.settings.clone())
    }

    pub(super) fn ready(&self) -> bool {
        match self {
            Self::Single(step) => step.ready,
            Self::Group { columns } => columns
                .iter()
                .any(|steps| !steps.is_empty() && steps.iter().all(|s| s.ready)),
        }
    }

    pub(super) fn status(&self) -> &str {
        let step = match self {
            Self::Single(step) => Some(step),
            Self::Group { columns } => columns
                .first()
                .and_then(|steps| steps.iter().find(|s| !s.ready)),
        };
        step.map(|step| step.status.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("Waiting for schedule condition")
    }

    pub(super) fn reset(&mut self) {
        match self {
            Self::Single(step) => step.reset(),
            Self::Group { columns } => columns.iter_mut().flatten().for_each(Progress::reset),
        }
    }

    pub(super) fn exchange(&mut self) -> Option<Self> {
        let idle = |s: &Progress| !s.ready && s.settings.id == IDLE.0;
        if self.ready()
            || !match &*self {
                Self::Single(step) => idle(step),
                Self::Group { columns } => columns.iter().flatten().any(idle),
            }
        {
            return None;
        }
        let before = self.clone();
        match self {
            Self::Single(step) => step.reset(),
            Self::Group { columns } => {
                for step in columns.iter_mut().flatten().filter(|s| idle(s)) {
                    step.reset();
                }
            }
        }
        Some(before)
    }

    pub(super) fn tick(
        &mut self,
        world: World<'_>,
        content: Content,
        train: &Train,
        station: Option<Pos>,
    ) -> bool {
        self.advance(|step| step.tick(world, content, train, station))
    }

    fn advance(&mut self, mut tick: impl FnMut(&mut Progress) -> bool) -> bool {
        if self.ready() {
            return false;
        }
        let columns = match self {
            Self::Single(step) => return tick(step),
            Self::Group { columns } => columns,
        };
        let mut changed = false;
        for steps in columns {
            let mut pending = steps.iter_mut().filter(|s| !s.ready);
            if let Some(current) = pending.next() {
                changed |= tick(current);
            }
            // Carriage clocks start at arrival, including when Idle is a later step.
            for idle in pending.filter(|s| s.settings.id == IDLE.0) {
                if let Some(elapsed) = idle.counter() {
                    idle.saved = elapsed.saturating_add(1).to_string();
                    changed = true;
                }
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timetable_uses_first_all_timed_column_and_sums_every_delay() {
        assert_eq!(
            Waits::parse("powered & delay 10s")
                .unwrap()
                .predicted_dwell(),
            None
        );
        assert_eq!(
            Waits::parse("powered | delay 3s & delay 2s | delay 1s")
                .unwrap()
                .predicted_dwell(),
            Some(100)
        );
    }

    #[test]
    fn cargo_group_edit_does_not_change_other_conditions_or_accept_malformed_sample() {
        let mut wait = Waits::parse("powered & item_threshold >10 | delay 5s").unwrap();
        let before = wait.clone();
        assert!(!wait.edit_cargo_sample(0, 0, Some(vec![0])));
        assert!(!wait.edit_cargo_sample(0, 1, Some(vec![0])));
        assert!(!wait.edit_cargo_sample(9, 0, None));
        assert!(!wait.edit_cargo_sample(1, 0, None));
        assert!(wait.edit_cargo_sample(0, 1, None));
        assert_eq!(wait, before);
    }

    #[test]
    fn alternatives_advance_in_parallel_but_each_steps_only_once_per_tick() {
        let plan = Waits::parse("powered & delay 1s | idle 3s & unloaded").unwrap();
        assert!(plan.valid());
        let mut waits = plan.start();
        let mut visits = Vec::new();
        waits.advance(|step| {
            visits.push(step.settings.id.clone());
            step.ready = step.settings.id == IDLE.0;
            true
        });
        assert_eq!(visits, ["create:powered", "create:idle"]);
        assert!(!waits.ready());
        let bytes = fastnbt::to_bytes(&waits).unwrap();
        let mut resumed: Waits<Progress> = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(resumed.settings(), plan);
        visits.clear();
        resumed.advance(|step| {
            visits.push(step.settings.id.clone());
            step.ready = true;
            true
        });
        assert_eq!(visits, ["create:powered", "create:unloaded"]);
        assert!(resumed.ready());
        resumed.reset();
        assert_eq!(resumed, plan.start());
        for text in [
            "",
            "powered|",
            "&powered",
            "delay 0s||unloaded",
            "unknown",
            "powered & delay 121s",
        ] {
            assert!(Waits::parse(text).is_none(), "{text}");
        }
    }

    #[test]
    fn a_later_idle_step_observes_exchanges_during_the_previous_step() {
        let mut waits = Waits::parse("powered & idle 1s").unwrap().start();
        for _ in 0..15 {
            waits.advance(|_| false);
        }
        let mut before = waits.exchange().unwrap();
        for (state, elapsed) in [(&mut before, 16), (&mut waits, 1)] {
            state.advance(|first| {
                first.ready = true;
                true
            });
            state.advance(|second| {
                assert_eq!(second.counter(), Some(elapsed));
                false
            });
        }
    }

    #[test]
    fn old_schedule_items_and_live_waits_keep_their_saved_context() {
        let step = Settings {
            id: "create:delay".into(),
            value: "5s".into(),
            sample: None,
        };
        let bytes = fastnbt::to_bytes(&step).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Waits<Settings>>(&bytes).unwrap(),
            Waits::Single(step.clone())
        );
        let mut progress = Progress::new(step);
        progress.saved = "99".into();
        progress.status = "One second".into();
        let bytes = fastnbt::to_bytes(&progress).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Waits<Progress>>(&bytes).unwrap(),
            Waits::Single(progress.clone())
        );
        progress.ready = true;
        let group = Waits::Group {
            columns: vec![vec![progress.clone()], vec![progress]],
        };
        let bytes = fastnbt::to_bytes(&group).unwrap();
        assert_eq!(
            fastnbt::from_bytes::<Waits<Progress>>(&bytes).unwrap(),
            group
        );
    }
}
