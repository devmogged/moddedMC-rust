//! Server-owned equivalent of Create's ChainConveyorRidingHandler.
use super::*;
use moddedmc_api::entities::{
    ENTITY_ALIVE, ENTITY_PLAYER, ENTITY_SNEAKING, EntityChange, EntityView, SET_MOTION,
};

#[derive(Clone, Copy)]
pub(crate) struct Rider {
    from: Pos,
    step: Option<Offset>,
    position: f32,
    reversed: bool,
    catching_up: u8,
    previous_feet: Option<[f64; 3]>,
}

impl Rider {
    pub(super) fn new(from: Pos, step: Option<Offset>, position: f32, reversed: bool) -> Self {
        Self {
            from,
            step,
            position,
            reversed,
            catching_up: 20,
            previous_feet: None,
        }
    }

    fn advance(&mut self, kinetics: &Kinetics, view: EntityView) -> Option<[f64; 3]> {
        let be = kinetics.get(self.from)?;
        let conveyor = be.conveyor.as_ref()?;
        let speed = be.get_speed() / 360.;
        let reverse = speed < 0.;
        if let Some(step) = self.step {
            let other = offset(self.from, step);
            let back = step.map(|v| -v);
            if !conveyor.connected(step) || !kinetics.get(other)?.conveyor.as_ref()?.connected(back)
            {
                return None;
            }
            let geometry = stats(step, self.reversed);
            if self.reversed != reverse {
                self.from = other;
                self.step = Some(back);
                self.position =
                    (geometry.length - self.position).clamp(0., stats(back, reverse).length);
                self.reversed = reverse;
            } else {
                self.position = (self.position + speed.abs()).min(geometry.length);
                if self.position >= geometry.length {
                    self.from = other;
                    self.step = None;
                    self.position = geometry.opposite;
                }
            }
        } else {
            self.reversed = reverse;
            let before = self.position;
            self.position = wrap(before + speed / (std::f32::consts::PI * 1.5) * 360.);
            let (sy, cy) = view.yaw.to_radians().sin_cos();
            let (sp, cp) = view.pitch.to_radians().sin_cos();
            let look = [-sy * cp, -sp, cy * cp];
            let similarity = |step: Offset| {
                let length = length(step);
                step.into_iter()
                    .zip(look)
                    .map(|(x, y)| x as f32 * y / length)
                    .sum::<f32>()
            };
            if let Some(step) = conveyor
                .connections()
                .filter(|&step| {
                    kinetics
                        .get(offset(self.from, step))
                        .and_then(|be| be.conveyor.as_ref())
                        .is_some_and(|c| c.connected(step.map(|v| -v)))
                })
                .max_by(|&a, &b| similarity(a).total_cmp(&similarity(b)))
                && crossed(before, self.position, stats(step, reverse).tangent, reverse)
            {
                self.step = Some(step);
                self.position = 0.;
            }
        }
        if self.step.is_some() {
            Some(package_position(self.from, self.position, self.step, self.reversed).0)
        } else {
            let (x, z) = self.position.to_radians().sin_cos();
            Some([
                f64::from(self.from.x) + 0.5 + f64::from(x),
                f64::from(self.from.y) + 0.25,
                f64::from(self.from.z) + 0.5 + f64::from(z),
            ])
        }
    }
}

pub(super) fn rideable(id: &str) -> bool {
    id == crate::WRENCH
        || crate::TAGS
            .get()
            .is_some_and(|tags| tags.contains("item", "create:chain_rideable", id))
}

pub(super) fn holding_rideable(player: Entity<'_>) -> bool {
    player
        .player_selected_slot()
        .into_iter()
        .chain([40])
        .any(|slot| {
            player
                .player_inventory_item(slot)
                .is_some_and(|id| rideable(&id))
        })
}

pub(super) fn embark(
    kinetics: &mut Kinetics,
    player: Entity<'_>,
    from: Pos,
    step: Option<Offset>,
    position: f32,
    reversed: bool,
) {
    kinetics
        .chain_riders
        .insert(player.id(), Rider::new(from, step, position, reversed));
    play_sound(player, true);
}

fn play_sound(player: Entity<'_>, mounting: bool) {
    if let (Some(effects), Some(view)) = (crate::EFFECTS.get(), player.view()) {
        // The release plays CHAIN_HIT only for the rider, on embark and stop.
        let (volume, pitch) = if mounting { (0.5, 1.) } else { (0.35, 0.75) };
        effects.play_player_sound(
            player,
            view.position,
            "minecraft:block.chain.hit",
            moddedmc_api::effects::SOUND_MASTER,
            volume,
            pitch,
        );
    }
}

pub(super) fn tick(world: World<'_>, kinetics: &mut Kinetics) {
    let Some(entities) = crate::ENTITIES.get() else {
        return;
    };
    let mut riders = std::mem::take(&mut kinetics.chain_riders);
    riders.retain(|id, rider| {
        entities
            .with_entity(world, *id, |player| {
                let keep = tick_rider(kinetics, rider, player);
                if !keep && player.as_player().is_some() {
                    play_sound(player, false);
                }
                keep
            })
            .unwrap_or(false)
    });
    kinetics.chain_riders = riders;
}

fn tick_rider(kinetics: &Kinetics, rider: &mut Rider, player: Entity<'_>) -> bool {
    if player.flags() & (ENTITY_ALIVE | ENTITY_SNEAKING) != ENTITY_ALIVE {
        return false;
    }
    let Some(view) = player.view().filter(|v| v.kind & ENTITY_PLAYER != 0) else {
        return false;
    };
    if !holding_rideable(player) {
        return false;
    }
    let Some(body) = player.body() else {
        return false;
    };
    let Some(target) = rider.advance(kinetics, view) else {
        return false;
    };
    let scale = player
        .attribute_value("minecraft:scale")
        .filter(|s| *s > 0.)
        .unwrap_or(1.);
    let mut hand = view.position;
    hand[1] += body.max[1] - body.min[1] + 0.5 * scale;
    let diff = std::array::from_fn::<_, 3, _>(|i| target[i] - hand[i]);
    // The server's player velocity is the last server-issued impulse,
    // not the client's velocity (which the Java handler damps). Observe
    // actual player displacement instead, so stale impulses cannot
    // keep accelerating a rider after they have reached the chain.
    let motion = rider
        .previous_feet
        .replace(view.position)
        .map_or([0.; 3], |previous| {
            std::array::from_fn(|i| (view.position[i] - previous[i]).clamp(-1., 1.))
        });
    rider.catching_up = rider.catching_up.saturating_sub(1);
    if !diff.iter().all(|d| d.is_finite())
        || (rider.catching_up == 0
            && (diff.iter().map(|d| d * d).sum::<f64>() > 9. || diff[1] < -1.))
    {
        return false;
    }
    player.reset_fall_distance();
    // Like the release's riding refresh packet, reset the floating counters only
    // while the server validates the rider and applies the controlled motion.
    player.change(&EntityChange {
        mask: SET_MOTION,
        motion: std::array::from_fn(|i| motion[i] * 0.75 + diff[i] * 0.25),
        ..Default::default()
    }) && player.reset_player_floating_ticks()
}
