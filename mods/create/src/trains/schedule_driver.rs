//! The owner-only, bounded conductor transitions from Create 6.0.10 TrainStatus.
use std::collections::VecDeque;

use moddedmc_api::{content::World, lifecycle};
use serde_json::{Value, json};

use super::train_names;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Notice {
    Missing,
    Opposite,
    Found,
}

impl Notice {
    fn component(self) -> String {
        let (key, fallback) = match self {
            Self::Missing => ("missing_driver", "Driver has gone missing"),
            Self::Opposite => (
                "opposite_driver",
                "Path requires a driver facing the opposite direction",
            ),
            Self::Found => ("found_driver", "A new driver has been found"),
        };
        json!({"text":" - ", "color":"gray", "extra":[{
            "translate":format!("create.train.status.{key}"), "fallback":fallback,
            "color":if self == Self::Found { "#d5ecc2" } else { "#ffd3b4" }
        }]})
        .to_string()
    }
}

#[derive(Default)]
pub(super) struct DriverStatus {
    missing: bool,
    pending: VecDeque<Notice>,
}

impl DriverStatus {
    pub(super) fn observe(&mut self, missing: bool, opposite: bool) {
        if self.missing == missing {
            return;
        }
        self.missing = missing;
        if self.pending.len() == 3 {
            self.pending.pop_front();
        }
        self.pending.push_back(match (missing, opposite) {
            (false, _) => Notice::Found,
            (true, true) => Notice::Opposite,
            (true, false) => Notice::Missing,
        });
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
    use super::{DriverStatus, Notice};

    #[test]
    fn no_duplicate_missing_and_only_last_three_when_offline() {
        let mut status = DriverStatus::default();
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
