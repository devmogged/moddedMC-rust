//! Mechanical grindstone shaft geometry and network lifecycle.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, BlockUpdate, Content, ContentEvent, Placement, ShapeBox, State, World},
    interaction::{BlockUseResult, UseBlock, UseOnBlock, UseResult},
    services::create_kinetics::{self, Drive, Kinetics},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const ID: &str = "create_enchantment_industry:mechanical_grindstone";
const DRAIN: &str = "create_enchantment_industry:grindstone_drain";
const AXES: [&str; 3] = ["axis=x", "axis=y", "axis=z"];
const FACINGS: [&str; 4] = ["facing=north", "facing=south", "facing=west", "facing=east"];
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();

fn drive(axis: usize) -> Drive {
    if axis < 3 {
        Drive::consumer(axis as u8, [0b110000, 0b000011, 0b001100][axis], 4.0)
    } else {
        let face = axis - 1;
        Drive::consumer(if face < 4 { 2 } else { 0 }, 1 << face, 4.0)
    }
}

pub(crate) fn axis(state: u32) -> Option<usize> {
    let c = CONTENT.get()?;
    AXES.iter()
        .position(|p| c.state(&format!("{ID}[{p}]")) == Some(state))
        .or_else(|| {
            FACINGS
                .iter()
                .position(|p| c.state(&format!("{DRAIN}[{p}]")) == Some(state))
                .map(|i| i + 3)
        })
}

pub(crate) fn drain_kind(state: u32) -> Option<usize> {
    axis(state).filter(|&kind| kind >= 3)
}

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    c.require_extension(content::WorldExtension::ContentEntityTransaction)?;
    c.require_external_nbt_events()?;
    let _ = CONTENT.set(c);
    let _ = KINETICS.set(create_kinetics::require()?);
    crate::drain_processing::require(c)?;
    Ok(())
}

pub fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let shapes = [
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [0, 5, 5],
                max: [16, 11, 11],
            },
        ],
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [5, 0, 5],
                max: [11, 16, 11],
            },
        ],
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [5, 5, 0],
                max: [11, 11, 16],
            },
        ],
    ];
    let states = std::array::from_fn::<_, 3, _>(|i| State {
        properties: AXES[i],
        physical: "minecraft:stone",
        model: "create_enchantment_industry:block/mechanical_grindstone",
        rotating_model: "",
        x: [90, 0, 90][i],
        y: [90, 0, 180][i],
        orientation: [0., 0., 0., 1.],
        shape: &shapes[i],
    });
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Mechanical Grindstone",
            entity: ID,
            item_model: "create_enchantment_industry:item/mechanical_grindstone",
            states: &states,
        },
        Some(place),
    )?;
    let shape = [ShapeBox {
        min: [0, 0, 0],
        max: [16, 13, 16],
    }];
    let states = std::array::from_fn::<_, 4, _>(|i| State {
        properties: FACINGS[i],
        physical: "minecraft:copper_block",
        model: "create_enchantment_industry:block/grindstone_drain/block",
        rotating_model: "",
        x: 0,
        y: [0, 180, 270, 90][i],
        orientation: [0., 0., 0., 1.],
        shape: &shape,
    });
    c.add_block(
        reg,
        &Block {
            id: DRAIN,
            display_name: "Grindstone Drain",
            entity: DRAIN,
            item_model: "create_enchantment_industry:item/grindstone_drain",
            states: &states,
        },
        Some(place),
    )?;
    crate::drain_processing::register(c, reg)?;
    c.on_tick_with_external_nbt(reg, tick)
}

// Horizontal direction opposite the player's look, as in MechanicalGrindStoneItem.PlaceContext.
fn drain_facing(yaw: f32) -> usize {
    [0, 3, 1, 2][((yaw / 90.0).round() as i32).rem_euclid(4) as usize]
}

pub(crate) fn place(ctx: Placement<'_>) -> Option<u32> {
    let c = CONTENT.get()?;
    if crate::experience_hatch::is_state(ctx.state) {
        return crate::experience_hatch::place(ctx);
    }
    if crate::experience_lantern::is_state(ctx.state) {
        return crate::experience_lantern::place(ctx);
    }
    if crate::printer::is_state(ctx.state) {
        return crate::printer::place(ctx);
    }
    if crate::blaze_fuel::is_state(ctx.state) {
        return crate::blaze_fuel::place(ctx);
    }
    if axis(ctx.state).is_some_and(|kind| kind >= 3) {
        return c.state(&format!("{DRAIN}[{}]", FACINGS[drain_facing(ctx.yaw)]));
    }
    let a = match ctx.face {
        0 | 1 => 1,
        2 | 3 => 2,
        4 | 5 => 0,
        _ => return None,
    };
    c.state(&format!("{ID}[{}]", AXES[a]))
}

fn retrieval_damage(rpm: f32, creative: bool) -> Option<f32> {
    (!creative && rpm.is_finite() && rpm.abs() >= 32.).then_some(rpm.abs() / 32.)
}

