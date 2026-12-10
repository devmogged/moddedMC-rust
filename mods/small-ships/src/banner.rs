//! Banner fitting and stock fitting displays for Small Ships.
use crate::{Interfaces, ship::Ship};
use fastnbt::Value;
use moddedmc_api::{
    abi::{ItemDisplay, SOUND_NEUTRAL},
    content::World,
    entities::Entity,
    interaction::{UseMob, UseResult},
    stacks::Displays,
};
use std::collections::HashMap;

pub(crate) type Banner = HashMap<String, Value>;

fn is_banner(item: &str) -> bool {
    item.strip_prefix("minecraft:")
        .and_then(|item| item.strip_suffix("_banner"))
        .is_some_and(|color| crate::ship::SAIL_COLORS.contains(&color))
}

// Bannerable.java:37-45 fits a banner and returns the previous one as a
// single item. Preserve all stack components, including custom patterns.
pub(crate) fn single_banner(mut stack: Banner) -> Option<Banner> {
    if !matches!(stack.get("id"), Some(Value::String(id)) if is_banner(id))
        || !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
    {
        return None;
    }
    stack.insert("count".into(), Value::Int(1));
    Some(stack)
}

fn valid_banner(stack: &Banner) -> bool {
    matches!(stack.get("id"), Some(Value::String(id)) if is_banner(id))
        && stack.get("count") == Some(&Value::Int(1))
}

pub(crate) fn valid_bytes(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Banner>(bytes).is_ok_and(|stack| valid_banner(&stack))
}

// Ship.java:1225-1238 and Bannerable.java:37-48 allow fitting on wrecks.
fn fit_saved_banner(ship: &mut Ship, fitted: Banner) -> Result<(), UseResult> {
    if !ship.valid() || ship.removal.is_some() {
        return Err(UseResult::Pass);
    }
    if ship.banner_return.is_some() {
        return Err(UseResult::Fail);
    }
    let fitted = fastnbt::to_bytes(&fitted).map_err(|_| UseResult::Fail)?;
    ship.banner_return = ship.staff_banner.replace(fitted);
    Ok(())
}

// Called under SHIP_ACTION_LOCK after the lead and dye interactions.
pub(crate) fn fit(api: &Interfaces, ctx: &UseMob<'_>, actor: Entity<'_>) -> UseResult {
    if ctx
        .player
        .is_none_or(|player| api.mobs.game_mode(player) == Some(3))
    {
        return UseResult::Pass;
    }
    let Some(before_hand) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(mut held) = fastnbt::from_bytes::<Banner>(&before_hand) else {
        return UseResult::Pass;
    };
    let Some(fitted) = single_banner(held.clone()) else {
        return UseResult::Pass;
    };
    let count = ctx.stack.count();
    let Ok(count) = i32::try_from(count) else {
        return UseResult::Fail;
    };
    if count == 0 || held.get("count") != Some(&Value::Int(count)) {
        return UseResult::Fail;
    }
    let Some(before_ship) = api.actors.data(actor) else {
        return UseResult::Pass;
    };
    let Ok(mut ship) = serde_json::from_slice::<Ship>(&before_ship) else {
        return UseResult::Fail;
    };
    if let Err(result) = fit_saved_banner(&mut ship, fitted) {
        return result;
    }
    let Ok(after_ship) = serde_json::to_vec(&ship) else {
        return UseResult::Fail;
    };
    let saved = if ctx.creative {
        api.actors.set_data(actor, &after_ship)
    } else {
        let after_hand = if count == 1 {
            Vec::new()
        } else {
            held.insert("count".into(), Value::Int(count - 1));
            let Ok(bytes) = fastnbt::to_bytes(&held) else {
                return UseResult::Fail;
            };
            bytes
        };
        crate::compare_actor_hand(ctx, &before_hand, &after_hand, &before_ship, &after_ship)
    };
    if !saved {
        return UseResult::Fail;
    }
    if let Some(view) = actor.view() {
        let [x, y, z] = view.position;
        api.effects.play_sound(
            ctx.world,
            [x, y + 4., z],
            "minecraft:block.wool.hit",
            SOUND_NEUTRAL,
            15.,
            1.,
        );
    }
    UseResult::Success
}

