//! The owner-only, bounded running-train notices from Create 6.0.10 TrainStatus.
use std::collections::VecDeque;

use moddedmc_api::{content::World, lifecycle};
use serde_json::{Value, json};

use super::train_names;

#[derive(Clone, PartialEq, Eq)]
enum Notice {
    Missing,
    Opposite,
    Found,
    NoMatch(String),
    NoPackage(String),
    NoPath,
    NavigationSucceeded,
}

impl Notice {
    fn component(&self) -> String {
        let (key, fallback) = match self {
            Self::Missing => ("missing_driver", "Driver has gone missing"),
            Self::Opposite => (
                "opposite_driver",
                "Path requires a driver facing the opposite direction",
            ),
            Self::Found => ("found_driver", "A new driver has been found"),
            Self::NoMatch(_) => ("no_match", "No station on graph matches '%1$s'"),
            Self::NoPackage(_) => (
                "no_package_target",
                "A package in cargo has no postbox that matches its address",
            ),
            Self::NoPath => (
                "no_path",
                "No suitable path to the next Scheduled destination could be found",
            ),
            Self::NavigationSucceeded => ("navigation_success", "Navigation succeeded"),
        };
        let mut message = json!({"translate":format!("create.train.status.{key}"), "fallback":fallback,
            "color":if matches!(self, Self::Found | Self::NavigationSucceeded) { "#d5ecc2" } else { "#ffd3b4" }});
        if let Self::NoMatch(argument) | Self::NoPackage(argument) = self {
            message["with"] = json!([{"text":argument}]);
        }
        json!({"text":" - ", "color":"gray", "extra":[message]}).to_string()
    }
}

#[derive(Default)]
pub(super) struct TrainStatus {
    missing: bool,
    navigation_failed: bool,
    pending: VecDeque<Notice>,
}

impl TrainStatus {
    pub(super) fn observe(&mut self, missing: bool, opposite: bool) {
        if self.missing == missing {
            return;
        }
        self.missing = missing;
        self.queue(match (missing, opposite) {
            (false, _) => Notice::Found,
            (true, true) => Notice::Opposite,
            (true, false) => Notice::Missing,
        });
    }

    fn queue(&mut self, notice: Notice) {
        if self.pending.len() == 3 {
            self.pending.pop_front();
        }
        self.pending.push_back(notice);
    }

    pub(super) fn no_path(&mut self) {
        self.failed(|| Notice::NoPath);
    }

    pub(super) fn no_match(&mut self, filter: &str) {
        self.failed(|| Notice::NoMatch(filter.to_owned()));
    }

    pub(super) fn no_package(&mut self, address: String) {
        self.failed(|| Notice::NoPackage(address));
    }

    fn failed(&mut self, notice: impl FnOnce() -> Notice) {
        if !self.navigation_failed {
            self.navigation_failed = true;
            self.queue(notice());
        }
    }

    pub(super) fn navigation_succeeded(&mut self) {
        if self.navigation_failed {
            self.navigation_failed = false;
            self.queue(Notice::NavigationSucceeded);
        }
    }

    pub(super) fn new_schedule(&mut self) {
        self.navigation_failed = false;
        self.missing = false;
    }

    pub(super) fn deliver(&mut self, world: World<'_>, owner: Option<[i8; 16]>, train_name: &str) {
        if self.pending.is_empty() {
            return;
        }
        let (Some(owner), Some(entities), Ok(chat)) =
            (owner, crate::ENTITIES.get(), lifecycle::require())
        else {
            return;
        };
        // getOwner consults the server's player list, not just this train's dimension.
        // Do not clear these transient notices merely because its owner is offline.
        entities.with_entity_uuid(world, owner.map(i8::cast_unsigned), |_, entity| {
            let Some(player) = entity.as_player() else { return };
            let mut name = serde_json::from_str::<Value>(train_name)
                .unwrap_or_else(|_| json!({"text":train_names::display_name(train_name)}));
            if name.get("translate").and_then(Value::as_str) == Some("create.train.unnamed") {
                name["fallback"] = json!("Unnamed Train");
            }
            let header = json!({"translate":"create.train.status", "fallback":"<i> Information about Train: %1$s",
                "color":"gold", "with":[name]}).to_string();
            if chat.send_component(player, &header, false) {
                while let Some(notice) = self.pending.front() {
                    if !chat.send_component(player, &notice.component(), false) {
                        break;
                    }
                    self.pending.pop_front();
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::{Notice, TrainStatus};

    #[test]
    fn unchanged_failure_reason_stays_quiet_until_recovery_or_real_replacement() {
        let mut status = TrainStatus::default();
        status.no_match("Ore *");
        status.no_path();
        status.no_package("unreachable".into());
        assert!(status.pending.iter().eq([&Notice::NoMatch("Ore *".into())]));
        status.navigation_succeeded();
        status.navigation_succeeded();
        status.observe(true, false);
        status.new_schedule();
        // Reset the suppression flags, not the original train's pending chat.
        assert!(status.pending.iter().eq([
            &Notice::NoMatch("Ore *".into()),
            &Notice::NavigationSucceeded,
            &Notice::Missing
        ]));
        status.no_path();
        status.observe(true, false);
        assert!(
            status
                .pending
                .iter()
                .eq([&Notice::Missing, &Notice::NoPath, &Notice::Missing])
        );
    }

    #[test]
    fn no_duplicate_missing_and_only_last_three_when_offline() {
        let mut status = TrainStatus::default();
        for (missing, opposite) in [
            (true, false),
            (true, true),
            (false, false),
            (true, true),
            (false, false),
        ] {
            status.observe(missing, opposite);
        }
        assert!(
            status
                .pending
                .into_iter()
                .eq([Notice::Found, Notice::Opposite, Notice::Found])
        );
    }
}
