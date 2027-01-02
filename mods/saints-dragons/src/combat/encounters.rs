//! The damage window in DragonEncounterMemory is independent of the one-shot
//! hurt event. A previously consumed hit can still win a later comparison.
use std::collections::VecDeque;

type Uuid = [u8; 16];
const CAPACITY: usize = 8;
const WINDOW: i64 = 100;
const RETENTION: i64 = 1_800;

// DragonImpressions.recordHurt uses raw damage for severity, independently
// of the health and absorption actually lost in the damage window.
pub(crate) fn severity(amount: f32, max_health: f32) -> f32 {
    (amount / (max_health * 0.25).max(1.0)).clamp(0.25, 1.0)
}

#[derive(Default)]
pub(crate) struct Encounters {
    attackers: Vec<Attacker>,
    next_scan: i64,
    retaining: bool,
}

struct Attacker {
    id: Uuid,
    last_contact: i64,
    severity: f32,
    hits: VecDeque<(i64, f64)>,
}

impl Attacker {
    fn recent(&self, now: i64) -> bool {
        now - self.last_contact < RETENTION
    }

    fn discard_old_hits(&mut self, now: i64) {
        while self.hits.front().is_some_and(|&(at, _)| now - at >= WINDOW) {
            self.hits.pop_front();
        }
    }

    fn damage(&self, now: i64) -> f64 {
        self.hits
            .iter()
            .map(|&(at, amount)| amount * (1.0 - (now - at) as f64 / WINDOW as f64))
            .sum()
    }
}

impl Encounters {
    pub(crate) fn record(&mut self, id: Uuid, now: i64, damage: f32, severity: f32) {
        self.attackers.retain(|a| a.recent(now));
        // Re-insertion moves this attacker to the end of the release's LinkedHashMap.
        let mut attacker = if let Some(i) = self.attackers.iter().position(|a| a.id == id) {
            self.attackers.remove(i)
        } else {
            if self.attackers.len() == CAPACITY
                && let Some((i, _)) = self
                    .attackers
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, a)| a.last_contact)
            {
                self.attackers.remove(i);
            }
            Attacker {
                id,
                last_contact: now,
                severity,
                hits: VecDeque::new(),
            }
        };
        attacker.last_contact = now;
        attacker.severity = attacker.severity.max(severity);
        attacker.discard_old_hits(now);
        if damage.is_finite() && damage > 0.0 {
            if let Some((at, total)) = attacker.hits.back_mut()
                && *at == now
            {
                *total += f64::from(damage);
            } else {
                attacker.hits.push_back((now, f64::from(damage)));
            }
        }
        self.attackers.push(attacker);
    }

    pub(crate) fn contact(&mut self, id: Uuid, now: i64) {
        if let Some(attacker) = self
            .attackers
            .iter_mut()
            .find(|a| a.id == id && a.recent(now))
        {
            attacker.last_contact = now;
        }
    }

    // A target selected by this scan can be lost before the next one.
    pub(crate) fn acquired(&mut self) {
        if !self.attackers.is_empty() {
            self.retaining = true;
        }
    }

    // Copy at most eight scores so entity lookups never run under the memory lock.
    pub(crate) fn scan(&mut self, now: i64, fresh: bool, retaining: bool) -> Option<Scores> {
        let lost = self.retaining && !retaining;
        self.retaining = retaining;
        if self.attackers.is_empty() || (!fresh && !lost && now < self.next_scan) {
            return None;
        }
        self.next_scan = now + 5;
        self.attackers.retain(|a| a.recent(now));
        if self.attackers.is_empty() {
            return None;
        }
        let mut scores = Scores::default();
        for (slot, attacker) in scores.0.iter_mut().zip(&mut self.attackers) {
            attacker.discard_old_hits(now);
            *slot = Some(Score {
                id: attacker.id,
                damage: attacker.damage(now),
                priority: f64::from(attacker.severity) + 1.0
                    - (now - attacker.last_contact) as f64 / RETENTION as f64,
            });
        }
        Some(scores)
    }
}

#[derive(Default)]
pub(crate) struct Scores([Option<Score>; CAPACITY]);

