//! Create 6.0.10 tank storage, capacity and controller NBT.

use super::{network::FluidHandler, pipe_connection::FluidStack};
use crate::release_saved_fields::SavedFields;

/// Create's FluidTankBlockEntity.MAX_SIZE (horizontal dimensions).
pub const MAX_WIDTH: u8 = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TankShapeError {
    InvalidDimensions,
    CapacityOverflow,
}

/// The controller holds the fluid for all width * width * height blocks.
/// Capacity per block and maximum height are Create server configuration values,
/// so neither is hard-coded to an arbitrary pack default.
#[derive(Clone, Debug)]
pub struct TankInventory {
    width: u8,
    height: u16,
    max_height: u16,
    millibuckets_per_block: u32,
    creative: bool,
    addon: Option<(
        &'static str,
        moddedmc_api::services::create_fluid_tanks::FluidFilter,
    )>,
    fluid: Option<FluidStack>,
    window: bool,
}

fn capacity_for(
    width: u8,
    height: u16,
    max_height: u16,
    millibuckets_per_block: u32,
) -> Result<u32, TankShapeError> {
    if width == 0
        || width > MAX_WIDTH
        || height == 0
        || height > max_height
        || millibuckets_per_block == 0
    {
        return Err(TankShapeError::InvalidDimensions);
    }

    u32::from(width)
        .checked_mul(u32::from(width))
        .and_then(|area| area.checked_mul(u32::from(height)))
        .and_then(|blocks| blocks.checked_mul(millibuckets_per_block))
        .filter(|capacity| *capacity <= i32::MAX as u32)
        .ok_or(TankShapeError::CapacityOverflow)
}

impl TankInventory {
    /// A newly placed tank is a 1x1x1 controller, with windows enabled.
    pub fn new(millibuckets_per_block: u32, max_height: u16) -> Result<Self, TankShapeError> {
        capacity_for(1, 1, max_height, millibuckets_per_block)?;
        Ok(Self {
            width: 1,
            height: 1,
            max_height,
            millibuckets_per_block,
            creative: false,
            addon: None,
            fluid: None,
            window: true,
        })
    }

    pub(super) fn creative(mut self, creative: bool) -> Self {
        self.creative = creative;
        self
    }

    pub(super) fn addon(
        mut self,
        id: &'static str,
        filter: moddedmc_api::services::create_fluid_tanks::FluidFilter,
    ) -> Self {
        self.addon = Some((id, filter));
        self
    }

