//! EntityHemolymph (Alex's Mobs 1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, EntitiesExtension, Entity, EntityChange},
    mobs,
    native_entity::{Event, Phase},
};
use serde::{Deserialize, Serialize};

const SIZE: f32 = 0.5;
const DAMAGE: f32 = 7.;

pub(super) fn factory_payload(blood: bool) -> Option<Vec<u8>> {
    serde_json::to_vec(&Hemolymph {
        blood,
        ..Default::default()
    })
    .ok()
}

#[derive(Default, Serialize, Deserialize)]
struct Hemolymph {
    hemolymph_owner: [u8; 16],
    left_owner: bool,
    motion: [f64; 3],
    #[serde(default)]
    blood: bool,
}

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    for extension in [
        WorldExtension::CollisionShape,
        WorldExtension::Raycast,
        WorldExtension::FluidId,
    ] {
        content::require()?.require_extension(extension)?;
    }
    entities::require()?.require_extension(EntitiesExtension::Attackable)?;
    effects::require()?.require_particle_options()?;
    Ok(())
}

pub(super) fn spawn(world: World<'_>, owner: [u8; 16], at: [f64; 3], motion: [f64; 3]) -> bool {
    let shot = Hemolymph {
        hemolymph_owner: owner,
        left_owner: false,
        motion,
        blood: false,
    };
    serde_json::to_vec(&shot)
        .is_ok_and(|data| super::gust::spawn_projectile(world, "alexsmobs:hemolymph", at, &data))
}

pub(super) fn spawn_blood(
    world: World<'_>,
    owner: [u8; 16],
    at: [f64; 3],
    motion: [f64; 3],
) -> bool {
    let shot = Hemolymph {
        hemolymph_owner: owner,
        left_owner: false,
        motion,
        blood: true,
    };
    serde_json::to_vec(&shot).is_ok_and(|data| {
        super::gust::spawn_projectile(world, "alexsmobs:mosquito_spit", at, &data)
    })
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}

pub(super) fn drag(motion: [f64; 3]) -> [f64; 3] {
    let mut next = motion.map(|v| v * f64::from(0.99_f32));
    next[1] -= f64::from(0.02_f32);
    next
}

// EntityMosquitoSpit.java:86–89,95–104.
fn blood_drag(motion: [f64; 3]) -> [f64; 3] {
    let mut next = motion.map(|v| v * f64::from(0.99_f32));
    next[1] -= f64::from(0.06_f32);
    next
}

fn feed_mosquito(target: Entity<'_>) {
    const KIND: &str = "alexsmobs:crimson_mosquito";
    if !mobs::require().is_ok_and(|m| m.kind(target) == Some(KIND)) {
        return;
    }
    let mut state = target
        .data(KIND)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .unwrap_or_default();
    let blood = match state.get("BloodLevel") {
        Some(fastnbt::Value::Int(n)) => *n,
        _ => 0,
    };
    state.insert(
        "BloodLevel".into(),
        fastnbt::Value::Int(blood.saturating_add(1)),
    );
    if let Ok(bytes) = fastnbt::to_bytes(&state) {
        target.set_data(KIND, &bytes);
    }
}

#[cfg(test)]
fn bounds(at: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    sized_bounds(at, SIZE)
}

fn sized_bounds(at: [f64; 3], size: f32) -> ([f64; 3], [f64; 3]) {
    let half = f64::from(size) / 2.;
    (
        [at[0] - half, at[1], at[2] - half],
        [at[0] + half, at[1] + f64::from(size), at[2] + half],
    )
}

#[cfg(test)]
fn cells(at: [f64; 3]) -> Vec<Pos> {
    sized_cells(at, SIZE)
}

fn sized_cells(at: [f64; 3], size: f32) -> Vec<Pos> {
    let (min, max) = sized_bounds(at, size);
    box_cells(min, max)
}

fn box_cells(min: [f64; 3], max: [f64; 3]) -> Vec<Pos> {
    let min = min.map(|v| v.floor() as i32);
    let max = max.map(|v| (v - 1e-7).floor() as i32);
    let mut cells = Vec::new();
    for x in min[0]..=max[0] {
        for y in min[1]..=max[1] {
            for z in min[2]..=max[2] {
                cells.push(Pos { x, y, z });
            }
        }
    }
    cells
}

