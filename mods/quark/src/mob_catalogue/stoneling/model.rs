//! StonelingModel and StonelingItemLayer. Only the mob owns the real item.
use std::{
    collections::BTreeMap,
    f32::consts::{FRAC_1_SQRT_2, PI},
    sync::{Mutex, MutexGuard, PoisonError},
};

use moddedmc_api::{
    abi::ItemDisplay, content::World, effects::SOUND_NEUTRAL, entities::Entity, mobs::MobPart,
};

use super::{CONFIG, HOST, Host, State, goals};

struct Visual {
    dimension: &'static str,
    last: [f64; 2],
    speed: f32,
    swing: f32,
    ambient: i32,
    held: Option<Held>,
    player_made: bool,
}

struct Held {
    display: Option<i32>,
    block: bool,
    angle: f32,
}

static VISUALS: Mutex<BTreeMap<i32, Visual>> = Mutex::new(BTreeMap::new());

fn visuals() -> MutexGuard<'static, BTreeMap<i32, Visual>> {
    VISUALS.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Held {
    fn pose(&self, [x, y, z]: [f64; 3], yaw: f32) -> ItemDisplay {
        // Convert from the renderer's inverted X/Y axes and model-space origin.
        let rotation = if self.block {
            let (s, c) = (-yaw.to_radians() * 0.5).sin_cos();
            [0., s, 0., c]
        } else {
            let (s, c) = ((180. - yaw - self.angle).to_radians() * 0.5).sin_cos();
            [-c, s, s, c].map(|v| v * FRAC_1_SQRT_2)
        };
        ItemDisplay {
            position: [x, y + 1.501 - 0.515, z],
            rotation,
            scale: 0.8,
            context: 8,
            interpolation: 1,
        }
    }
}

pub(super) fn refresh(host: &Host, world: World<'_>, mob: Entity<'_>, state: &State) {
    let (Some(config), Some(view), Some(dimension)) =
        (CONFIG.get(), mob.view(), world.dimension_id())
    else {
        return;
    };
    let [x, _, z] = view.position;
    let mut visual = visuals().remove(&mob.id()).unwrap_or(Visual {
        dimension,
        last: [x, z],
        speed: 0.,
        swing: 0.,
        ambient: 0,
        held: None,
        player_made: state.player_made,
    });
    visual.player_made = state.player_made;
    let old = visual.held.take().and_then(|item| item.display);
    if state.carrying_item.is_some() {
        let stack = state.stack();
        let mut held = Held {
            block: host.stacks.info(&stack).is_some_and(|info| info.block),
            display: old.filter(|id| config.displays.set_item(world, *id, &stack)),
            angle: state.item_angle,
        };
        if held.display.is_none() {
            held.display =
                config
                    .displays
                    .spawn_item(world, &stack, &held.pose(view.position, view.yaw));
        }
        visual.held = Some(held);
    } else if let Some(id) = old {
        config.displays.remove(world, id);
    }
    visuals().insert(mob.id(), visual);
}

pub(super) fn player_made(host: &Host, mob: Entity<'_>) -> bool {
    if let Some(visual) = visuals().get(&mob.id()) {
        return visual.player_made;
    }
    host.mobs
        .state(mob)
        .as_deref()
        .and_then(State::read)
        .is_some_and(|state| state.player_made)
}

pub(super) fn animate(host: &Host, world: World<'_>, mob: Entity<'_>) {
    let (Some(config), Some(view)) = (CONFIG.get(), mob.view()) else {
        return;
    };
    let Some(mut visual) = visuals().remove(&mob.id()) else {
        if let Some(state) = host.mobs.state(mob).as_deref().and_then(State::read) {
            state.show(host, world, mob);
        }
        return;
    };
    let [x, _, z] = view.position;
    let distance = (x - visual.last[0]).hypot(z - visual.last[1]) as f32;
    visual.last = [x, z];
    visual.speed += ((distance * 4.).min(1.) - visual.speed) * 0.4;
    visual.swing = (visual.swing + visual.speed * 0.6662) % (2. * PI);
    let step = visual.swing.cos() * visual.speed;
    let up = visual.held.is_some() || !host.mobs.passengers(mob).is_empty();
    let part = |name, rotation| {
        let mut part = MobPart::new(name);
        part.rotation[0] = rotation;
        part
    };
    let arms = if up { PI } else { 0. };
    host.parts.set_parts(
        world,
        mob,
        &[
            part("arm_left", arms),
            part("arm_right", arms),
            part("leg_left", -step),
            part("leg_right", step),
        ],
    );
    if let Some(held) = &mut visual.held {
        let pose = held.pose(view.position, view.yaw);
        if !held
            .display
            .is_some_and(|id| config.displays.update(world, id, &pose))
        {
            held.display = host
                .mobs
                .state(mob)
                .as_deref()
                .and_then(State::read)
                .and_then(|state| config.displays.spawn_item(world, &state.stack(), &pose));
        }
    }
    if world
        .random_int(1000)
        .is_some_and(|roll| roll < visual.ambient)
    {
        visual.ambient = -1200;
        if mob.display_name().is_some_and(|name| {
            name.eq_ignore_ascii_case("michael stevens") || name.eq_ignore_ascii_case("vsauce")
        }) {
            host.effects.play_sound(
                world,
                view.position,
                "quark:entity.stoneling.michael",
                SOUND_NEUTRAL,
                1.,
                1.,
            );
        }
    } else {
        visual.ambient += 1;
    }
    visuals().insert(mob.id(), visual);
}

pub(super) fn remove(world: World<'_>, id: i32) {
    let display = visuals().remove(&id).and_then(|v| v.held?.display);
    if let (Some(config), Some(id)) = (CONFIG.get(), display) {
        config.displays.remove(world, id);
    }
    goals::forget(id);
}

pub(super) fn clean_up(world: World<'_>) {
    let (Some(host), Some(dimension)) = (HOST.get(), world.dimension_id()) else {
        return;
    };
    let ids: Vec<_> = visuals()
        .iter()
        .filter_map(|(&id, v)| (v.dimension == dimension).then_some(id))
        .collect();
    for id in ids {
        if host.entities.with_entity(world, id, |_| ()).is_none() {
            remove(world, id);
        }
    }
}
