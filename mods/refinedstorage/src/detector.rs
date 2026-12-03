//! The Detector: `DetectorBlockEntity` and `DetectorNetworkNode`. It is powered while
//! the network's amount of its filter resource is under, equal to or above its amount.

use crate::{
    fluid_storage::{self, Resource},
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
    pub fluid: Option<Resource>,
    pub fluid_edit: bool,
    pub amount: u64,
    pub mode: Mode,
    pub fuzzy: bool,
}

impl Detector {
    /// `DetectorNetworkNode.isActivated` for the network's amount of the filter item.
    pub fn activated(&self, stored: u64) -> bool {
        if self.filter.is_none() && self.fluid.is_none() {
            return false;
        }
        // The release keeps the display amount independent of the resource:
        // one item for an item filter, one bucket for a fluid filter.
        let amount = if self.fluid.is_some() {
            self.amount
                .saturating_mul(fluid_storage::BUCKET)
                .min(i64::MAX as u64)
        } else {
            self.amount
        };
        match self.mode {
            Mode::Under => stored < amount,
            Mode::Equal => stored == amount,
            Mode::Above => stored > amount,
        }
    }

    pub fn set_filter(&mut self, item: &Stack) -> bool {
        if self.fluid_edit
            && let Some(fluid) = fluid_storage::from_bucket(item)
        {
            let changed = self.fluid.as_ref() != Some(&fluid);
            self.fluid = Some(fluid);
            return self.filter.take().is_some() || changed;
        }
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
        self.fluid = None;
        true
    }

    pub fn clear_filter(&mut self) -> bool {
        let fluid = self.fluid.take().is_some();
        self.filter.take().is_some() || fluid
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
        let fluid = match saved.get("fluid") {
            None => None,
            Some(raw @ Value::Compound(_)) => {
                if filter.is_some() {
                    return None;
                }
                let record =
                    fluid_storage::decode_records(&Value::List(vec![raw.clone()]))?.pop()?;
                if record.amount != fluid_storage::BUCKET {
                    return None;
                }
                Some(record.resource)
            }
            _ => return None,
        };
        Some(Self {
            filter,
            fluid,
            fluid_edit: match saved.get("fluid_edit") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
            amount: u64::try_from(*amount).ok()?,
            mode: Mode::from_id(*mode)?,
            fuzzy: match saved.get("fuzzy") {
                None | Some(Value::Byte(0)) => false,
                Some(Value::Byte(1)) => true,
                _ => return None,
            },
        })
    }

    fn encode(&self, root: &mut Compound) -> Option<()> {
        let mut saved = Compound::from([
            (
                "amount".into(),
                Value::Long(i64::try_from(self.amount).ok()?),
            ),
            ("mode".into(), Value::Byte(self.mode.id())),
            ("fuzzy".into(), Value::Byte(i8::from(self.fuzzy))),
            ("fluid_edit".into(), Value::Byte(i8::from(self.fluid_edit))),
        ]);
        if let Some(filter) = &self.filter {
            let mut fields = filter.key.clone();
            fields.insert("count".into(), Value::Int(1));
            saved.insert("filter".into(), Value::Compound(fields));
        }
        if let Some(resource) = &self.fluid {
            if self.filter.is_some() || !resource.valid() {
                return None;
            }
            let Value::List(mut records) =
                fluid_storage::encode_records(&[fluid_storage::Record {
                    resource: resource.clone(),
                    amount: fluid_storage::BUCKET,
                }])
            else {
                return None;
            };
            saved.insert("fluid".into(), records.pop()?);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_flag_roundtrips_and_legacy_settings_remain_exact() {
        let config = Detector {
            filter: Stack::of("minecraft:iron_ingot"),
            amount: 5,
            mode: Mode::Equal,
            fuzzy: true,
            ..Detector::default()
        };
        let mut root = Compound::new();
        config.encode(&mut root).unwrap();
        let loaded = Detector::decode(&root).unwrap();
        assert!(loaded.fuzzy);
        assert!(loaded.activated(5));
        assert!(!loaded.activated(4));
        let Value::Compound(saved) = root.get_mut(KEY).unwrap() else {
            unreachable!()
        };
        saved.remove("fuzzy");
        assert!(!Detector::decode(&root).unwrap().fuzzy);
        let Value::Compound(saved) = root.get_mut(KEY).unwrap() else {
            unreachable!()
        };
        saved.insert("fuzzy".into(), Value::Byte(2));
        assert!(Detector::decode(&root).is_none());
    }

    #[test]
    fn fluid_filter_roundtrips_and_uses_bucket_normalization() {
        let mut config = Detector {
            amount: 2,
            fluid_edit: true,
            ..Default::default()
        };
        let bucket = Stack::of("minecraft:water_bucket").unwrap();
        assert!(config.set_filter(&bucket));
        assert!(config.filter.is_none());
        assert!(config.activated(2000));
        assert!(!config.activated(2));
        let mut root = Compound::new();
        config.encode(&mut root).unwrap();
        let mut copy = Detector::decode(&root).unwrap();
        assert!(copy.activated(2000));
        assert_eq!(copy.fluid.unwrap().id, "minecraft:water");
        copy.fluid = Some(Resource::vanilla("minecraft:water"));
        copy.fluid_edit = false;
        assert!(copy.set_filter(&bucket));
        assert!(copy.fluid.is_none());
        assert!(copy.activated(2));
        assert!(copy.clear_filter());
        assert!(!copy.activated(2));
    }
}