    pub(super) fn family(&self) -> &'static str {
        if let Some((id, _)) = self.addon {
            id
        } else if self.creative {
            super::tank_runtime::CREATIVE_ID
        } else {
            super::tank_runtime::ID
        }
    }

    pub(crate) fn is_creative(&self) -> bool {
        self.creative
    }

    pub(super) fn set_contained_fluid(&mut self, fluid: Option<FluidStack>) {
        let capacity = self.capacity();
        self.fluid = fluid.map(|mut fluid| {
            fluid.amount = capacity;
            fluid
        });
    }

    pub fn width(&self) -> u8 {
        self.width
    }

    pub fn height(&self) -> u16 {
        self.height
    }

    pub(super) fn max_height(&self) -> u16 {
        self.max_height
    }

    pub(super) fn capacity_per_block(&self) -> u32 {
        self.millibuckets_per_block
    }

    pub(super) fn block_count(&self) -> u32 {
        u32::from(self.width).pow(2) * u32::from(self.height)
    }

    pub fn window(&self) -> bool {
        self.window
    }

    pub fn set_window(&mut self, enabled: bool) {
        self.window = enabled;
    }

    pub fn capacity(&self) -> u32 {
        // Validated by new() and resize().
        self.block_count() * self.millibuckets_per_block
    }

    pub(super) fn fill_stored(&mut self, offered: &FluidStack, simulate: bool) -> u32 {
        if self.creative {
            return offered.amount;
        }
        if offered.is_empty()
            || self
                .fluid
                .as_ref()
                .is_some_and(|existing| !existing.same_fluid_same_components(offered))
        {
            return 0;
        }
        let accepted = offered
            .amount
            .min(self.capacity().saturating_sub(self.amount()));
        if !simulate && accepted != 0 {
            if let Some(stored) = &mut self.fluid {
                stored.amount += accepted;
            } else {
                let mut stored = offered.clone();
                stored.amount = accepted;
                self.fluid = Some(stored);
            }
        }
        accepted
    }

    pub fn amount(&self) -> u32 {
        self.fluid.as_ref().map_or(0, |fluid| fluid.amount)
    }

    pub fn fluid(&self) -> Option<&FluidStack> {
        self.fluid.as_ref()
    }

    /// Store the Create controller tank shape and single-fluid inventory as NBT.
    /// Boiler and positional state are owned by the enclosing block entity.
    pub fn write_controller_nbt(&self) -> std::collections::HashMap<String, fastnbt::Value> {
        let mut data = std::collections::HashMap::new();
        SavedFields {
            window: self.window,
            width: i32::from(self.width),
            height: i32::from(self.height),
        }
        .write_to(&mut data);
        data.insert("TankContent".into(), self.content_nbt());
        data
    }

    pub(super) fn content_nbt(&self) -> fastnbt::Value {
        use fastnbt::Value;
        use std::collections::HashMap;
        let mut content = HashMap::new();
        if let Some(fluid) = &self.fluid {
            let mut saved = HashMap::from([
                ("id".into(), Value::String(fluid.id.clone())),
                ("amount".into(), Value::Int(fluid.amount as i32)),
            ]);
            if let Some(components) = &fluid.components {
                saved.insert("components".into(), components.clone());
            }
            content.insert("Fluid".into(), Value::Compound(saved));
        }
        Value::Compound(content)
    }

    /// Reject malformed controller shapes or fluid payloads transactionally.
    pub fn read_controller_nbt(
        &mut self,
        data: &std::collections::HashMap<String, fastnbt::Value>,
    ) -> Result<(), TankShapeError> {
        let SavedFields {
            window,
            width,
            height,
        } = SavedFields::read(data).ok_or(TankShapeError::InvalidDimensions)?;
        let width = u8::try_from(width).map_err(|_| TankShapeError::InvalidDimensions)?;
        let height = u16::try_from(height).map_err(|_| TankShapeError::InvalidDimensions)?;
        // The configured height governs new formation. The release deserializes
        // an existing controller's dimensions and its saved fluid independently.
        let is_create = self.addon.is_none();
        let old_height_limit = if is_create { u16::MAX } else { self.max_height };
        let capacity = capacity_for(width, height, old_height_limit, self.millibuckets_per_block)?;
        let content = data
            .get("TankContent")
            .ok_or(TankShapeError::InvalidDimensions)?;
        let buffer_limit = if is_create { i32::MAX as u32 } else { capacity };
        let mut fluid = Self::fluid_from_content(content, buffer_limit)?;
        if self.creative
            && let Some(fluid) = &mut fluid
        {
            fluid.amount = capacity;
        }
        self.width = width;
        self.height = height;
        self.window = window;
        self.fluid = fluid;
        Ok(())
    }

    pub(super) fn read_content_nbt(
        &mut self,
        content: &fastnbt::Value,
    ) -> Result<(), TankShapeError> {
        self.fluid = Self::fluid_from_content(content, self.capacity())?;
        Ok(())
    }

    fn fluid_from_content(
        content: &fastnbt::Value,
        capacity: u32,
    ) -> Result<Option<FluidStack>, TankShapeError> {
        use fastnbt::Value;
        let Value::Compound(content) = content else {
            return Err(TankShapeError::InvalidDimensions);
        };
        match content.get("Fluid") {
            None => Ok(None),
            Some(Value::Compound(tag)) => {
                let id = match tag.get("id") {
                    Some(Value::String(id)) if !id.is_empty() => id.clone(),
                    _ => return Err(TankShapeError::InvalidDimensions),
                };
                let amount = match tag.get("amount") {
                    Some(Value::Int(amount)) if *amount > 0 => *amount as u32,
                    _ => return Err(TankShapeError::InvalidDimensions),
                };
                let stack = FluidStack {
                    id,
                    amount: amount.min(capacity),
                    components: tag.get("components").cloned(),
                };
                if stack.is_empty() {
                    return Err(TankShapeError::InvalidDimensions);
                }
                Ok(Some(stack))
            }
            _ => Err(TankShapeError::InvalidDimensions),
        }
    }
    /// Mirrors applyFluidTankSize: when the controller shrinks, excess fluid
    /// is drained. Return that discarded quantity explicitly to account for
    /// it in split/merge logic; never silently truncate on resize.
    pub fn resize(&mut self, width: u8, height: u16) -> Result<u32, TankShapeError> {
        let capacity = capacity_for(width, height, self.max_height, self.millibuckets_per_block)?;
        let overflow = self.amount().saturating_sub(capacity);
        self.width = width;
        self.height = height;
        if let Some(stored) = &mut self.fluid {
            stored.amount = if self.creative {
                capacity
            } else {
                stored.amount - overflow
            };
            if stored.amount == 0 {
                self.fluid = None;
            }
        }
        Ok(overflow)
    }
}