// A rejected transfer leaves the old banner pending on the hull.
pub(crate) fn return_previous(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
) {
    if ship.banner_return.is_none() {
        return;
    }
    let Some(expected) = api.actors.data(actor) else {
        return;
    };
    let Ok(mut replacement) = serde_json::from_slice::<Ship>(&expected) else {
        return;
    };
    if !replacement.valid() || replacement.banner_return != ship.banner_return {
        return;
    }
    let Some(stack) = replacement.banner_return.take() else {
        return;
    };
    let Ok(bytes) = serde_json::to_vec(&replacement) else {
        return;
    };
    if crate::dockyard::archive_banner_return(world, actor, &expected, &bytes, stack) == Some(true)
    {
        ship.banner_return = None;
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Cloth {
    Staff { wind: u8, rain: bool },
    Sail(u8),
}

#[derive(Clone, Copy, PartialEq)]
struct ClothFrame {
    cloth: Cloth,
    model: Option<(&'static str, f32)>,
}

fn display_stack(bytes: &[u8], frame: ClothFrame) -> Option<Vec<u8>> {
    let mut stack: Banner = fastnbt::from_bytes(bytes).ok()?;
    let Value::Compound(components) = stack
        .entry("components".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let Value::Compound(custom) = components
        .entry("minecraft:custom_data".into())
        .or_insert_with(|| Value::Compound(HashMap::new()))
    else {
        return None;
    };
    let mut fields = match frame.cloth {
        Cloth::Staff { wind, rain } => HashMap::from([
            ("wind".into(), Value::Int(i32::from(wind))),
            ("rain".into(), Value::Byte(i8::from(rain))),
        ]),
        Cloth::Sail(stage) => HashMap::from([("stage".into(), Value::Int(i32::from(stage)))]),
    };
    if let Some((hull, yaw)) = frame.model {
        let part = match frame.cloth {
            Cloth::Staff { .. } => "mast",
            Cloth::Sail(_) => "sail",
        };
        fields.insert(
            "model".into(),
            Value::String(format!("smallships:{hull}_{part}")),
        );
        fields.insert("wind_yaw".into(), Value::Float(yaw));
    }
    custom.insert("moddedmc:patterned_cloth".into(), Value::Compound(fields));
    fastnbt::to_bytes(&stack).ok()
}

#[derive(Default)]
pub(crate) struct LiveBanner {
    id: Option<i32>,
    stack: Option<Vec<u8>>,
    frame: Option<ItemDisplay>,
    cloth: Option<ClothFrame>,
}

impl LiveBanner {
    pub(crate) fn remove(&mut self, displays: Displays, world: World<'_>) {
        if let Some(id) = self.id.take() {
            displays.remove(world, id);
        }
        self.stack = None;
        self.frame = None;
        self.cloth = None;
    }

    pub(crate) fn draw(
        &mut self,
        displays: Displays,
        world: World<'_>,
        ship: &Ship,
        position: [f64; 3],
        release: bool,
    ) {
        let Some(stack) = ship.staff_banner.as_ref() else {
            self.remove(displays, world);
            return;
        };
        let enabled = crate::config::get().wind_enable;
        let wind = if enabled {
            crate::wind::current(world)
        } else {
            crate::wind::Wind::CALM
        };
        let local_yaw = if enabled {
            (f64::from(ship.yaw) - wind.direction - 180.).rem_euclid(360.) as f32
        } else {
            0.
        };
        let cloth = Cloth::Staff {
            wind: (wind.strength.clamp(0., 1.) * 20.).round() as u8,
            rain: world.weather_state().is_some_and(|weather| weather.raining),
        };
        self.show_fitting(
            displays,
            world,
            Some(stack),
            if release {
                fitting_frame(ship, position, [0.; 3], 0., 1.)
            } else {
                fitting_frame(ship, position, [0., 3.5, 0.], local_yaw, 1.)
            },
            Some(ClothFrame {
                cloth,
                model: release.then_some((crate::ship::TYPES[ship.kind], -local_yaw)),
            }),
        );
    }

    pub(crate) fn draw_sail(
        &mut self,
        displays: Displays,
        world: World<'_>,
        ship: &Ship,
        position: [f64; 3],
        release: bool,
    ) {
        let visible = ship.sail != 0
            && crate::damage::sail_condition(ship) != crate::damage::SailCondition::Destroyed;
        let stage = f32::from(ship.sail);
        let frame = if release {
            fitting_frame(ship, position, [0.; 3], 0., 1.)
        } else {
            fitting_frame(
                ship,
                position,
                [0., 1.35 + stage * 0.225, -0.17],
                0.,
                0.28 + stage * 0.12,
            )
        };
        self.show_fitting(
            displays,
            world,
            ship.sail_banner.as_deref().filter(|_| visible),
            frame,
            Some(ClothFrame {
                cloth: Cloth::Sail(ship.sail),
                model: release.then_some((crate::ship::TYPES[ship.kind], 0.)),
            }),
        );
    }

    pub(crate) fn show(
        &mut self,
        displays: Displays,
        world: World<'_>,
        stack: Option<&[u8]>,
        frame: ItemDisplay,
    ) {
        self.show_fitting(displays, world, stack, frame, None);
    }

    fn show_fitting(
        &mut self,
        displays: Displays,
        world: World<'_>,
        stack: Option<&[u8]>,
        frame: ItemDisplay,
        cloth: Option<ClothFrame>,
    ) {
        let Some(stack) = stack else {
            self.remove(displays, world);
            return;
        };
        let changed = self.stack.as_deref() != Some(stack) || self.cloth != cloth;
        let mut wire = cloth
            .filter(|_| changed)
            .and_then(|cloth| display_stack(stack, cloth));
        if let Some(id) = self.id {
            let updated = self.frame == Some(frame) || displays.update(world, id, &frame);
            let item = !changed || displays.set_item(world, id, wire.as_deref().unwrap_or(stack));
            if updated && item {
                self.frame = Some(frame);
                if changed {
                    self.stack = Some(stack.to_vec());
                    self.cloth = cloth;
                }
                return;
            }
            self.remove(displays, world);
        }
        if !changed {
            wire = cloth.and_then(|cloth| display_stack(stack, cloth));
        }
        self.id = displays.spawn_item(world, wire.as_deref().unwrap_or(stack), &frame);
        if self.id.is_some() {
            self.stack = Some(stack.to_vec());
            self.frame = Some(frame);
            self.cloth = cloth;
        }
    }
}

/// Attach a stock item display to the same heading and sinking pose as the hull.
pub(crate) fn fitting_frame(
    ship: &Ship,
    position: [f64; 3],
    offset: [f32; 3],
    local_yaw: f32,
    scale: f32,
) -> ItemDisplay {
    let rotation = crate::visuals::rig_rotation(ship.yaw, ship.wreck);
    let offset = crate::display_translation(rotation, offset);
    let [x, y, z, w] = rotation;
    let (sin, cos) = (local_yaw.to_radians() / 2.).sin_cos();
    ItemDisplay {
        position: std::array::from_fn(|axis| position[axis] + f64::from(offset[axis])),
        rotation: [
            x * cos - z * sin,
            y * cos + w * sin,
            z * cos + x * sin,
            w * cos - y * sin,
        ],
        scale,
        context: 0,
        interpolation: 2,
    }
}
