//! Player-driven valve handles and their signed turn-angle setting.
use std::panic::{AssertUnwindSafe, catch_unwind};

use moddedmc_api::{
    RegistrationError, Registry,
    content::{self, Block, BlockMaterial, BlockUpdate, Content, State, World},
    interaction::{BlockUseResult, UseBlock},
    services::{self, create_value_settings as settings},
};

use crate::{
    StateIds, WorldLevel,
    hand_crank::{self, SPEED},
    kinetics::{FACES, Kind, face_axis},
    piston::axial_box,
    processing_recipes::item_id,
    sequenced_gearshift::Context,
};

const ENTITY: &str = "create:valve_handle";
const MAX_ANGLE: i32 = 180;
const USE_COOLDOWN: u8 = 4;
const DEGREES_PER_TICK_PER_RPM: f32 = 360.0 / 60.0 / 20.0;
const BLOCKS: [(&str, &str); 17] = [
    ("create:copper_valve_handle", "Copper Valve Handle"),
    ("create:black_valve_handle", "Black Valve Handle"),
    ("create:blue_valve_handle", "Blue Valve Handle"),
    ("create:brown_valve_handle", "Brown Valve Handle"),
    ("create:cyan_valve_handle", "Cyan Valve Handle"),
    ("create:gray_valve_handle", "Gray Valve Handle"),
    ("create:green_valve_handle", "Green Valve Handle"),
    ("create:light_blue_valve_handle", "Light Blue Valve Handle"),
    ("create:light_gray_valve_handle", "Light Gray Valve Handle"),
    ("create:lime_valve_handle", "Lime Valve Handle"),
    ("create:magenta_valve_handle", "Magenta Valve Handle"),
    ("create:orange_valve_handle", "Orange Valve Handle"),
    ("create:pink_valve_handle", "Pink Valve Handle"),
    ("create:purple_valve_handle", "Purple Valve Handle"),
    ("create:red_valve_handle", "Red Valve Handle"),
    ("create:white_valve_handle", "White Valve Handle"),
    ("create:yellow_valve_handle", "Yellow Valve Handle"),
];