fn wall_cells(at: [f64; 3], size: f32) -> Vec<Pos> {
    // The base Entity.isInWall uses an eye-height slice, not the entire body.
    let half = f64::from(size) * 0.4;
    let eye = at[1] + f64::from(size) * 0.85;
    box_cells(
        [at[0] - half, eye, at[2] - half],
        [at[0] + half, eye + 1e-6, at[2] + half],
    )
}

pub(super) fn mob_projectile_can_continue(
    world: World<'_>,
    at: [f64; 3],
    size: f32,
    remove_in_water: bool,
) -> bool {
    let (min, max) = sized_bounds(at, size);
    let Some(volume) = moddedmc_api::fluid_world::require_contact()
        .ok()
        .and_then(|fluids| fluids.volume(world, "minecraft:water", min, max))
    else {
        return false;
    };
    if volume > 0.0 {
        return !remove_in_water;
    }
    // Native actors disable physics, so their in_wall() always returns false.
    // Approximate the host's suffocation predicate with solid full-cube shapes.
    !wall_cells(at, size).into_iter().any(|p| {
        world.block_solid(p) == Some(true)
            && world.collision_shape(p).is_some_and(|shape| {
                shape
                    .iter()
                    .any(|b| b.min.iter().all(|v| *v <= 0.) && b.max.iter().all(|v| *v >= 1.))
            })
    })
}

fn air(id: &str) -> bool {
    matches!(
        id,
        "minecraft:air" | "minecraft:cave_air" | "minecraft:void_air"
    )
}

pub(super) fn can_continue(world: World<'_>, at: [f64; 3]) -> bool {
    can_continue_sized(world, at, SIZE)
}

pub(super) fn can_continue_sized(world: World<'_>, at: [f64; 3], size: f32) -> bool {
    let Ok(content) = content::require() else {
        return false;
    };
    let (min, max) = sized_bounds(at, size);
    if moddedmc_api::fluid_world::require_contact()
        .ok()
        .and_then(|fluids| fluids.volume(world, "minecraft:water", min, max))
        != Some(0.0)
    {
        return false;
    }
    let cells = sized_cells(at, size);
    let mut states = vec![0; cells.len()];
    if !world.read(&cells, &mut states) {
        return false;
    }
    let mut has_air = false;
    for state in states {
        let Some(name) = content.describe_state(state) else {
            return false;
        };
        has_air |= air(name.split('[').next().unwrap_or(&name));
    }
    has_air
}

pub(super) fn root_vehicle(world: World<'_>, mut id: i32) -> i32 {
    let Ok(es) = entities::require() else {
        return id;
    };
    while let Some(parent) = es.with_entity(world, id, |e| e.vehicle()).flatten() {
        if parent == id {
            break;
        }
        id = parent;
    }
    id
}

fn pickable(m: mobs::Mobs, entity: Entity<'_>) -> bool {
    if entity.flags() & entities::ENTITY_ALIVE == 0 || m.game_mode(entity) == Some(3) {
        return false;
    }
    // shortcut: the host exposes attackability for living entities, but not
    // a general pickability predicate. Include the known pickable vanilla
    // nonliving entities; native interaction actors are deliberately excluded.
    let kind = entity.registry_id();
    entity.is_attackable() == Some(true)
        || kind.ends_with("_boat")
        || kind.ends_with("_raft")
        || kind.ends_with("minecart")
        || matches!(
            kind,
            "minecraft:end_crystal"
                | "minecraft:item_frame"
                | "minecraft:glow_item_frame"
                | "minecraft:painting"
                | "minecraft:leash_knot"
                | "minecraft:shulker_bullet"
                | "minecraft:fireball"
        )
}

pub(super) fn impact(
    world: World<'_>,
    actor: Entity<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    left_owner: &mut bool,
    owner: Option<i32>,
) -> Option<(Option<i32>, bool)> {
    impact_sized(world, actor, at, motion, left_owner, owner, SIZE)
}

pub(super) fn impact_sized(
    world: World<'_>,
    actor: Entity<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    left_owner: &mut bool,
    owner: Option<i32>,
    size: f32,
) -> Option<(Option<i32>, bool)> {
    impact_filtered(
        world,
        actor,
        at,
        motion,
        left_owner,
        owner,
        Some(size),
        |_| true,
    )
}