impl FluidHandler for TankInventory {
    fn handler_identity(&self) -> u64 {
        // Only used for the in-process model. Sided host adapters must report
        // their common underlying controller's identity, not wrapper addresses.
        self as *const Self as usize as u64
    }

    fn tank_count(&self) -> usize {
        1
    }

    fn fluid_in_tank(&self, tank: usize) -> Option<FluidStack> {
        (tank == 0).then(|| {
            self.fluid.clone().unwrap_or_else(|| FluidStack {
                id: String::new(),
                amount: 0,
                components: None,
            })
        })
    }

    fn fill(&mut self, offered: &FluidStack, simulate: bool) -> u32 {
        // SAFETY: declaration guarantees a process-lifetime callback borrowing a fluid ID.
        if self
            .addon
            .is_some_and(|(_, filter)| unsafe { !filter(offered.id.as_str().into()) })
        {
            return 0;
        }
        self.fill_stored(offered, simulate)
    }

    fn drain(&mut self, request: &FluidStack, simulate: bool) -> Option<FluidStack> {
        let stored = self.fluid.as_ref()?;
        if request.is_empty() || !stored.same_fluid_same_components(request) {
            return None;
        }
        let count = stored.amount.min(request.amount);
        if count == 0 {
            return None;
        }
        let mut extracted = stored.clone();
        extracted.amount = count;
        if !simulate && !self.creative {
            let remaining = stored.amount - count;
            if remaining == 0 {
                self.fluid = None;
            } else if let Some(stored) = &mut self.fluid {
                stored.amount = remaining;
            }
        }
        Some(extracted)
    }

    fn drain_any(&mut self, amount: u32, simulate: bool) -> Option<FluidStack> {
        let mut requested = self.fluid.as_ref()?.clone();
        requested.amount = amount;
        self.drain(&requested, simulate)
    }
}

#[cfg(test)]
mod settings_tests {
    use super::*;

    #[test]
    fn lowering_formation_limits_does_not_erase_a_saved_tank_or_its_water() {
        let mut original = TankInventory::new(8_000, 32).unwrap();
        original.resize(1, 3).unwrap();
        let water = FluidStack {
            id: "minecraft:water".into(),
            amount: 10_000,
            components: None,
        };
        assert_eq!(original.fill_stored(&water, false), 10_000);
        let nbt = original.write_controller_nbt();
        let mut smaller = TankInventory::new(2_000, 2).unwrap();
        smaller.read_controller_nbt(&nbt).unwrap();
        assert_eq!(
            (smaller.height(), smaller.capacity(), smaller.amount()),
            (3, 6_000, 10_000)
        );
        assert_eq!(smaller.fill_stored(&water, false), 0);
        assert_eq!(smaller.drain_any(5_000, false).unwrap().amount, 5_000);
        assert_eq!(smaller.amount(), 5_000);
        assert_eq!(smaller.resize(1, 3), Err(TankShapeError::InvalidDimensions));
    }
}
