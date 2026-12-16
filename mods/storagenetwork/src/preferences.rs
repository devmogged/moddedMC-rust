//! TileRequest, TileInventory and ItemRemote use different keys for the same controls.
use crate::{SORT_DOWN, SORT_NEXT, stack::Sort};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
use std::collections::HashMap;

const FOCUS: &str = "autoFocus";
const SYNC: &str = "storagenetworkjei";
pub(super) const FOCUS_TAG: u64 = 1004;
pub(super) const SYNC_TAG: u64 = 1005;

#[derive(Clone, Copy)]
pub(super) enum Owner {
    Table,
    Inventory,
    Remote,
}

impl Owner {
    fn keys(self) -> (&'static str, &'static str) {
        match self {
            Self::Table => ("storagenetworksort", "storagenetworkdir"),
            Self::Inventory => ("sort", "dir"),
            Self::Remote => ("sort", "down"),
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct Listing {
    pub mode: Sort,
    pub descending: bool,
    pub focus: bool,
    pub sync: bool,
}

#[derive(Clone, Copy)]
pub(super) enum Setting {
    Sort,
    Direction,
    Focus,
    Sync,
    FullStack(bool),
}

impl Setting {
    pub fn from_tag(tag: u64) -> Option<Self> {
        Some(match tag {
            SORT_NEXT => Self::Sort,
            SORT_DOWN => Self::Direction,
            FOCUS_TAG => Self::Focus,
            SYNC_TAG => Self::Sync,
            _ => return None,
        })
    }

    pub fn apply(self, owner: Owner, data: &mut HashMap<String, Value>) {
        let current = Listing::read(owner, data);
        let (sort, direction) = owner.keys();
        let toggle = |flag: bool| Value::Byte(i8::from(!flag));
        let (key, value) = match self {
            Self::Sort => (
                sort,
                Value::Int(match current.mode.next() {
                    Sort::Amount => 0,
                    Sort::Name => 1,
                    Sort::Mod => 2,
                }),
            ),
            Self::Direction => (direction, toggle(current.descending)),
            Self::Focus => (FOCUS, toggle(current.focus)),
            Self::Sync => (SYNC, toggle(current.sync)),
            Self::FullStack(full) => ("fullstack", Value::Byte(i8::from(full))),
        };
        data.insert(key.into(), value);
    }

    pub fn change_block(
        self,
        world: World<'_>,
        site: Pos,
        identity: (u64, u32),
        owner: Owner,
    ) -> bool {
        let Some(snapshot) = world.entity_snapshot(site) else {
            return false;
        };
        if (snapshot.incarnation, snapshot.state) != identity {
            return false;
        }
        let Ok(mut data) = fastnbt::from_bytes(&snapshot.nbt) else {
            return false;
        };
        self.apply(owner, &mut data);
        fastnbt::to_bytes(&data).is_ok_and(|bytes| world.compare_entity(site, &snapshot, &bytes))
    }
}

impl Listing {
    pub fn read(owner: Owner, data: &HashMap<String, Value>) -> Self {
        let (sort, direction) = owner.keys();
        let flag = |key, default| match data.get(key) {
            Some(Value::Byte(value)) => *value != 0,
            _ => default,
        };
        Self {
            mode: match data.get(sort) {
                Some(Value::Int(0)) => Sort::Amount,
                Some(Value::Int(2)) => Sort::Mod,
                _ => Sort::Name,
            },
            descending: flag(direction, false),
            focus: flag(FOCUS, !matches!(owner, Owner::Remote)),
            sync: flag(SYNC, false),
        }
    }

    pub fn block(world: World<'_>, site: Pos, owner: Owner) -> Self {
        let data = world
            .entity_snapshot(site)
            .and_then(|snapshot| fastnbt::from_bytes(&snapshot.nbt).ok())
            .unwrap_or_default();
        Self::read(owner, &data)
    }
}