pub fn use_block(ctx: &mut UseBlock<'_>) -> BlockUseResult {
    if !axis(ctx.state).is_some_and(|kind| kind < 3) {
        return BlockUseResult::Pass;
    }
    let Some(player) = ctx.player else {
        return BlockUseResult::Pass;
    };
    let Some(node) = KINETICS.get().and_then(|k| k.read(ctx.world, ctx.position)) else {
        return BlockUseResult::Pass;
    };
    if ctx.stack.count() != 0 {
        if ctx.sneaking || !node.rpm.is_finite() || node.rpm.abs() < 30. {
            return BlockUseResult::Pass;
        }
        return match crate::hand_polishing::polish(ctx) {
            BlockUseResult::Pass => crate::disenchant::hand(ctx),
            result => result,
        };
    }
    let below = Pos {
        y: ctx.position.y - 1,
        ..ctx.position
    };
    if !crate::drain_processing::retrieve(ctx, below) {
        return BlockUseResult::Pass;
    }
    if let Some(damage) = retrieval_damage(node.rpm, ctx.creative) {
        player.hurt("create_enchantment_industry:grind", damage);
    }
    BlockUseResult::Success
}

pub fn use_on_block(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.item != ID || ctx.stack.count() == 0 {
        return UseResult::Pass;
    }
    let Some(c) = CONTENT.get() else {
        return UseResult::Pass;
    };
    let mut current = [content::UNLOADED_STATE];
    if !ctx.world.read(&[ctx.position], &mut current)
        || c.block_item(current[0]).as_deref() != Some("create:item_drain")
    {
        return UseResult::Pass;
    }
    let Some(player) = ctx.player.filter(|p| p.may_build()) else {
        return UseResult::Fail;
    };
    let Some(view) = player.view() else {
        return UseResult::Fail;
    };
    let Some(state) = c.state(&format!("{DRAIN}[{}]", FACINGS[drain_facing(view.yaw)])) else {
        return UseResult::Fail;
    };
    if ctx.world.write(&[BlockUpdate {
        position: ctx.position,
        state,
        flags: content::UPDATE_ALL,
    }]) != 1
    {
        return UseResult::Fail;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    crate::advancements::placed(ctx.world, player, ctx.position, state);
    UseResult::Success
}

struct Loaded {
    axis: usize,
    incarnation: u64,
    registered: bool,
    restore: bool,
}
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Loaded>>>> =
    LazyLock::new(Mutex::default);

fn tick(world: World<'_>, ticks: u64, events: &[ContentEvent]) {
    crate::blaze_fuel::tick(world, ticks, events);
    crate::experience_lantern::tick(world, events);
    crate::hatch_controls::tick(world, events);
    crate::drain_processing::flush_drops(world);
    crate::printer::flush_criteria(world);
    crate::printer_visuals::tick(world, events);
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for e in events {
        if !matches!(
            e.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = e.position;
        if !loaded.contains_key(&pos) && axis(e.state).is_none() {
            continue;
        }
        if e.reason == content::UNLOADED {
            if loaded.remove(&pos).is_some() {
                kinetics.unload(world, pos);
            }
            continue;
        }
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| axis(s.state).map(|a| (s, a)));
        if let Some((s, a)) = current {
            if loaded
                .get(&pos)
                .is_some_and(|l| l.axis == a && l.incarnation == s.incarnation)
            {
                continue;
            }
            if loaded.remove(&pos).is_some() {
                kinetics.remove(world, pos);
            }
            loaded.insert(
                pos,
                Loaded {
                    axis: a,
                    incarnation: s.incarnation,
                    registered: false,
                    restore: e.reason == content::LOADED,
                },
            );
        } else if loaded.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
    }
    loaded.retain(|&pos, l| {
        let Some(snapshot) = world
            .entity_snapshot(pos)
            .filter(|s| s.incarnation == l.incarnation && axis(s.state) == Some(l.axis))
        else {
            kinetics.remove(world, pos);
            return false;
        };
        if !l.registered {
            l.registered = kinetics.register(world, pos, drive(l.axis), l.restore);
        }
        if l.registered && l.axis >= 3 {
            let above = Pos {
                y: pos.y + 1,
                ..pos
            };
            let mut state = [content::UNLOADED_STATE];
            if world.read(&[above], &mut state)
                && axis(state[0]) == Some(usize::from(drive(l.axis).axis))
                && let (Some(drain), Some(wheel)) =
                    (kinetics.read(world, pos), kinetics.read(world, above))
            {
                let speed = crate::drain_processing::relative_speed(drain.rpm, wheel.rpm);
                crate::drain_processing::tick(world, pos, &snapshot, speed);
            }
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn retrieval_damage_threshold() {
        assert_eq!(retrieval_damage(31.9, false), None);
        assert_eq!(retrieval_damage(-32., false), Some(1.));
        assert_eq!(retrieval_damage(64., false), Some(2.));
        assert_eq!(retrieval_damage(64., true), None);
    }
    #[test]
    fn released_shaft_geometry() {
        for a in 0..3 {
            assert_eq!(drive(a).axis, a as u8);
            assert_eq!(drive(a).shaft_faces, [48, 3, 12][a]);
            assert_eq!(drive(a).impact, 4.);
        }
        for (kind, axis, face) in [(3, 2, 2), (4, 2, 3), (5, 0, 4), (6, 0, 5)] {
            assert_eq!(drive(kind).axis, axis);
            assert_eq!(drive(kind).shaft_faces, 1 << face);
            assert_eq!(drive(kind).impact, 4.);
        }
    }
    #[test]
    fn drain_facing_is_opposite_player() {
        assert_eq!([0., 90., 180., -90.].map(drain_facing), [0, 3, 1, 2]);
    }
}
