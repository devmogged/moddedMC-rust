//! Physical 2.0.2 Waste Drum throw, followed by its temporary acid source.
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    abi::{BlockUpdate, ENTITY_ALIVE, ENTITY_NON_LIVING, EntityChange, SET_MOTION, UPDATE_ALL},
    content::{World, WorldExtension},
    entities::{self, EntitiesExtension, Entity},
    native_entity::{Event, Phase},
    projectile_world::{self, NamedProjectiles, ProjectileFactory, Summon},
    stacks::{self, Displays, ItemDisplay},
};
use serde::{Deserialize, Serialize};

use super::barrel;

pub(crate) const ID: &str = "alexscaves:thrown_waste_drum";
const ACID_ID: &str = "alexscaves:acid";

struct Native {
    actors: NamedProjectiles,
    displays: Displays,
    drum: Vec<u8>,
    dry_air: [u32; 3],
    acid_source: OnceLock<u32>,
    visible: Mutex<HashMap<[u8; 16], i32>>,
}

static NATIVE: OnceLock<Native> = OnceLock::new();

pub(super) fn available() -> bool {
    NATIVE.get().is_some()
}

pub(crate) fn configure(
    reg: &mut Registry<'_>,
    width: f32,
    height: f32,
) -> Result<bool, RegistrationError> {
    let Some(content) = crate::CONTENT.get() else {
        return Ok(false);
    };
    if [
        WorldExtension::ReplaceForEntity,
        WorldExtension::CompareTransition,
        WorldExtension::FluidId,
    ]
    .into_iter()
    .any(|extension| content.require_extension(extension).is_err())
        || !entities::require()
            .is_ok_and(|api| api.require_extension(EntitiesExtension::Movement).is_ok())
    {
        return Ok(false);
    }
    let (Ok(actors), Ok(displays)) = (
        projectile_world::require_named(),
        stacks::require_displays(),
    ) else {
        return Ok(false);
    };
    let resolve = |id| {
        content
            .state(id)
            .ok_or(RegistrationError::InvalidDefinition)
    };
    let native = Native {
        actors,
        displays,
        drum: barrel::stack().ok_or(RegistrationError::InvalidDefinition)?,
        dry_air: [
            resolve("minecraft:air")?,
            resolve("minecraft:cave_air")?,
            resolve("minecraft:void_air")?,
        ],
        // This mod's fluid is committed after its register callback.
        acid_source: OnceLock::new(),
        visible: Mutex::default(),
    };
    projectile_world::require_named_actors()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_physical::<Factory>(reg, ID, width, height)?;
    NATIVE
        .set(native)
        .map_err(|_| RegistrationError::DuplicateId)?;
    Ok(true)
}

struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Drum::new([0.; 3]).save()
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        (kind == ID).then_some(())?;
        Drum::new(summon.motion()).save()
    }
}

#[derive(Serialize, Deserialize)]
struct Drum {
    actor: String,
    motion: [f64; 3],
    grounded: u8,
    ticks: u16,
    // Only record the source actually installed by this actor. Existing
    // acid, protected states and intervening replacement are not owned.
    source: Option<[i32; 3]>,
}

impl Drum {
    fn new(motion: [f64; 3]) -> Self {
        Self {
            actor: ID.into(),
            motion,
            grounded: 0,
            ticks: 0,
            source: None,
        }
    }

    fn save(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(self).ok()
    }
}

pub(super) fn throw_at(world: World<'_>, mob: Entity<'_>, target: Entity<'_>) {
    let (Some(native), Some(actor), Some(body), Some(prey)) =
        (NATIVE.get(), mob.view(), mob.body(), target.view())
    else {
        return;
    };
    let (sx, cx) = f64::from(-actor.pitch).to_radians().sin_cos();
    let (sy, cy) = f64::from(-actor.head_yaw).to_radians().sin_cos();
    let [mut x, original_y, mut z] = [f64::from(0.65f32), f64::from(-0.3f32), f64::from(0.9f32)];
    let mut y = original_y * cx + z * sx;
    z = z * cx - original_y * sx;
    (x, z) = (x * cy + z * sy, z * cy - x * sy);
    y += (body.max[1] - body.min[1]) * 0.5;
    let origin = [
        actor.position[0] + x,
        actor.position[1] + y,
        actor.position[2] + z,
    ];
    let dx = prey.position[0] - origin[0];
    let dz = prey.position[2] - origin[2];
    let distance = prey
        .position
        .into_iter()
        .zip(actor.position)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        .sqrt();
    let force = distance * f64::from(0.2f32);
    let direction = [dx * f64::from(0.35f32), 0.4, dz * f64::from(0.35f32)];
    let length = direction
        .into_iter()
        .map(|part| part * part)
        .sum::<f64>()
        .sqrt();
    let motion = direction.map(|part| part / length * force);
    let (Some(uuid), Some(data)) = (
        crate::abyssal_waves::new_uuid(world),
        Drum::new(motion).save(),
    ) else {
        return;
    };
    if barrel::spend(mob) && !native.actors.spawn(world, ID, uuid, origin, &data) {
        // This throw never existed. Keep the same physical barrel available.
        barrel::restore(mob);
    }
}