pub(crate) fn is_handle(id: &str) -> bool {
    BLOCKS.iter().any(|(block, _)| *block == id)
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = hand_crank::variants()
        .map(|(face, wet, properties)| {
            (
                face,
                wet,
                properties,
                [axial_box(face, 0, 4, 5, 11), axial_box(face, 3, 8, 1, 15)],
            )
        })
        .collect();
    for (id, display_name) in BLOCKS {
        let path = &id["create:".len()..];
        let model = format!("create:block/{path}");
        let states: Vec<_> = rows
            .iter()
            .map(|(face, wet, properties, shape)| {
                let ([x, y], orientation) = hand_crank::orientation(*face);
                State {
                    properties,
                    physical: if *wet {
                        "minecraft:oak_slab[type=bottom,waterlogged=true]"
                    } else {
                        "minecraft:copper_block"
                    },
                    model: "",
                    rotating_model: &model,
                    x,
                    y,
                    orientation,
                    shape,
                }
            })
            .collect();
        content.add_block(
            registry,
            &Block {
                id,
                display_name,
                entity: ENTITY,
                item_model: &format!("create:item/{path}"),
                states: &states,
            },
            Some(crate::placed_state),
        )?;
        content.set_block_material(
            registry,
            id,
            &BlockMaterial {
                template: "minecraft:copper_block",
                hardness: None,
                map_color: None,
            },
        )?;
        crate::value_settings::add_provider(id, "ScrollValue", "Turn angle", false, read, write)?;
    }
    Ok(())
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for (id, _) in BLOCKS {
        for (face, _, properties) in hand_crank::variants() {
            states.add(content, id, &properties, Some(Kind::ValveHandle(face)));
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(crate) struct Turn {
    pub angle: i32,
    pub total_use_ticks: i32,
    pub target_angle: i32,
    pub cooldown: u8,
    pub backwards: bool,
}

impl Default for Turn {
    fn default() -> Self {
        Self {
            angle: 45,
            total_use_ticks: 0,
            target_angle: 0,
            cooldown: 0,
            backwards: false,
        }
    }
}

impl Turn {
    pub(crate) fn validate(&mut self) {
        self.angle = self.angle.clamp(-MAX_ANGLE, MAX_ANGLE);
        self.total_use_ticks = self.total_use_ticks.clamp(0, use_ticks(MAX_ANGLE));
        self.target_angle = self.target_angle.clamp(-MAX_ANGLE, MAX_ANGLE);
    }

    pub(crate) fn rendered_rpm(self, ticks: i32, speed: f32) -> f32 {
        if ticks == 0 || self.total_use_ticks <= 0 {
            return speed;
        }
        self.target_angle.unsigned_abs() as f32 * speed.signum()
            / (self.total_use_ticks as f32 * DEGREES_PER_TICK_PER_RPM)
    }
}

fn use_ticks(angle: i32) -> i32 {
    (f64::from(angle.abs()) / f64::from(SPEED as f32 * DEGREES_PER_TICK_PER_RPM)).ceil() as i32 + 2
}

pub(crate) fn use_block(context: &UseBlock<'_>, states: &'static StateIds) -> BlockUseResult {
    if context.with_item && context.stack.count() == 0 {
        return BlockUseResult::TryEmptyHand;
    }
    if !context.player.is_some_and(|player| player.may_build()) {
        return BlockUseResult::Pass;
    }
    let held = context
        .stack
        .read()
        .and_then(|bytes| fastnbt::from_bytes(&bytes).ok());
    let held = held.as_ref().and_then(item_id);
    if held == Some(crate::WRENCH) && context.sneaking {
        return BlockUseResult::Pass;
    }
    let Some(known) = states.by_id.get(&context.state) else {
        return BlockUseResult::Pass;
    };
    if let Some(color) = held
        .and_then(|id| id.strip_prefix("minecraft:"))
        .and_then(|id| id.strip_suffix("_dye"))
        && crate::wrenchable::DYES.contains(&color)
        && let Some((_, properties)) = known.selector.split_once('[')
        && let Some(state) = states.lookup(&format!("create:{color}_valve_handle[{properties}"))
        && state != context.state
    {
        let changed = context.world.write(&[BlockUpdate {
            position: context.position,
            state,
            flags: content::UPDATE_ALL,
        }]);
        if changed != 1 {
            return BlockUseResult::Fail;
        }
        crate::with_world(context.world, |kinetics| {
            if let Some(be) = kinetics.get_mut(context.position) {
                be.dirty = true;
                crate::flush(context.world, kinetics);
            }
        });
        return BlockUseResult::Success;
    }
    let world = context.world;
    let pos = context.position;
    crate::with_world(world, |kinetics| {
        let Some(be) = kinetics.get_mut(pos) else {
            return;
        };
        let Some(turn) = &mut be.valve_handle else {
            return;
        };
        if be.speed != 0.0 || be.generated != 0 || turn.cooldown != 0 {
            return;
        }
        let angle = turn.angle.abs();
        turn.backwards = context.sneaking;
        turn.total_use_ticks = use_ticks(angle);
        turn.target_angle = (if angle > 135 { 180 } else { 90 }) * turn.angle.signum();
        turn.cooldown = USE_COOLDOWN;
        let ticks = if turn.backwards ^ (turn.angle < 0) {
            -turn.total_use_ticks
        } else {
            turn.total_use_ticks
        };
        be.sequence = Some(Context::turn_angle(SPEED, angle));
        kinetics.set_generated(&mut WorldLevel { world, states }, pos, ticks);
    });
    BlockUseResult::Success
}

fn reading(world: World<'_>, ctx: &settings::Context) -> Option<settings::Reading> {
    let snapshot = world.entity_snapshot(ctx.position)?;
    if snapshot.state != ctx.state || snapshot.incarnation != ctx.incarnation {
        return None;
    }
    let Kind::ValveHandle(facing) = crate::states()?.kind(ctx.state)? else {
        return None;
    };
    if ctx.purpose == settings::EDIT {
        let axis = usize::from(face_axis(facing));
        let mut center = [0.5; 3];
        center[axis] += FACES[usize::from(facing)][axis] as f32 * (0.5 - 4.5 / 16.0);
        let distance: f32 = ctx
            .hit
            .into_iter()
            .zip(center)
            .map(|(hit, center)| (hit - center).powi(2))
            .sum();
        if ctx.face != facing || distance >= (0.5_f32 / 1.5).powi(2) {
            return None;
        }
    }
    let angle = crate::with_world(world, |kinetics| {
        let be = kinetics.get(ctx.position)?;
        let turn = be.valve_handle?;
        (ctx.purpose != settings::EDIT || be.generated == 0).then_some(turn.angle)
    })?;
    Some(settings::Reading {
        row: i32::from(angle >= 0),
        value: angle.abs(),
        min: 0,
        max: MAX_ANGLE,
        step: 1,
        rows: 2,
    })
}

unsafe extern "C" fn read(ctx: *const settings::Context, out: *mut settings::Reading) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller supplies the synchronous service arguments.
        let Some((ctx, out)) = (unsafe { ctx.as_ref() }).zip(unsafe { out.as_mut() }) else {
            return false;
        };
        // SAFETY: the service borrows the world for this call.
        let Some(value) =
            (unsafe { services::with_borrowed_world(ctx.world, |world| reading(world, ctx)) })
                .flatten()
        else {
            return false;
        };
        *out = value;
        true
    }))
    .unwrap_or(false)
}

unsafe extern "C" fn write(
    ctx: *const settings::Context,
    expected: *const settings::Reading,
    row: i32,
    value: i32,
) -> bool {
    catch_unwind(AssertUnwindSafe(|| {
        // SAFETY: the caller supplies the synchronous service arguments.
        let Some((ctx, expected)) = (unsafe { ctx.as_ref() }).zip(unsafe { expected.as_ref() })
        else {
            return false;
        };
        if !(0..=1).contains(&row) || !matches!(ctx.purpose, settings::EDIT | settings::COPY) {
            return false;
        }
        // SAFETY: the service borrows the world for this call.
        (unsafe {
            services::with_borrowed_world(ctx.world, |world| {
                if reading(world, ctx) != Some(*expected) {
                    return false;
                }
                let Some(snapshot) = world.entity_snapshot(ctx.position).filter(|stored| {
                    stored.state == ctx.state && stored.incarnation == ctx.incarnation
                }) else {
                    return false;
                };
                let Ok(mut nbt) = fastnbt::from_bytes::<crate::filtering::Compound>(&snapshot.nbt)
                else {
                    return false;
                };
                let angle = value.clamp(1, MAX_ANGLE) * if row == 0 { -1 } else { 1 };
                nbt.insert("ScrollValue".into(), fastnbt::Value::Int(angle));
                if !fastnbt::to_bytes(&nbt)
                    .is_ok_and(|bytes| world.compare_entity(ctx.position, &snapshot, &bytes))
                {
                    return false;
                }
                crate::with_world(world, |kinetics| {
                    let Some(be) = kinetics.get_mut(ctx.position) else {
                        return false;
                    };
                    let Some(turn) = &mut be.valve_handle else {
                        return false;
                    };
                    turn.angle = angle;
                    true
                })
            })
        })
        .unwrap_or(false)
    }))
    .unwrap_or(false)
}