struct Score {
    id: Uuid,
    damage: f64,
    priority: f64,
}

impl Scores {
    pub(crate) fn select(
        &self,
        current: Option<Uuid>,
        fresh: Option<i32>,
        allow_remembered: bool,
        mut candidate: impl FnMut(Uuid, bool, Option<i32>) -> Option<(i32, f64)>,
    ) -> Option<i32> {
        if let Some((id, _)) =
            self.strongest(current, |uuid, incumbent| candidate(uuid, incumbent, fresh))
        {
            return Some(id);
        }
        if !allow_remembered {
            return None;
        }
        // Neither a fresh event nor sight of the incumbent grants recognition.
        self.remembered(|uuid| candidate(uuid, false, None))
    }

    pub(crate) fn strongest<T>(
        &self,
        current: Option<Uuid>,
        mut eligible: impl FnMut(Uuid, bool) -> Option<T>,
    ) -> Option<T> {
        let mut best = None;
        let mut best_score = 0.0;
        for &Score { id, damage, .. } in self.0.iter().flatten() {
            let incumbent = current == Some(id);
            let score = damage * if incumbent { 1.25 } else { 1.0 };
            if score > 0.0
                && (score > best_score || (score == best_score && incumbent))
                && let Some(candidate) = eligible(id, incumbent)
            {
                best = Some(candidate);
                best_score = score;
            }
        }
        best
    }

