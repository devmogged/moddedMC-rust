use fastnbt::Value;

use super::{flag, string};
use crate::inventory::Compound;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Primary {
    Item,
    Mod,
    Tags,
}

impl Primary {
    pub(crate) fn next(self) -> &'static str {
        match self {
            Self::Item => "mod",
            Self::Mod => "tags",
            Self::Tags => "item",
        }
    }

    pub(crate) fn read(settings: &Compound) -> Self {
        match string(settings, "primary_match", "item") {
            "mod" => Self::Mod,
            "tags" => Self::Tags,
            _ => Self::Item,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ListMode {
    Allow,
    Block,
    Storage,
}

impl ListMode {
    fn save(self, settings: &mut Compound) {
        settings.insert(
            "filter_by_storage".into(),
            Value::Byte(i8::from(self == Self::Storage)),
        );
        settings.insert(
            "is_allow_list".into(),
            Value::Byte(i8::from(self == Self::Allow)),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum VoidMode {
    Always,
    SlotOverflow,
    StorageOverflow,
}

impl VoidMode {
    pub(crate) fn next(self, always: bool) -> &'static str {
        match self {
            Self::Always => "slot_overflow",
            Self::SlotOverflow => "storage_overflow",
            Self::StorageOverflow if always => "always",
            Self::StorageOverflow => "slot_overflow",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum FilterKind {
    Items,
    Contents,
    Void { limited: bool, always: bool },
}

#[derive(Clone, Copy)]
pub(crate) struct Policy {
    pub(crate) primary: Primary,
    pub(crate) list: ListMode,
    pub(crate) any_tag: bool,
    pub(crate) void_mode: Option<VoidMode>,
    kind: FilterKind,
}

impl FilterKind {
    pub(crate) fn resolve(self, settings: &Compound) -> Policy {
        let primary = Primary::read(settings);
        let void_mode = if let Self::Void { limited, always } = self {
            let default = if limited { "slot_overflow" } else { "always" };
            Some(match string(settings, "void_type", default) {
                "storage_overflow" => VoidMode::StorageOverflow,
                "slot_overflow" => VoidMode::SlotOverflow,
                "always" if always => VoidMode::Always,
                _ => VoidMode::SlotOverflow,
            })
        } else {
            None
        };
        let allow = match settings.get("is_allow_list") {
            Some(Value::Byte(value)) => *value != 0,
            _ => matches!(self, Self::Void { limited: false, .. }),
        };
        // Only ContentsFilterLogic can query storage. Its editor changes
        // Storage to Allow when entering tag mode, including on old saves.
        let list = if matches!(self, Self::Contents) && flag(settings, "filter_by_storage") {
            if primary == Primary::Tags {
                ListMode::Allow
            } else {
                ListMode::Storage
            }
        } else if allow {
            ListMode::Allow
        } else {
            ListMode::Block
        };
        Policy {
            primary,
            list,
            any_tag: settings.get("match_any_tag") != Some(&Value::Byte(0)),
            void_mode,
            kind: self,
        }
    }
}

impl Policy {
    pub(crate) fn allows(self, matched: bool) -> bool {
        matched == (self.list == ListMode::Allow)
    }

    pub(crate) fn cycle_list(self, settings: &mut Compound) {
        let next = match self.list {
            ListMode::Allow => ListMode::Block,
            ListMode::Block
                if matches!(self.kind, FilterKind::Contents) && self.primary != Primary::Tags =>
            {
                ListMode::Storage
            }
            _ => ListMode::Allow,
        };
        next.save(settings);
    }

    pub(crate) fn normalize(self, settings: &mut Compound) {
        if flag(settings, "filter_by_storage") && self.list != ListMode::Storage {
            self.list.save(settings);
        } else if matches!(self.kind, FilterKind::Void { .. }) {
            settings
                .entry("is_allow_list".into())
                .or_insert(Value::Byte(i8::from(self.list == ListMode::Allow)));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switching_to_tags_from_storage_repairs_the_saved_list_before_cycling() {
        let mut settings = Compound::from([
            ("filter_by_storage".into(), Value::Byte(1)),
            ("is_allow_list".into(), Value::Byte(0)),
        ]);
        let kind = FilterKind::Contents;
        assert_eq!(kind.resolve(&settings).list, ListMode::Storage);
        settings.insert("primary_match".into(), Value::String("tags".into()));
        let policy = kind.resolve(&settings);
        assert_eq!(policy.list, ListMode::Allow);
        policy.normalize(&mut settings);
        assert!(!flag(&settings, "filter_by_storage"));
        assert!(flag(&settings, "is_allow_list"));
        for expected in [ListMode::Block, ListMode::Allow] {
            kind.resolve(&settings).cycle_list(&mut settings);
            assert_eq!(kind.resolve(&settings).list, expected);
        }
    }

    #[test]
    fn overflow_only_does_not_overwrite_the_players_saved_always_selection() {
        let mut settings = Compound::from([("void_type".into(), Value::String("always".into()))]);
        let kind = |always| FilterKind::Void {
            limited: false,
            always,
        };
        let restricted = kind(false).resolve(&settings);
        assert_eq!(restricted.void_mode, Some(VoidMode::SlotOverflow));
        restricted.normalize(&mut settings);
        let restored = kind(true).resolve(&settings);
        assert_eq!(restored.void_mode, Some(VoidMode::Always));
        assert!(restored.allows(true));
        let limited = FilterKind::Void {
            limited: true,
            always: true,
        }
        .resolve(&Compound::new());
        assert_eq!(limited.void_mode, Some(VoidMode::SlotOverflow));
        assert!(limited.allows(false));
    }
}
