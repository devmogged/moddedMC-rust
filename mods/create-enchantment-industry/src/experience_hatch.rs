//! Fabric 2.5.4 ExperienceHatchBehaviour's transfer limits.
//! Amounts at this boundary are raw Fabric units, not millibuckets.

use crate::experience::ExperienceError;
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{Block, Content, EntitySnapshot, Placement, ShapeBox, State, World},
    interaction::{self, BlockUseResult, PlayerExperience, UseBlock},
    mobs::{self, Mobs, MobsExtension},
    services,
};
use std::{collections::HashMap, sync::OnceLock};

const ID: &str = "create_enchantment_industry:experience_hatch";
const XP: &str = "create_enchantment_industry:experience";
const FACINGS: [&str; 4] = ["north", "south", "west", "east"];
static CONTENT: OnceLock<Content> = OnceLock::new();
static EXPERIENCE: OnceLock<PlayerExperience> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
const DEPOSIT_TRIGGER: &str = "create_enchantment_industry:spirit_taking";
const WITHDRAW_TRIGGER: &str = "create_enchantment_industry:spiritual_return";

#[repr(C)]
struct Exchange {
    size: usize,
    exchange: unsafe extern "C" fn(Pos, Pos, u32, abi::Str, abi::Str, u32, bool, abi::Sink) -> u32,
}
static EXCHANGE: OnceLock<&'static Exchange> = OnceLock::new();

pub fn require(content: Content) -> Result<(), InterfaceUnavailable> {
    let _ = CONTENT.set(content);
    let _ = EXPERIENCE.set(interaction::require_player_experience()?);
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::CriterionTriggers)?;
    let _ = MOBS.set(mobs);
    crate::hatch_controls::require()?;
    // SAFETY: the version identifies the immutable service table.
    let _ = EXCHANGE.set(unsafe { services::require("create:unsided_fluid_exchange", 1)? });
    Ok(())
}

fn properties(facing: usize, wet: bool) -> String {
    format!("facing={},waterlogged={wet}", FACINGS[facing])
}

fn state(facing: usize, wet: bool) -> Option<u32> {
    CONTENT
        .get()?
        .state(&format!("{ID}[{}]", properties(facing, wet)))
}

fn shape(facing: usize) -> [ShapeBox; 4] {
    [
        (1, 0, 15, 16, 2),
        (2, 2, 14, 13, 4),
        (2, 4, 14, 11, 6),
        (2, 6, 14, 9, 8),
    ]
    .map(|(lo, y, hi, top, depth)| {
        let (min, max) = match facing {
            0 => ([lo, y, 0], [hi, top, depth]),
            1 => ([lo, y, 16 - depth], [hi, top, 16]),
            2 => ([0, y, lo], [depth, top, hi]),
            _ => ([16 - depth, y, lo], [16, top, hi]),
        };
        ShapeBox { min, max }
    })
}

pub(crate) fn facing(id: u32) -> Option<usize> {
    (0..4).find(|&facing| {
        [false, true]
            .into_iter()
            .any(|wet| state(facing, wet) == Some(id))
    })
}

pub(crate) fn is_state(id: u32) -> bool {
    facing(id).is_some()
}

pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    let facing = usize::from((args.face ^ 1).checked_sub(2)?);
    if facing >= FACINGS.len() {
        return None;
    }
    state(
        facing,
        args.world.fluid_id(args.position).as_deref() == Some("minecraft:water"),
    )
}