    // DragonTargetingBehaviour.rememberedAttacker breaks equal scores by
    // encounter order. Only a recognized or felt attacker supplies a distance.
    pub(crate) fn remembered<T>(
        &self,
        mut recognized: impl FnMut(Uuid) -> Option<(T, f64)>,
    ) -> Option<T> {
        let mut best = None;
        let mut best_score = -1.0;
        for entry in self.0.iter().flatten() {
            let Some((candidate, distance)) = recognized(entry.id) else {
                continue;
            };
            let score = entry.priority + 0.25 / (1.0 + distance);
            if score > best_score {
                best = Some(candidate);
                best_score = score;
            }
        }
        best
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Uuid = [1; 16];
    const B: Uuid = [2; 16];

    fn winner(hits: &mut Encounters, now: i64, current: Option<Uuid>) -> Option<Uuid> {
        hits.scan(now, true, current.is_some())?
            .strongest(current, |id, _| Some(id))
    }

    #[test]
    fn cindervane_recognition_outlives_damage_but_not_the_last_contact() {
        let mut hits = Encounters::default();
        hits.record(A, 10, 4.0, 0.75);
        let scores = hits.scan(111, false, false).unwrap();
        assert!(hits.attackers[0].hits.is_empty());
        assert_eq!(scores.strongest(None, |id, _| Some(id)), None);
        assert_eq!(scores.remembered(|_| None::<(Uuid, f64)>), None);
        assert_eq!(scores.remembered(|id| Some((id, 5.0))), Some(A));
        hits.contact(A, 200);
        let scores = hits.scan(1_999, true, false).unwrap();
        assert_eq!(scores.remembered(|id| Some((id, 5.0))), Some(A));
        hits.contact(A, 2_000);
        assert!(hits.scan(2_000, true, false).is_none());
    }

    #[test]
    fn cindervane_remembers_peak_severity_recency_and_distance_without_reviving_expired_hits() {
        assert_eq!(severity(1.0, 80.0), 0.25);
        assert_eq!(severity(15.0, 80.0), 0.75);
        assert_eq!(severity(25.0, 80.0), 1.0);
        let mut hits = Encounters::default();
        hits.record(A, 0, 0.5, 0.75);
        hits.record(A, 1, 0.25, 0.25);
        hits.record(B, 2, 8.0, 0.5);
        let scores = hits.scan(103, true, false).unwrap();
        assert_eq!(scores.remembered(|id| Some((id, 4.0))), Some(A));
        assert_eq!(
            scores.remembered(|id| (id == B).then_some((id, 4.0))),
            Some(B)
        );
        hits.contact(B, 451);
        let scores = hits.scan(451, true, false).unwrap();
        assert_eq!(scores.remembered(|id| Some((id, 4.0))), Some(A));
        assert_eq!(
            scores.remembered(|id| Some((id, if id == B { 2.0 } else { 4.0 }))),
            Some(B)
        );
        hits.contact(B, 500);
        let scores = hits.scan(500, true, false).unwrap();
        assert_eq!(scores.remembered(|id| Some((id, 4.0))), Some(B));
        hits.record(A, 1_801, 1.0, 0.25);
        assert_eq!(hits.attackers.last().unwrap().severity, 0.25);
    }

    #[test]
    fn cindervane_weights_the_incumbent_in_either_order_and_breaks_ties() {
        for order in [[(A, 8.0), (B, 10.0)], [(B, 10.0), (A, 8.0)]] {
            let mut hits = Encounters::default();
            for (id, damage) in order {
                hits.record(id, 20, damage, 0.25);
            }
            assert_eq!(winner(&mut hits, 20, Some(A)), Some(A));
            assert_eq!(winner(&mut hits, 20, None), Some(B));
            hits.record(B, 21, 0.25, 0.25);
            assert_eq!(winner(&mut hits, 21, Some(A)), Some(B));
        }
    }

    #[test]
    fn cindervane_weak_later_hit_loses_until_the_earlier_damage_decays() {
        let mut hits = Encounters::default();
        hits.record(A, 10, 6.0, 0.25);
        hits.record(A, 10, 2.0, 0.25);
        hits.record(B, 60, 4.0, 0.25);
        assert_eq!(hits.attackers[0].hits.len(), 1);
        assert_eq!(winner(&mut hits, 60, Some(A)), Some(A));
        assert_eq!(winner(&mut hits, 80, Some(A)), Some(B));
        assert_eq!(winner(&mut hits, 159, None), Some(B));
        assert_eq!(winner(&mut hits, 160, None), None);
    }

    #[test]
    fn cindervane_rescans_after_losing_eligibility_without_another_hit() {
        let mut hits = Encounters::default();
        hits.record(A, 10, 12.0, 0.25);
        hits.record(B, 11, 1.0, 0.25);
        assert_eq!(winner(&mut hits, 11, None), Some(A));
        hits.acquired();
        let scores = hits.scan(12, false, false).unwrap();
        assert_eq!(
            scores.strongest(None, |id, _| (id != A).then_some(id)),
            Some(B)
        );
        assert!(hits.scan(16, false, false).is_none());
        assert!(
            hits.scan(17, false, false)
                .unwrap()
                .strongest(None, |_, _| None::<Uuid>)
                .is_none()
        );
    }

    #[test]
    fn cindervane_sums_separate_hits_and_skips_an_ineligible_incumbent() {
        let mut hits = Encounters::default();
        hits.record(A, 4, 4.0, 0.25);
        hits.record(B, 5, 7.0, 0.25);
        hits.record(A, 6, 4.0, 0.25);
        assert_eq!(winner(&mut hits, 6, None), Some(A));
        let scores = hits.scan(7, true, true).unwrap();
        assert_eq!(
            scores.strongest(Some(A), |id, incumbent| (!incumbent).then_some(id)),
            Some(B)
        );
        assert!(hits.scan(8, false, true).is_none());
        assert_eq!(winner(&mut hits, 104, None), Some(A));
    }

    #[test]
    fn cindervane_expires_individual_hits_and_keeps_encounter_order() {
        let mut hits = Encounters::default();
        hits.record(A, 0, 100.0, 0.25);
        hits.record(B, 99, 1.0, 0.25);
        hits.record(A, 99, 1.0, 0.25);
        assert_eq!(winner(&mut hits, 99, None), Some(A));
        assert_eq!(winner(&mut hits, 100, None), Some(B));
        hits.record(B, 100, f32::NAN, 0.25);
        assert_eq!(winner(&mut hits, 100, None), Some(A));
        hits.contact(A, 101);
        for n in 3..=9 {
            hits.record([n; 16], 102, 0.25, 0.25);
        }
        assert_eq!(hits.attackers.len(), CAPACITY);
        assert!(!hits.attackers.iter().any(|a| a.id == B));
    }
}
