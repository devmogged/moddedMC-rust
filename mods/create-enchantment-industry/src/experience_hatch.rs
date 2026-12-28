//! Fabric 2.5.4 ExperienceHatchBehaviour's transfer limits.
//! Amounts at this boundary are raw Fabric units, not millibuckets.

use crate::experience::ExperienceError;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Content, EntitySnapshot, World, placement},
    interaction::{self, BlockUseResult, PlayerExperience, UseBlock},
    services::{self, create_fluid_tanks::Hatch},
};
use std::{collections::HashMap, sync::OnceLock};

const HATCH: Hatch = Hatch("create_enchantment_industry:experience_hatch");
static CONTENT: OnceLock<Content> = OnceLock::new();
static EXPERIENCE: OnceLock<PlayerExperience> = OnceLock::new();

#[repr(C)]
struct Exchange {
    size: usize,
    exchange: unsafe extern "C" fn(Pos, Pos, u32, abi::Str, abi::Str, u32, bool, abi::Sink) -> u32,
}
static EXCHANGE: OnceLock<&'static Exchange> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    placement::require()?;
    let _ = CONTENT.set(content);
    let _ = EXPERIENCE.set(interaction::require_player_experience()?);
    // SAFETY: the version identifies the immutable service table.
    let _ = EXCHANGE.set(unsafe { services::require("create:unsided_fluid_exchange", 1)? });
    Ok(())
}

fn facing(state: u32) -> Option<usize> {
    HATCH.facing(*CONTENT.get()?, state)
}

pub(crate) fn is_state(id: u32) -> bool {
    facing(id).is_some()
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    HATCH.register(content, registry, "Experience Hatch")
}

fn attached(pos: Pos, facing: usize) -> Pos {
    let [x, z] = [[0, -1], [0, 1], [-1, 0], [1, 0]][facing];
    Pos {
        x: pos.x + x,
        y: pos.y,
        z: pos.z + z,
    }
}

unsafe extern "C" fn collect(ctx: *mut std::ffi::c_void, _: u64, bytes: abi::Str) {
    // SAFETY: the caller provides a live vector and the service lends bytes.
    unsafe { (&mut *ctx.cast::<Vec<u8>>()).extend_from_slice(bytes.bytes()) };
}

fn proposal(
    world: World<'_>,
    pos: Pos,
    fluid: &str,
    amount: u32,
    drain: bool,
) -> Option<(Pos, EntitySnapshot, Vec<u8>, u32)> {
    let service = EXCHANGE.get()?;
    let member = world.entity_snapshot(pos)?;
    let data = fastnbt::from_bytes::<HashMap<String, Value>>(&member.nbt).ok()?;
    let controller = if matches!(data.get("id"), Some(Value::String(id)) if id == "create:fluid_tank")
    {
        data.get("Controller")
    } else {
        None
    };
    let owner = match controller {
        None => pos,
        Some(Value::IntArray(array)) => {
            let &[x, y, z] = array.as_ref() else {
                return None;
            };
            Pos { x, y, z }
        }
        _ => return None,
    };
    let old = if owner == pos {
        member
    } else {
        world.entity_snapshot(owner)?
    };
    let mut next = Vec::new();
    // SAFETY: all borrowed buffers and the output sink live for this call.
    let moved = unsafe {
        (service.exchange)(
            pos,
            owner,
            old.state,
            abi::Str::new(&old.nbt),
            abi::Str::from(fluid),
            amount,
            drain,
            abi::Sink {
                ctx: (&raw mut next).cast(),
                put: collect,
            },
        )
    };
    (moved > 0 && moved <= amount && !next.is_empty()).then_some((owner, old, next, moved))
}