/// `size` = None uses the actor's own body as the hit box.
#[allow(clippy::too_many_arguments)]
pub(super) fn impact_filtered(
    world: World<'_>,
    actor: Entity<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    left_owner: &mut bool,
    owner: Option<i32>,
    size: Option<f32>,
    eligible: impl Fn(Entity<'_>) -> bool,
) -> Option<(Option<i32>, bool)> {
    impact_contact(world, actor, at, motion, left_owner, owner, size, eligible)
        .map(|(target, block, _)| (target, block))
}

/// Also return the fraction along the step at the first eligible contact.
#[allow(clippy::too_many_arguments)]
pub(super) fn impact_contact(
    world: World<'_>,
    actor: Entity<'_>,
    at: [f64; 3],
    motion: [f64; 3],
    left_owner: &mut bool,
    owner: Option<i32>,
    size: Option<f32>,
    eligible: impl Fn(Entity<'_>) -> bool,
) -> Option<(Option<i32>, bool, f64)> {
    let (Ok(es), Ok(m)) = (entities::require(), mobs::require()) else {
        return None;
    };
    let (block, _) = world.raycast(at, add(at, motion), Some(actor.id()))?;
    let cutoff = block.map_or(1., |p| {
        let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        world
            .collision_shape(p)
            .into_iter()
            .flatten()
            .filter_map(|b| super::gust::entry(at, motion, add(base, b.min), add(base, b.max)))
            .min_by(f64::total_cmp)
            .unwrap_or(1.)
    });
    let (min, max) = match size {
        Some(size) => sized_bounds(at, size),
        None => actor
            .body()
            .map_or_else(|| sized_bounds(at, SIZE), |b| (b.min, b.max)),
    };
    let min = std::array::from_fn(|i| min[i] + motion[i].min(0.) - 1.);
    let max = std::array::from_fn(|i| max[i] + motion[i].max(0.) + 1.);
    let root = owner.map(|id| root_vehicle(world, id));
    let candidates: Vec<_> = es
        .entities_matching(
            world,
            min,
            max,
            actor.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if !pickable(m, e) {
                    return None;
                }
                Some((
                    id,
                    root.is_some_and(|r| root_vehicle(world, id) == r),
                    e.body()?,
                    eligible(e),
                ))
            })
            .flatten()
        })
        .collect();
    if !*left_owner {
        *left_owner = !candidates
            .iter()
            .any(|(_, same_vehicle, _, _)| *same_vehicle);
    }
    let target = candidates
        .into_iter()
        .filter(|(_, same_vehicle, _, eligible)| *eligible && (*left_owner || !same_vehicle))
        .filter_map(|(id, _, b, _)| {
            let t = super::gust::entry(at, motion, b.min.map(|v| v - 0.3), b.max.map(|v| v + 0.3))?;
            (t <= cutoff).then_some((id, t))
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    Some(if let Some((id, fraction)) = target {
        (Some(id), false, fraction)
    } else {
        (None, block.is_some(), cutoff)
    })
}

fn particles(world: World<'_>, at: [f64; 3]) {
    let Ok(fx) = effects::require() else { return };
    let unit = || super::random(1 << 24) as f64 / f64::from(1 << 24);
    let jitter = [(); 3].map(|_| (unit() - 0.5) * 0.5);
    // ParticleHemolymph chooses only the first two colors (nextInt(length - 1)).
    let rgb = [[0x70, 0xff, 0xf8], [0x3b, 0xff, 0xd0]][super::random(2) as usize];
    // shortcut: vanilla dust stands in for the original falling sprite.
    fx.particles_with_options(
        world,
        "minecraft:dust",
        add(at, jitter),
        jitter.map(|v| v * 0.1),
        1.,
        0,
        effects::ParticleOption::Dust {
            rgb,
            scale: (0.6 + unit() * 1.4) as f32,
        },
        None,
    );
}

fn tick(world: World<'_>, actor: Entity<'_>, shot: &mut Hemolymph) -> bool {
    let (Some(v), Ok(es), Ok(m)) = (actor.view(), entities::require(), mobs::require()) else {
        return false;
    };
    let at = v.position;
    let owner = m.by_uuid(world, &shot.hemolymph_owner);
    if !shot.blood {
        particles(world, at);
    }
    let Some((target, hit_block)) =
        impact(world, actor, at, shot.motion, &mut shot.left_owner, owner)
    else {
        return false;
    };
    if let (Some(id), Some(owner)) = (target, owner) {
        es.with_entity(world, owner, |source| {
            if source
                .view()
                .is_some_and(|v| v.kind & (abi::ENTITY_LIVING | abi::ENTITY_PLAYER) != 0)
            {
                es.with_entity(world, id, |target| {
                    m.hurt_from(
                        target,
                        actor,
                        source,
                        "minecraft:mob_projectile",
                        if shot.blood { 4. } else { DAMAGE },
                    );
                });
            }
        });
    }
    if shot.blood
        && let Some(id) = target
    {
        es.with_entity(world, id, feed_mosquito);
    }
    // The Java shot has no age limit, status effect or impact sound, and
    // survives entity hits. Only a block hit or the occupied/wet box stops it.
    if hit_block || !can_continue(world, at) {
        return false;
    }
    actor.set_position(add(at, shot.motion));
    shot.motion = if shot.blood {
        blood_drag(shot.motion)
    } else {
        drag(shot.motion)
    };
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: shot.motion,
        ..Default::default()
    });
    true
}

