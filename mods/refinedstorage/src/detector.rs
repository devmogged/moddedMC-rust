//! The Detector: `DetectorBlockEntity` and `DetectorNetworkNode`. It is powered while
//! the network's amount of its filter item is under, equal to or above its amount.

use crate::{
    settings::{self, Compound, Settings},
    stack::Stack,
};
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};

const KEY: &str = "refinedstorage_detector";
/// The menu's amount steps, as the source's amount screen offers.
pub const STEPS: [i64; 6] = [-64, -10, -1, 1, 10, 64];

/// `DetectorMode`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mode {
    Under,
    #[default]
    Equal,
    Above,
}

impl Mode {
    pub fn next(self) -> Self {
        match self {
            Self::Under => Self::Equal,
            Self::Equal => Self::Above,
            Self::Above => Self::Under,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Under => "Under",
            Self::Equal => "Equal",
            Self::Above => "Above",
        }
    }

    fn id(self) -> i8 {
        match self {
            Self::Under => 0,
            Self::Equal => 1,
            Self::Above => 2,
        }
    }

    fn from_id(id: i8) -> Option<Self> {
        Some(match id {
            0 => Self::Under,
            1 => Self::Equal,
            2 => Self::Above,
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default)]
pub struct Detector {
    pub filter: Option<Stack>,
    pub amount: u64,
    pub mode: Mode,
}

impl Detector {
    /// `DetectorNetworkNode.isActivated` for the network's amount of the filter item.
    pub fn activated(&self, stored: u64) -> bool {
        if self.filter.is_none() {
            return false;
        }
        match self.mode {
            Mode::Under => stored < self.amount,
            Mode::Equal => stored == self.amount,
            Mode::Above => stored > self.amount,
        }
    }

    pub fn set_filter(&mut self, item: &Stack) -> bool {
        if self
            .filter
            .as_ref()
            .is_some_and(|filter| filter.same_item(item))
        {
            return false;
        }
        let Some(item) = item.with_count(1).and_then(|raw| Stack::parse(&raw)) else {
            return false;
        };
        self.filter = Some(item);
        true
    }

    pub fn step(&mut self, step: i64) -> bool {
        let amount = self.amount.saturating_add_signed(step).min(i64::MAX as u64);
        let changed = amount != self.amount;
        self.amount = amount;
        changed
    }
}

impl Settings for Detector {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let (Some(Value::Long(amount)), Some(Value::Byte(mode))) =
            (saved.get("amount"), saved.get("mode"))
        else {
            return None;
        };
        let filter = match saved.get("filter") {
            None => None,
            Some(Value::Compound(raw)) => {
                let item = Stack::parse(&fastnbt::to_bytes(raw).ok()?)?;
                Some((item.count == 1).then_some(item)?)
            }
            Some(_) => return None,
        };
        Some(Self {
            filter,
            amount: u64::try_from(*amount).ok()?,
            mode: Mode::from_id(*mode)?,
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut saved = Compound::from([
            (
                "amount".into(),
                Value::Long(i64::try_from(self.amount).ok()?),
            ),
            ("mode".into(), Value::Byte(self.mode.id())),
        ]);
        if let Some(filter) = &self.filter {
            let mut fields = filter.key.clone();
            fields.insert("count".into(), Value::Int(1));
            saved.insert("filter".into(), Value::Compound(fields));
        }
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Detector> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Detector) -> bool) -> bool {
    settings::update(world, site, change)
}
