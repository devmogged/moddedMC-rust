//! The Detector: `DetectorBlockEntity` and `DetectorNetworkNode`. It is powered while
//! the network's amount of its filter resource is under, equal to or above its amount.

use crate::{
    Runtime, bridge,
    fluid_storage::{self, Resource},
    settings::{self, Compound, Settings},
    stack::Stack,
    storage_policy::Target,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{UNLOADED_STATE, World},
    fluid_world::{FluidStockVariants, FluidStockView, KnownFluidStock, KnownFluidVariants},
    services::item_fluid::Tank,
};
use std::collections::{HashMap, HashSet};

const KEY: &str = "refinedstorage_detector";
/// The menu's amount steps, as the source's amount screen offers.
pub const STEPS: [i64; 6] = [-64, -10, -1, 1, 10, 64];
/// Stock-menu decimal controls, in thousandths of the displayed amount.
pub const DECIMAL_STEPS: [i64; 6] = [-100, -10, -1, 100, 10, 1];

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
    pub fraction: u16,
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
                .saturating_add(u64::from(self.fraction))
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

    /// Read owned saved stock from a linked dimension. A Detector does not
    /// borrow another world's legacy physical provider callback.
    pub(crate) fn stored_in(&self, world: World<'_>, target: &Target) -> Option<u64> {
        if let Some(resource) = &self.fluid {
            let rows = target.fluid_records(world)?;
            return Some(rows.into_iter().fold(0u64, |total, row| {
                if row.resource == *resource || (self.fuzzy && row.resource.id == resource.id) {
                    total.saturating_add(row.amount)
                } else {
                    total
                }
            }));
        }
        let item = self.filter.as_ref()?;
        let rows = target.records(world)?;
        Some(rows.into_iter().fold(0u64, |total, row| {
            if row.sample.same_item(item) || (self.fuzzy && row.sample.id == item.id) {
                total.saturating_add(row.count)
            } else {
                total
            }
        }))
    }

    /// Thresholds follow the actual root and every loaded paid leaf. Foreign
    /// physical items contribute only through an opted-in pure sided view.
    /// Rooted fluid reads use the separate loaded-provider stock interface.
    pub(crate) fn rooted_amount(
        &self,
        api: Runtime,
        source: World<'_>,
        root: &crate::Network,
    ) -> Option<u64> {
        let mut total = 0u64;
        for target in crate::storage_policy::targets(api, source, root, false)? {
            total = total.saturating_add(self.stored_in(source, &target)?);
        }
        let linked = bridge::outbound_grid_stock(api, source, root, false)?;
        for target in &linked.digital {
            total = total.saturating_add(
                target
                    .link
                    .observe(|world| self.stored_in(world, &target.target))??,
            );
        }
        let Some(sample) = self.filter.as_ref() else {
            return self.fluid.as_ref().map(|_| total);
        };
        let mut count = |item: &Stack| {
            if item.same_item(sample) || (self.fuzzy && item.id == sample.id) {
                total = total.saturating_add(u64::from(item.count));
            }
            Some(())
        };
        for (endpoint, policy) in crate::transfer::external_connections(source, root, false) {
            crate::item_exchange::foreign_stock_complete(
                api, source, endpoint, &policy, &mut count,
            )?;
        }
        for target in linked.external {
            target.link.observe(|world| {
                crate::item_exchange::foreign_stock_complete(
                    api,
                    world,
                    target.endpoint,
                    &target.policy,
                    &mut count,
                )
            })??;
        }
        Some(total)
    }

    /// Both linked sides measure the actual Controller's visible fluid stock.
    /// Insertion filters and extraction access do not hide root inventory.
    /// One physical column may have distinct ports; its amount is not duplicated.
    pub(crate) fn rooted_fluid_amount(
        &self,
        api: Runtime,
        observer: World<'_>,
        source: World<'_>,
        root: &crate::Network,
        view: FluidStockView,
        variant_view: Option<FluidStockVariants>,
    ) -> Option<u64> {
        let wanted = self.fluid.as_ref()?;
        let typed = fluid_storage::as_provider_fluid(wanted)?;
        let mut total = 0u64;
        for target in crate::storage_policy::targets(api, source, root, false)? {
            total = total.saturating_add(self.stored_in(source, &target)?);
        }
        let linked = bridge::outbound_grid_stock(api, source, root, false)?;
        for target in &linked.digital {
            total = total.saturating_add(
                target
                    .link
                    .observe(|world| self.stored_in(world, &target.target))??,
            );
        }
        let mut variant_banks: HashMap<_, Vec<(Resource, u64)>> = HashMap::new();
        let mut seen = HashSet::new();
        let mut external = |world: World<'_>, endpoint: crate::transfer::Endpoint| {
            let mut state = [UNLOADED_STATE];
            if !world.read(&[endpoint.pos], &mut state) || state[0] == UNLOADED_STATE {
                return None;
            }
            let before = world.entity_snapshot(endpoint.pos);
            if let Some(variants) = variant_view {
                match variants.read(
                    observer,
                    world,
                    (endpoint.pos, endpoint.face, state[0]),
                    before.as_ref(),
                    &wanted.id,
                ) {
                    KnownFluidVariants::Loaded { bank, tanks } => {
                        let known = variant_banks.entry((world.id(), bank)).or_default();
                        total = total.saturating_add(new_bank_amount(
                            known,
                            visible_variants(tanks, wanted)?,
                        )?);
                        return Some(());
                    }
                    KnownFluidVariants::Refused => return None,
                    // Exact-only providers and older hosts never borrow legacy foreign callbacks.
                    KnownFluidVariants::Unsupported => {}
                }
            }
            match view.read(
                observer,
                world,
                (endpoint.pos, endpoint.face, state[0]),
                before.as_ref(),
                &typed,
            ) {
                KnownFluidStock::Loaded { bank, amount } => {
                    if variant_view.is_some() && amount != 0 {
                        let known = variant_banks.entry((world.id(), bank)).or_default();
                        let exact = [(wanted.clone(), u64::from(amount))];
                        total = total.saturating_add(new_bank_amount(known, exact)?);
                    } else if variant_view.is_none() && seen.insert((world.id(), bank)) {
                        total = total.saturating_add(u64::from(amount));
                    }
                }
                KnownFluidStock::Unsupported if observer.id() == world.id() => {
                    if seen.insert((world.id(), endpoint.pos)) {
                        total = total.saturating_add(local_legacy_amount(world, endpoint, wanted)?);
                    }
                }
                // A non-fluid target or a foreign non-opted-in owner is not a
                // license to invoke its legacy callback in this borrowed world.
                KnownFluidStock::Unsupported => {}
                KnownFluidStock::Refused => return None,
            }
            Some(())
        };
        for (endpoint, _) in crate::transfer::external_connections(source, root, false) {
            external(source, endpoint)?;
        }
        for target in linked.external {
            target
                .link
                .observe(|world| external(world, target.endpoint))??;
        }
        Some(total)
    }

    pub fn set_filter(&mut self, item: &Stack) -> bool {
        if self.fluid_edit
            && let Some(fluid) = fluid_storage::from_bucket(item).or_else(|| {
                if item.count != 1 {
                    return None;
                }
                // Copy only the first extractable resource of the actual
                // container. Ghost authoring never applies the proposed debit.
                fluid_storage::ContainerMove::inspect(
                    &item.raw,
                    None,
                    fluid_storage::FluidClick::InsertEntire,
                )
                .map(|movement| movement.resource)
            })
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
        self.adjust(i128::from(step) * 1000)
    }

    pub fn decimal_step(&mut self, step: i64) -> bool {
        self.adjust(i128::from(step))
    }

    fn adjust(&mut self, step: i128) -> bool {
        let old = i128::from(self.amount) * 1000 + i128::from(self.fraction);
        let new = (old + step).clamp(0, i128::from(i64::MAX) * 1000);
        let changed = new != old;
        self.amount = (new / 1000) as u64;
        self.fraction = (new % 1000) as u16;
        changed
    }

    pub fn display_amount(&self) -> String {
        if self.fraction == 0 {
            self.amount.to_string()
        } else {
            format!("{}.{:03}", self.amount, self.fraction)
                .trim_end_matches('0')
                .to_owned()
        }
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
            fraction: match saved.get("fraction") {
                None => 0,
                Some(Value::Short(value)) if (0..1000).contains(value) => *value as u16,
                _ => return None,
            },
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
        if self.fraction >= 1000 {
            return None;
        }
        if self.fraction != 0 {
            saved.insert("fraction".into(), Value::Short(self.fraction as i16));
        }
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

/// A second allowed face or a legacy exact view may confirm the same bank
/// balance, but never contributes that exact variant a second time.
fn new_bank_amount(
    bank: &mut Vec<(Resource, u64)>,
    readings: impl IntoIterator<Item = (Resource, u64)>,
) -> Option<u64> {
    let mut added = 0u64;
    for (resource, amount) in readings {
        match bank.iter().find(|(old, _)| *old == resource) {
            Some((_, existing)) if *existing == amount => {}
            Some(_) => return None,
            None => {
                bank.push((resource, amount));
                added = added.saturating_add(amount);
            }
        }
    }
    Some(added)
}

/// Preserve exact visible typed rows before collapsing physical aliases.
/// More than one compartment may hold the Detector's requested base ID.
fn visible_variants(tanks: Vec<Tank>, wanted: &Resource) -> Option<Vec<(Resource, u64)>> {
    let mut visible: Vec<(Resource, u64)> = Vec::new();
    for tank in tanks {
        let Some(fluid) = tank.fluid.filter(|fluid| fluid.id == wanted.id) else {
            continue;
        };
        let resource = Resource {
            id: fluid.id,
            components: if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            },
        };
        if let Some((_, amount)) = visible.iter_mut().find(|(old, _)| *old == resource) {
            *amount = amount.saturating_add(u64::from(tank.amount));
        } else {
            visible.push((resource, u64::from(tank.amount)));
        }
    }
    Some(visible)
}

fn local_legacy_amount(
    world: World<'_>,
    endpoint: crate::transfer::Endpoint,
    wanted: &Resource,
) -> Option<u64> {
    fluid_storage::external_tanks(world, endpoint)
        .unwrap_or_default()
        .into_iter()
        .try_fold(0u64, |sum, tank| {
            let Some(fluid) = tank.fluid.filter(|fluid| fluid.id == wanted.id) else {
                return Some(sum);
            };
            let patch: Compound = if fluid.components.is_empty() {
                Compound::new()
            } else {
                fastnbt::from_bytes(&fluid.components).ok()?
            };
            Some(if patch == wanted.components {
                sum.saturating_add(u64::from(tank.amount))
            } else {
                sum
            })
        })
}

pub fn load(world: World<'_>, site: Pos) -> Option<Detector> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Detector) -> bool) -> bool {
    settings::update(world, site, change)
}