pub(super) fn event(event: Event<'_>, data: &[u8]) -> bool {
    if event.phase != Phase::Tick {
        return false;
    }
    let Ok(mut shot) = serde_json::from_slice::<Hemolymph>(data) else {
        return false;
    };
    if tick(event.world, event.actor.entity, &mut shot) {
        if let Ok(data) = serde_json::to_vec(&shot) {
            event.actor.set_data(&data);
        }
    } else {
        event.actor.entity.discard();
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn flight_uses_one_gravity_step_and_persists() {
        let mut shot = Hemolymph {
            hemolymph_owner: [7; 16],
            left_owner: true,
            motion: [1., 0., 0.],
            blood: false,
        };
        let mut at = [0.; 3];
        for _ in 0..201 {
            at = add(at, shot.motion);
            shot.motion = drag(shot.motion);
        }
        let d = f64::from(0.99_f32);
        let expected = (1. - d.powi(201)) / (1. - d);
        assert!((at[0] - expected).abs() < 1e-9);
        assert!((shot.motion[1] + f64::from(0.02_f32) * expected).abs() < 1e-9);
        let restored: Hemolymph =
            serde_json::from_slice(&serde_json::to_vec(&shot).unwrap()).unwrap();
        assert_eq!(restored.hemolymph_owner, [7; 16]);
        assert!(restored.left_owner);
        assert!((restored.motion[1] - shot.motion[1]).abs() < 1e-9);
    }

    #[test]
    fn blood_spit_uses_release_gravity_and_old_saves_remain_hemolymph() {
        // EntityMosquitoSpit.java:86–89: 0.99 drag and 0.06 gravity.
        let motion = blood_drag([1., 0., -1.]);
        assert_eq!(
            motion,
            [
                f64::from(0.99_f32),
                -f64::from(0.06_f32),
                -f64::from(0.99_f32)
            ]
        );
        let legacy: Hemolymph = serde_json::from_value(serde_json::json!({
            "hemolymph_owner": vec![0; 16], "left_owner": false, "motion": [1., 0., 0.]
        }))
        .unwrap();
        assert!(!legacy.blood);
        let blood = Hemolymph {
            blood: true,
            ..legacy
        };
        assert!(
            serde_json::from_slice::<Hemolymph>(&serde_json::to_vec(&blood).unwrap())
                .unwrap()
                .blood
        );
    }

    #[test]
    fn projectile_box_covers_edges_but_not_touching_cells() {
        let (min, max) = bounds([1., 2., 3.]);
        assert_eq!(min, [0.75, 2., 2.75]);
        assert_eq!(max, [1.25, 2.5, 3.25]);
        assert_eq!(cells([1., 2.75, 3.]).len(), 8);
        assert_eq!(cells([0.75, 0.5, 0.75]), [Pos { x: 0, y: 0, z: 0 }]);
        assert!(air("minecraft:cave_air"));
        assert!(!air("minecraft:water"));
    }

    #[test]
    fn mob_projectile_wall_probe_uses_eye_slice_not_whole_body() {
        let at = [0.95, 0.75, 0.5];
        let cells = wall_cells(at, 0.35);
        assert_eq!(cells, [Pos { x: 0, y: 1, z: 0 }, Pos { x: 1, y: 1, z: 0 }]);
        assert_eq!(sized_cells(at, 0.35).len(), 4);
    }
}