pub fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    let Some(facing) = facing(ctx.state) else {
        return BlockUseResult::Pass;
    };
    if let Some(result) = crate::hatch_controls::interact(ctx, facing) {
        return result;
    }
    if ctx.stack.count() != 0 {
        return BlockUseResult::Pass;
    }
    let Some(player) = ctx.player.and_then(|entity| entity.as_player()) else {
        return BlockUseResult::Pass;
    };
    let Some(xp) = EXPERIENCE.get() else {
        return BlockUseResult::Fail;
    };
    let Some(balance) = xp.balance(&player) else {
        return BlockUseResult::Fail;
    };
    let Some(data) = ctx
        .world
        .entity(ctx.position)
        .and_then(|nbt| fastnbt::from_bytes::<HashMap<String, Value>>(&nbt).ok())
    else {
        return BlockUseResult::Fail;
    };
    // Resolve the current effective map on every use. A removed map entry
    // leaves the saved ghost intact but disables its exchange.
    let Some((fluid, unit)) = crate::hatch_controls::selected_fluid(&data) else {
        return BlockUseResult::Fail;
    };
    let scroll = match data.get("Scroll") {
        Some(Value::Int(value)) if *value >= 0 => *value as u32,
        None => 0,
        _ => return BlockUseResult::Fail,
    };
    let limit = if unit == 1 {
        HatchLimit::experience(scroll)
    } else {
        HatchLimit { scroll, unit }
    };
    let Ok(max) = limit.bounded_mb(balance, ctx.sneaking) else {
        return BlockUseResult::Fail;
    };
    let pos = attached(ctx.position, facing);
    let Some((owner, old, next, moved)) = proposal(ctx.world, pos, &fluid, max, ctx.sneaking) else {
        return BlockUseResult::Pass;
    };
    let points = (moved / unit) as i32;
    let delta = if ctx.sneaking { points } else { -points };
    if !xp.compare(&player, balance, delta) {
        return BlockUseResult::Fail;
    }
    if !ctx.world.compare_entity(owner, &old, &next) {
        // Synchronous rollback; not a cross-file durable transaction.
        xp.compare(&player, balance + delta, -delta);
        return BlockUseResult::Fail;
    }
    if let (Some(mobs), Some(entity)) = (crate::content::MOBS.get(), ctx.player) {
        let trigger = if ctx.sneaking {
            crate::content::SPIRITUAL_RETURN
        } else {
            crate::content::SPIRIT_TAKING
        };
        mobs.fire_criterion_trigger(entity, trigger, "{}");
    }
    BlockUseResult::Success
}

const RAW_PER_MB: i64 = 81;
const POINTS_PER_SCROLL: i64 = 10;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HatchLimit {
    pub scroll: u32,
    /// Millibuckets per experience point; zero for an unsupported fluid.
    pub unit: u32,
}

impl HatchLimit {
    pub const fn experience(scroll: u32) -> Self {
        Self { scroll, unit: 1 }
    }

    fn bounded_mb(self, balance: i32, drain: bool) -> Result<u32, ExperienceError> {
        let available = u32::try_from(balance).map_err(|_| ExperienceError::Overflow)?;
        if self.unit == 0 {
            return Ok(0);
        }
        let raw = if drain {
            self.drain_raw()?
        } else {
            self.fill_raw(available)?
        };
        // The release credits floor(mB / unit), including a possible
        // nonzero fluid movement with zero points. Leave room for that
        // remainder without overflowing the existing signed XP balance.
        let cap = if drain {
            u64::from(i32::MAX as u32 - available) * u64::from(self.unit)
                + u64::from(self.unit - 1)
        } else {
            u64::from(available) * u64::from(self.unit)
        };
        Ok(((raw / RAW_PER_MB) as u64)
            .min(cap)
            .min(u64::from(u32::MAX)) as u32)
    }

    pub fn drain_raw(self) -> Result<i64, ExperienceError> {
        if self.unit == 0 {
            return Ok(0);
        }
        if self.scroll == 0 {
            return Ok(i64::MAX);
        }
        i64::from(self.scroll)
            .checked_mul(POINTS_PER_SCROLL)
            .and_then(|v| v.checked_mul(i64::from(self.unit)))
            .and_then(|v| v.checked_mul(RAW_PER_MB))
            .ok_or(ExperienceError::Overflow)
    }

    pub fn fill_raw(self, experience: u32) -> Result<i64, ExperienceError> {
        if experience == 0 || self.unit == 0 {
            return Ok(0);
        }
        // The released Fabric method omits the unit multiplier in unlimited mode.
        let mb = if self.scroll == 0 {
            i64::from(experience)
        } else {
            let xp = i64::from(experience).min(i64::from(self.scroll) * POINTS_PER_SCROLL);
            xp.checked_mul(i64::from(self.unit))
                .ok_or(ExperienceError::Overflow)?
        };
        mb.checked_mul(RAW_PER_MB).ok_or(ExperienceError::Overflow)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mapped_hatch_amounts_keep_release_unlimited_and_partial_rounding() {
        let finite = HatchLimit { scroll: 1, unit: 7 };
        let unlimited = HatchLimit { scroll: 0, unit: 7 };
        assert_eq!(finite.bounded_mb(35, false), Ok(70));
        assert_eq!(finite.bounded_mb(4, false), Ok(28));
        assert_eq!(finite.bounded_mb(35, true), Ok(70));
        assert_eq!(unlimited.bounded_mb(35, false), Ok(35));
        assert_eq!(35 / unlimited.unit, 5);
        assert_eq!(3 / finite.unit, 0);
        assert_eq!(unlimited.bounded_mb(i32::MAX, true), Ok(6));
        assert_eq!(HatchLimit::experience(1).bounded_mb(35, false), Ok(10));
        assert_eq!(HatchLimit::experience(0).bounded_mb(35, false), Ok(35));
        assert_eq!(HatchLimit::experience(0).bounded_mb(i32::MAX, true), Ok(0));
    }
}