fn collision(event: &Event<'_>, drum: &mut Drum) {
    if drum.motion.into_iter().map(|v| v * v).sum::<f64>() <= f64::from(0.03f32) {
        return;
    }
    let actor = event.actor.entity;
    let (Some(body), Ok(entities)) = (actor.body(), entities::require()) else {
        return;
    };
    let mut bumped = false;
    for id in entities.entities_matching(
        event.world,
        body.min,
        body.max,
        actor.id(),
        ENTITY_NON_LIVING,
    ) {
        entities.with_entity(event.world, id, |target| {
            if target.flags() & ENTITY_ALIVE != 0
                && crate::mob_catalog::logical_entity_id(target) != super::ID
            {
                bumped = true;
                // The source uses ambient acid, not a player-attributed hit.
                target.hurt(crate::release_damage_keys::ACID, 2.);
            }
        });
    }
    if bumped {
        drum.motion[0] *= 0.2;
        drum.motion[2] *= 0.2;
    }
}

impl Native {
    fn wet_cell(&self, world: World<'_>, start: [f64; 3]) -> Option<(Pos, u32)> {
        let mut pos = Pos::from_coords(start);
        // The release walks upward through all non-air blocks, including
        // fluid blocks. Only an actually dry air cell can be replaced;
        // unknown or unloaded reads never authorize a write.
        for _ in 0..384 {
            let state = world.block_state(pos)?;
            if self.dry_air.contains(&state) {
                match world.fluid_id(pos)?.as_str() {
                    "minecraft:empty" => return Some((pos, state)),
                    ACID_ID | "alexscaves:acid_flowing" => {}
                    _ => return None,
                }
            }
            pos.y = pos.y.checked_add(1)?;
        }
        None
    }

    fn acid_source(&self) -> Option<u32> {
        if let Some(&state) = self.acid_source.get() {
            return Some(state);
        }
        let state = crate::CONTENT.get()?.state(ACID_ID)?;
        let _ = self.acid_source.set(state);
        Some(state)
    }

    fn erase_source(&self, world: World<'_>, drum: &Drum) {
        if let (Some([x, y, z]), Some(acid)) = (drum.source, self.acid_source()) {
            world.compare_transition(
                BlockUpdate {
                    position: Pos { x, y, z },
                    state: self.dry_air[0],
                    flags: UPDATE_ALL,
                },
                acid,
                None,
            );
        }
    }

    fn draw(&self, event: &Event<'_>, drum: &Drum, position: [f64; 3]) {
        let [x, y, z] = position;
        let roll = f32::from(drum.ticks) * 0.26;
        let (sin, cos) = (roll * 0.5).sin_cos();
        let shown = ItemDisplay {
            position: [x, y + 0.49, z],
            rotation: [sin, 0., 0., cos],
            scale: 1.,
            context: 0,
            interpolation: 1,
        };
        let mut shown_ids = self.visible.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(&id) = shown_ids.get(&event.actor.uuid)
            && self.displays.update(event.world, id, &shown)
        {
            return;
        }
        if let Some(id) = self.displays.spawn_item(event.world, &self.drum, &shown) {
            shown_ids.insert(event.actor.uuid, id);
        }
    }

    fn hide(&self, event: &Event<'_>) {
        let id = self
            .visible
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&event.actor.uuid);
        if let Some(id) = id {
            self.displays.remove(event.world, id);
        }
    }

    fn tick(&self, event: &Event<'_>, drum: &mut Drum) -> bool {
        let actor = event.actor.entity;
        let Some(before) = actor.view() else {
            return false;
        };
        if !drum.motion.into_iter().all(f64::is_finite) {
            return false;
        }
        drum.motion[1] -= 0.08;
        let pending = drum.motion;
        actor.move_by(pending);
        let Some(after) = actor.view() else {
            return false;
        };
        drum.motion = pending.map(|speed| speed * 0.9);
        for i in [0, 2] {
            if (after.position[i] - before.position[i] - pending[i]).abs() > 1e-6 {
                drum.motion[i] = 0.;
            }
        }
        let prior_grounded = drum.grounded;
        if after.on_ground {
            drum.grounded = drum.grounded.saturating_add(1);
            drum.motion[0] *= 0.7;
            drum.motion[1] *= -0.7;
            if drum.motion[1].abs() < 0.06 {
                drum.motion[1] = 0.;
            }
            drum.motion[2] *= 0.7;
        }
        actor.change(&EntityChange {
            mask: SET_MOTION,
            ..EntityChange::default()
        });
        collision(event, drum);
        drum.ticks = drum.ticks.saturating_add(1);
        if prior_grounded == 19
            && drum.grounded == 20
            && drum.source.is_none()
            && let Some((pos, expected)) = self.wet_cell(event.world, after.position)
            && let Some(acid) = self.acid_source()
            && event
                .world
                .replace_for_entity(actor, pos, expected, acid, false)
        {
            drum.source = Some([pos.x, pos.y, pos.z]);
        }
        if drum.grounded >= 35 {
            return false;
        }
        self.draw(event, drum, after.position);
        true
    }
}

pub(crate) fn actor_event(event: &Event<'_>) -> bool {
    let (Some(native), Some(mut drum)) = (
        NATIVE.get(),
        event
            .actor
            .data()
            .as_deref()
            .and_then(|data| fastnbt::from_bytes::<Drum>(data).ok()),
    ) else {
        return false;
    };
    if drum.actor != ID {
        return false;
    }
    match event.phase {
        Phase::Tick if native.tick(event, &mut drum) => {
            if let Some(data) = drum.save() {
                event.actor.set_data(&data);
            }
        }
        Phase::Tick => {
            native.erase_source(event.world, &drum);
            drum.source = None;
            if let Some(data) = drum.save() {
                event.actor.set_data(&data);
            }
            native.hide(event);
            event.actor.entity.discard();
        }
        Phase::Removed => {
            native.erase_source(event.world, &drum);
            native.hide(event);
        }
        Phase::Unloaded => native.hide(event),
        _ => {}
    }
    true
}
