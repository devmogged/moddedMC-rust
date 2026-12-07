//! Status messages for companion clients, using the released overlay wording.
use crate::lifecycle::{Action, Config, Schedule};
use moddedmc_api::{Player, lifecycle::Lifecycle};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Status {
    DecayStart(i64),
    DecayOngoing(i64),
    DecayComplete,
    RefreshStart(i64),
    RefreshOngoing(i64),
    RefreshComplete,
}

impl Status {
    fn seconds(self) -> i64 {
        match self {
            Self::DecayStart(s)
            | Self::DecayOngoing(s)
            | Self::RefreshStart(s)
            | Self::RefreshOngoing(s) => s,
            Self::DecayComplete | Self::RefreshComplete => -1,
        }
    }

    fn decay(self) -> bool {
        matches!(
            self,
            Self::DecayStart(_) | Self::DecayOngoing(_) | Self::DecayComplete
        )
    }

    fn notice_type(self) -> &'static str {
        match self {
            Self::DecayStart(_) => "decay.start",
            Self::DecayOngoing(_) => "decay.ongoing",
            Self::DecayComplete => "decay.complete",
            Self::RefreshStart(_) => "refresh.start",
            Self::RefreshOngoing(_) => "refresh.ongoing",
            Self::RefreshComplete => "refresh.complete",
        }
    }

    fn message(self) -> String {
        match self {
            Self::DecayStart(s) => format!(
                "The container begins to crumble at your touch! It will decay completely in {s} seconds."
            ),
            Self::DecayOngoing(s) => {
                format!("This container will decay completely in {s} seconds.")
            }
            Self::DecayComplete => "The decaying container crumbles at your touch!".into(),
            Self::RefreshStart(s) => {
                format!("The container will refresh with new contents in {s} seconds!")
            }
            Self::RefreshOngoing(s) => {
                format!("This container will refresh its contents in {s} seconds.")
            }
            Self::RefreshComplete => {
                "The contents of the container are refreshed at your touch!".into()
            }
        }
    }

    fn visible(self, config: &Config) -> bool {
        !config.disable_notifications
            && (config.maximum_notification_delay == -1
                || self.seconds() * 20 <= config.maximum_notification_delay)
    }
}

pub(crate) fn transition(
    before: &Schedule,
    after: &Schedule,
    action: Action,
    now: i64,
) -> Vec<Status> {
    if action == Action::Decay {
        return vec![Status::DecayComplete];
    }
    let mut statuses = Vec::new();
    if let Some(at) = after.decay_at {
        if before.decay_at.is_none() {
            statuses.push(Status::DecayStart((at - now).max(0) / 20));
        } else if at > now {
            statuses.push(Status::DecayOngoing((at - now) / 20));
        }
    }
    if action == Action::Refresh {
        statuses.push(Status::RefreshComplete);
    }
    if let Some(at) = after.refresh_at {
        if before.refresh_at.is_none() || action == Action::Refresh {
            statuses.push(Status::RefreshStart((at - now).max(0) / 20));
        } else if at > now {
            statuses.push(Status::RefreshOngoing((at - now) / 20));
        }
    }
    statuses
}

pub(crate) fn send(api: Lifecycle, player: Player<'_>, config: &Config, statuses: &[Status]) {
    for &status in statuses {
        if !status.visible(config) {
            continue;
        }
        let message = status.message();
        let color = if status.decay() { "red" } else { "blue" };
        // The insertion identifies this overlay without changing its visible text.
        let tag = format!("{}:{}", status.seconds(), status.notice_type());
        let component = if config.disable_message_styles {
            format!(r#"{{"text":"{message}","insertion":"lootr:notice:{tag}"}}"#)
        } else {
            format!(
                r#"{{"text":"{message}","insertion":"lootr:notice:{tag}","color":"{color}","bold":true}}"#
            )
        };
        if !api.send_component(player, &component, true) {
            player.action_bar(&message);
        }
    }
}

fn break_warning_components(
    creative: bool,
    mode: crate::lifecycle::BreakMode,
) -> &'static [&'static str] {
    use crate::lifecycle::BreakMode;
    match (mode, creative) {
        (BreakMode::Never, true) => &[
            "While in creative mode, you must sneak to break or destroy Lootr blocks and entities.",
        ],
        (BreakMode::Never, false) => &["Lootr blocks and entities cannot be broken or destroyed."],
        (BreakMode::Default, _) => &[
            "Breaking this block will prevent others from obtaining loot! Only break if really needed.",
            "To break the block anyway, sneak while breaking.",
        ],
        (BreakMode::Always, _) => &[],
    }
}

/// The release sends aqua system chat for break denials, not lifecycle overlays.
pub(crate) fn break_denied(api: Lifecycle, player: Player<'_>, config: &Config, creative: bool) {
    for &message in break_warning_components(creative, config.break_mode) {
        if config.disable_message_styles
            || !api.send_component(
                player,
                &format!(r#"{{"text":"{message}","color":"aqua"}}"#),
                false,
            )
        {
            player.send_message(message);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn break_warnings_distinguish_default_and_never_modes() {
        use crate::lifecycle::BreakMode;
        assert_eq!(break_warning_components(false, BreakMode::Default).len(), 2);
        assert_eq!(
            break_warning_components(true, BreakMode::Default),
            break_warning_components(false, BreakMode::Default)
        );
        assert_eq!(break_warning_components(false, BreakMode::Never).len(), 1);
        assert_ne!(
            break_warning_components(true, BreakMode::Never),
            break_warning_components(false, BreakMode::Never)
        );
        assert!(break_warning_components(false, BreakMode::Always).is_empty());
    }
    #[test]
    fn start_ongoing_and_complete_obey_notification_delay_and_decay_precedence() {
        let start = Schedule {
            refresh_at: Some(800),
            decay_at: Some(400),
        };
        let config = Config::default();
        let statuses = transition(&Schedule::default(), &start, Action::None, 100);
        assert_eq!(statuses, [Status::DecayStart(15), Status::RefreshStart(35)]);
        assert!(statuses[0].visible(&config));
        assert!(!statuses[1].visible(&config));
        assert_eq!(
            transition(&start, &start, Action::None, 200),
            [Status::DecayOngoing(10), Status::RefreshOngoing(30)]
        );
        assert_eq!(
            transition(&start, &start, Action::Decay, 400),
            [Status::DecayComplete]
        );
        let after = Schedule {
            refresh_at: Some(1000),
            decay_at: None,
        };
        assert_eq!(
            transition(&start, &after, Action::Refresh, 800),
            [Status::RefreshComplete, Status::RefreshStart(10)]
        );
    }
}
