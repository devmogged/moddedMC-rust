//! Server-side corpse access and lifecycle decisions.
//!
//! Pure rules, kept independent of the host until a death/drop and corpse-entity
//! interface is available. Values are server ticks; they do not advance while
//! the corpse's chunk is unloaded.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessPolicy {
    pub only_owner: bool,
    pub skeleton_public: bool,
}

impl AccessPolicy {
    /// A server administrator can always open a corpse; the skeleton exception
    /// only applies when owner-only access was configured.
    pub fn permits(self, is_owner: bool, is_admin: bool, is_skeleton: bool) -> bool {
        !self.only_owner || is_owner || is_admin || (self.skeleton_public && is_skeleton)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LifetimePolicy {
    /// Start showing skeleton appearance at this age (0 means immediately).
    pub skeleton_after: u32,
    /// Remove an emptied corpse after this many ticks spent empty.
    pub empty_despawn_after: u32,
    /// Force removal of a full corpse, if positive. None means never.
    pub force_despawn_after: Option<u32>,
}

impl Default for LifetimePolicy {
    fn default() -> Self {
        Self {
            skeleton_after: 20 * 60 * 60,
            empty_despawn_after: 20 * 30,
            force_despawn_after: None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Lifetime {
    pub age_ticks: u32,
    /// Original empty timer persists once started, even if items are reinserted.
    pub first_empty_tick: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TickResult {
    pub is_skeleton: bool,
    /// The caller must scatter remaining items before discarding an entity.
    pub remove: bool,
}

impl Lifetime {
    pub fn tick(&mut self, is_empty: bool, policy: LifetimePolicy) -> TickResult {
        self.age_ticks = self.age_ticks.saturating_add(1);
        let is_skeleton = self.age_ticks >= policy.skeleton_after;
        // A zero threshold is not a request to delete corpses immediately.
        let force = policy
            .force_despawn_after
            .is_some_and(|limit| limit > 0 && self.age_ticks > limit);
        if force {
            return TickResult {
                is_skeleton,
                remove: true,
            };
        }
        if is_empty && self.first_empty_tick.is_none() {
            self.first_empty_tick = Some(self.age_ticks);
        }
        let timed_out = is_empty
            && self.first_empty_tick.is_some_and(|start| {
                self.age_ticks.saturating_sub(start) >= policy.empty_despawn_after
            });
        TickResult {
            is_skeleton,
            remove: timed_out,
        }
    }
}