pub fn register(content: Content, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let mobs = MOBS.get().ok_or(RegistrationError::InvalidDefinition)?;
    for trigger in [DEPOSIT_TRIGGER, WITHDRAW_TRIGGER] {
        mobs.register_criterion_trigger(registry, trigger)?;
    }
    let rows: Vec<_> = (0..4)
        .flat_map(|facing| {
            [false, true].map(move |wet| {
                (
                    facing,
                    properties(facing, wet),
                    format!("minecraft:iron_chain[axis=y,waterlogged={wet}]"),
                    shape(facing),
                )
            })
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(facing, properties, physical, shape)| State {
            properties,
            physical,
            model: "create_enchantment_industry:block/experience_hatch",
            rotating_model: "",
            x: 0,
            y: [0, 180, 270, 90][*facing],
            orientation: hatch_orientation(*facing),
            shape,
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Experience Hatch",
            entity: ID,
            item_model: "create_enchantment_industry:item/experience_hatch",
            states: &states,
        },
        Some(crate::grindstone_machine::place),
    )
}

fn hatch_orientation(facing: usize) -> [f32; 4] {
    // ItemDisplayRenderer applies another half-turn around Y before drawing
    // the model. Cancel it so the released rear plate faces its support.
    let yaw = 180.0 - f32::from([0i16, 180, 270, 90][facing]);
    let (sin, cos) = (yaw.to_radians() * 0.5).sin_cos();
    [0., sin, 0., cos]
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
            abi::Str::from(XP),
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
    let Some(entity) = ctx.player else {
        return BlockUseResult::Pass;
    };
    let Some(player) = entity.as_player() else {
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
    // The currently registered ordinary experience fluid is the default,
    // or may be selected by a ghost sample of a Bottle o' Enchanting.
    if !crate::hatch_controls::ordinary_filter(&data) {
        return BlockUseResult::Fail;
    }
    let scroll = match data.get("Scroll") {
        Some(Value::Int(value)) if *value >= 0 => *value as u32,
        None => 0,
        _ => return BlockUseResult::Fail,
    };
    let limit = HatchLimit::experience(scroll);
    let raw = if ctx.sneaking {
        limit.drain_raw()
    } else {
        limit.fill_raw(balance as u32)
    };
    let Ok(raw) = raw else {
        return BlockUseResult::Fail;
    };
    let max = (raw / RAW_PER_MB).min(i64::from(if ctx.sneaking {
        i32::MAX - balance
    } else {
        balance
    })) as u32;
    let pos = attached(ctx.position, facing);
    let Some((owner, old, next, moved)) = proposal(ctx.world, pos, max, ctx.sneaking) else {
        return BlockUseResult::Pass;
    };
    let delta = if ctx.sneaking {
        moved as i32
    } else {
        -(moved as i32)
    };
    if !xp.compare(&player, balance, delta) {
        return BlockUseResult::Fail;
    }
    if !ctx.world.compare_entity(owner, &old, &next) {
        // Synchronous rollback; not a cross-file durable transaction.
        xp.compare(&player, balance + delta, -delta);
        return BlockUseResult::Fail;
    }
    // The release awards the clicking player only after a nonempty transfer
    // commits. Fire the original custom criterion so other datapacks can
    // also subscribe, rather than directly granting just our own node.
    if let Some(mobs) = MOBS.get() {
        mobs.fire_criterion_trigger(
            entity,
            if ctx.sneaking {
                WITHDRAW_TRIGGER
            } else {
                DEPOSIT_TRIGGER
            },
            "{}",
        );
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
    fn overflow_rotation_keeps_rear_plate_on_attached_face() {
        for (facing, expected) in [[0., -1.], [0., 1.], [-1., 0.], [1., 0.]]
            .into_iter()
            .enumerate()
        {
            let [_, s, _, c] = hatch_orientation(facing);
            // The item's built-in half-turn maps its north-facing normal
            // to south before the supplied quaternion is applied.
            let rendered = [2. * s * c, c * c - s * s];
            for (actual, expected) in rendered.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn no_filter_is_experience_and_zero_scroll_is_unlimited() {
        assert_eq!(HatchLimit::experience(0).drain_raw(), Ok(i64::MAX));
        assert_eq!(HatchLimit::experience(0).fill_raw(73), Ok(73 * 81));
        assert_eq!(HatchLimit::experience(2).fill_raw(73), Ok(20 * 81));
        assert_eq!(HatchLimit::experience(2).fill_raw(7), Ok(7 * 81));
        assert_eq!(HatchLimit::experience(2).drain_raw(), Ok(20 * 81));
    }

    #[test]
    fn data_map_fluid_preserves_released_unlimited_fill_quirk() {
        let limit = HatchLimit { scroll: 2, unit: 3 };
        assert_eq!(limit.fill_raw(73), Ok(60 * 81));
        assert_eq!(limit.drain_raw(), Ok(60 * 81));
        let unlimited = HatchLimit { scroll: 0, unit: 3 };
        assert_eq!(unlimited.fill_raw(73), Ok(73 * 81));
        assert_eq!(unlimited.drain_raw(), Ok(i64::MAX));
    }

    #[test]
    fn unsupported_fluid_and_zero_xp_never_request_a_transfer() {
        let unknown = HatchLimit { scroll: 0, unit: 0 };
        assert_eq!(unknown.fill_raw(73), Ok(0));
        assert_eq!(unknown.drain_raw(), Ok(0));
        assert_eq!(HatchLimit::experience(2).fill_raw(0), Ok(0));
    }
}
