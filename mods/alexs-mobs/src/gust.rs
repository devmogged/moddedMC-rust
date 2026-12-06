//! EntityGust and its sole source, BlockGustmaker (Alex's Mobs 1.22.9).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, ScheduledBlock},
    content::{
        self, Block, BlockMaterial, BlockUpdate, ContentEvent, Placement, State, UPDATE_CLIENTS,
        World, WorldExtension,
    },
    effects,
    entities::{self, Entity, EntityChange},
    mobs,
    native_entity::{self, ActorKind, Event, Phase, Spawn},
    projectile_world::{self, ProjectileFactory, Summon},
};
use serde::{Deserialize, Serialize};
use std::{
    hash::{BuildHasher, Hasher, RandomState},
    sync::OnceLock,
};

const ID: &str = "alexsmobs:gustmaker";
const FACES: [(&str, [f64; 3]); 6] = [
    ("north", [0., 0., -1.]),
    ("south", [0., 0., 1.]),
    ("west", [-1., 0., 0.]),
    ("east", [1., 0., 0.]),
    ("down", [0., -1., 0.]),
    ("up", [0., 1., 0.]),
];
static KIND: OnceLock<ActorKind> = OnceLock::new();

pub(super) fn actor_kind() -> Option<ActorKind> {
    KIND.get().copied()
}

const PROJECTILE_TYPES: [(&str, f32, f32); 15] = [
    ("alexsmobs:gust", 0.8, 0.8),
    ("alexsmobs:sand_shot", 0.95, 0.65),
    ("alexsmobs:hemolymph", 0.5, 0.5),
    ("alexsmobs:mosquito_spit", 0.5, 0.5),
    ("alexsmobs:ice_shard", 0.45, 0.45),
    ("alexsmobs:mud_ball", 0.35, 0.35),
    ("alexsmobs:pollen_ball", 0.35, 0.35),
    ("alexsmobs:tossed_item", 0.5, 0.5),
    ("alexsmobs:fart", 0.7, 0.3),
    ("alexsmobs:vine_lasso", 0.85, 0.2),
    ("alexsmobs:cachalot_echo", 2., 2.),
    ("alexsmobs:enderiophage_rocket", 0.5, 0.5),
    ("alexsmobs:squid_grapple", 0.5, 0.5),
    ("alexsmobs:tendon_segment", 0.1, 0.1),
    ("alexsmobs:void_worm_shot", 0.5, 0.5),
];

struct Factory;

impl ProjectileFactory for Factory {
    fn default_payload(kind: &str, _: [f64; 3]) -> Option<Vec<u8>> {
        match kind {
            "alexsmobs:gust" => serde_json::to_vec(&Gust::new([0.; 3])).ok(),
            "alexsmobs:sand_shot" => super::guster::factory_payload(),
            "alexsmobs:hemolymph" => super::hemolymph::factory_payload(false),
            "alexsmobs:mosquito_spit" => super::hemolymph::factory_payload(true),
            "alexsmobs:ice_shard" => super::ice_shard::factory_payload(),
            "alexsmobs:mud_ball" => super::mud_ball::factory_payload(),
            "alexsmobs:pollen_ball" => super::pack6h_pollen::factory_payload(),
            "alexsmobs:tossed_item" => super::pack3_capuchin_combat::factory_payload(),
            "alexsmobs:fart" => super::fart::factory_payload(),
            "alexsmobs:vine_lasso" => super::pack6h_lasso::factory_payload(),
            "alexsmobs:cachalot_echo" => super::cachalot_echo::factory_payload(),
            "alexsmobs:enderiophage_rocket" => super::enderiophage_rocket::factory_payload(),
            "alexsmobs:squid_grapple" => super::squid_grapple::factory_payload(),
            "alexsmobs:tendon_segment" => super::tendon_whip::factory_payload(),
            "alexsmobs:void_worm_shot" => super::void_worm::factory_payload(),
            _ => None,
        }
    }

    fn summon_payload(kind: &str, summon: Summon<'_>) -> Option<Vec<u8>> {
        let data = Self::default_payload(kind, summon.position())?;
        let mut payload: serde_json::Map<String, serde_json::Value> =
            serde_json::from_slice(&data).ok()?;
        for field in ["motion", "velocity"] {
            if let Some(value) = payload.get_mut(field) {
                *value = serde_json::json!(summon.motion());
            }
        }
        // These source types serialize the projectile's owner and clearance.
        let owner_field = match kind {
            "alexsmobs:sand_shot" => "sand_shot_owner",
            "alexsmobs:hemolymph" | "alexsmobs:mosquito_spit" => "hemolymph_owner",
            "alexsmobs:ice_shard" => "ice_shard_owner",
            "alexsmobs:fart" => "fart_owner",
            "alexsmobs:vine_lasso" => "lasso_owner",
            "alexsmobs:cachalot_echo" => "cachalot_echo_owner",
            "alexsmobs:void_worm_shot" => "worm_shot_owner",
            _ => "",
        };
        if let Some(owner) = payload.get_mut(owner_field) {
            *owner = serde_json::json!(summon.uuid("Owner").unwrap_or_default());
            payload.insert(
                "left_owner".into(),
                serde_json::json!(summon.number("LeftOwner").is_some_and(|n| n != 0.)),
            );
        }
        match kind {
            "alexsmobs:gust" => {
                let direction = ["GustDirX", "GustDirY", "GustDirZ"]
                    .map(|key| summon.number(key).filter(|n| n.abs() <= 10.).unwrap_or(0.) as f32);
                payload.insert("gust_dir".into(), serde_json::json!(direction));
                payload.insert(
                    "vertical".into(),
                    serde_json::json!(summon.number("VerticalTornado").is_some_and(|n| n != 0.)),
                );
            }
            "alexsmobs:tossed_item" => {
                payload.insert(
                    "dart".into(),
                    serde_json::json!(summon.number("Dart").is_some_and(|n| n != 0.)),
                );
            }
            "alexsmobs:void_worm_shot" => {
                let home = summon.number("HomeTime").unwrap_or(0.).clamp(0., 40.) as u16;
                payload.insert("home_time".into(), serde_json::json!(home));
            }
            _ => {}
        }
        serde_json::to_vec(&payload).ok()
    }
}

#[test]
fn named_factories_emit_the_saved_projectile_payloads() {
    let markers = [
        "gust_dir",
        "sand_shot_owner",
        "hemolymph_owner",
        "hemolymph_owner",
        "ice_shard_owner",
        "mud_ball_owner",
        "pollen_owner",
        "tossed_item_owner",
        "fart_owner",
        "lasso_owner",
        "cachalot_echo_owner",
        "rocket_lifetime",
        "squid_grapple_owner",
        "tendon_segment_owner",
        "worm_shot_owner",
    ];
    let mut ids = std::collections::HashSet::new();
    for ((id, _, _), marker) in PROJECTILE_TYPES.into_iter().zip(markers) {
        assert!(ids.insert(id));
        let data = Factory::default_payload(id, [1., 2., 3.]).unwrap();
        let payload: serde_json::Value = serde_json::from_slice(&data).unwrap();
        assert!(payload.get(marker).is_some(), "{id}");
        if marker == "tossed_item_owner" {
            assert!(payload[marker].is_null(), "{id}");
        } else if marker.ends_with("_owner") {
            assert_eq!(payload[marker], serde_json::json!([0_u8; 16].to_vec()));
        }
        if marker == "hemolymph_owner" {
            assert_eq!(payload["blood"], id == "alexsmobs:mosquito_spit");
        }
    }
    assert!(Factory::default_payload("alexsmobs:unknown", [0.; 3]).is_none());
}

#[derive(Serialize, Deserialize)]
struct Gust {
    // Unique payload field; native actors from other mods must not merge.
    gust_dir: [f32; 3],
    vertical: bool,
    #[serde(default)]
    age: u16,
    #[serde(default)]
    motion: [f64; 3],
    #[serde(default)]
    pushed: Option<[u8; 16]>,
}

impl Gust {
    fn new(direction: [f64; 3]) -> Self {
        Self {
            gust_dir: direction.map(|v| (v * 0.1) as f32),
            vertical: direction[1] != 0.,
            age: 0,
            motion: [0.; 3],
            pushed: None,
        }
    }
    fn direction(&self) -> [f64; 3] {
        self.gust_dir.map(f64::from)
    }
    fn merge(&mut self, other: &Self) {
        for i in 0..3 {
            self.gust_dir[i] += other.gust_dir[i];
        }
    }
    fn next_motion(&self) -> [f64; 3] {
        let mut motion = self.direction();
        motion[1] -= f64::from(0.06_f32);
        motion
    }
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| a[i] + b[i])
}
fn cell(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn bounds(p: [f64; 3], inflate: f64) -> ([f64; 3], [f64; 3]) {
    let half = f64::from(0.8_f32) / 2.;
    (
        [p[0] - half - inflate, p[1] - inflate, p[2] - half - inflate],
        [
            p[0] + half + inflate,
            p[1] + 2. * half + inflate,
            p[2] + half + inflate,
        ],
    )
}
fn push_motion(mut motion: [f64; 3], touching: bool) -> [f64; 3] {
    motion[1] += if touching { 0.068 } else { 0.063 };
    if touching {
        motion[1] = motion[1].max(0.);
    }
    motion
}
fn push(entity: Entity<'_>, motion: [f64; 3], touching: bool) {
    entity.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion: push_motion(motion, touching),
        ..Default::default()
    });
    if touching {
        entity.reset_fall_distance();
    }
}

// Ray/AABB entry fraction, including a ray starting inside the box.
pub(super) fn entry(from: [f64; 3], delta: [f64; 3], min: [f64; 3], max: [f64; 3]) -> Option<f64> {
    let (mut lo, mut hi) = (0_f64, 1_f64);
    for i in 0..3 {
        if delta[i] == 0. {
            if from[i] < min[i] || from[i] > max[i] {
                return None;
            }
        } else {
            let a = (min[i] - from[i]) / delta[i];
            let b = (max[i] - from[i]) / delta[i];
            lo = lo.max(a.min(b));
            hi = hi.min(a.max(b));
            if lo > hi {
                return None;
            }
        }
    }
    Some(lo)
}
fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|id| matches!(id.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}
fn wet(world: World<'_>, at: [f64; 3]) -> bool {
    let (min, max) = bounds(at, 0.);
    let (min, max) = (cell(min.map(|v| v + 0.001)), cell(max.map(|v| v - 0.001)));
    (min.x..=max.x)
        .any(|x| (min.y..=max.y).any(|y| (min.z..=max.z).any(|z| water(world, Pos { x, y, z }))))
}

// The controlled snowball trace admits only living entities. Gusts must also
// hit items and other gusts, so use the native actor's real box and a mod-owned
// sweep, clipped by the host's collider ray.
fn impact(
    world: World<'_>,
    actor: Entity<'_>,
    at: [f64; 3],
    motion: [f64; 3],
) -> (Option<i32>, Option<Pos>) {
    let Ok(es) = entities::require() else {
        return (None, None);
    };
    let Ok(m) = mobs::require() else {
        return (None, None);
    };
    let block = world
        .raycast(at, add(at, motion), Some(actor.id()))
        .and_then(|(b, _)| b);
    let cutoff = block.map_or(1., |p| {
        let base = [f64::from(p.x), f64::from(p.y), f64::from(p.z)];
        world
            .collision_shape(p)
            .into_iter()
            .flatten()
            .filter_map(|b| entry(at, motion, add(base, b.min), add(base, b.max)))
            .min_by(f64::total_cmp)
            .unwrap_or(1.)
    });
    let (min, max) = bounds(at, 1.);
    let min = std::array::from_fn(|i| min[i] + motion[i].min(0.));
    let max = std::array::from_fn(|i| max[i] + motion[i].max(0.));
    let hit = es
        .entities_matching(world, min, max, actor.id(), 0)
        .into_iter()
        .filter_map(|id| {
            es.with_entity(world, id, |e| {
                if m.game_mode(e) == Some(3) {
                    return None;
                }
                let b = e.body()?;
                let t = entry(at, motion, b.min.map(|v| v - 0.3), b.max.map(|v| v + 0.3))?;
                (t <= cutoff).then_some((id, t))
            })
            .flatten()
        })
        .min_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((id, _)) = hit {
        (Some(id), None)
    } else {
        (None, block)
    }
}

fn event(event: Event<'_>) -> bool {
    let actor = event.actor.entity;
    let world = event.world;
    let Some(data) = event.actor.data() else {
        return false;
    };
    // The host provides one native actor callback per mod; route saved payloads.
    let Ok(mut gust) = serde_json::from_slice::<Gust>(&data) else {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&data) {
            if v.get("squid_grapple_owner").is_some() {
                return super::squid_grapple::event(event, &data);
            }
            if v.get("board_stack").is_some() {
                return super::straddleboard::event(event, &data);
            }
            if v.get("worm_shot_owner").is_some() {
                return super::void_worm::shot_event(event, &data);
            }
            if v.get("void_portal_destination").is_some() {
                return super::void_portal::event(event, &data);
            }
            if v.get("rocket_lifetime").is_some() {
                return super::enderiophage_rocket::event(event, &data);
            }
            if v.get("ice_shard_owner").is_some() {
                return super::ice_shard::event(event, &data);
            }
            if v.get("sand_shot_owner").is_some() {
                return super::guster::shot_event(event, &data);
            }
            if v.get("dispensed_egg").is_some() {
                return super::dispenser::egg_event(event, &data);
            }
            if v.get("tossed_item_owner").is_some() {
                return super::pack3_capuchin_combat::shot_event(event, &data);
            }
            if v.get("mud_ball_owner").is_some() {
                return super::mud_ball::event(event, &data);
            }
            if v.get("pollen_owner").is_some() {
                return super::pack6h_pollen::event(event, &data);
            }
            if v.get("lasso_owner").is_some() {
                return super::pack6h_lasso::event(event, &data);
            }
            if v.get("fart_owner").is_some() {
                return super::fart::event(event, &data);
            }
            if v.get("tendon_segment_owner").is_some() {
                return super::tendon_whip::event(event, &data);
            }
        }
        if serde_json::from_slice::<serde_json::Value>(&data)
            .is_ok_and(|v| v.get("cachalot_echo_owner").is_some())
        {
            return super::cachalot_echo::event(event, &data);
        }
        return super::hemolymph::event(event, &data);
    };
    if event.phase == Phase::Loaded {
        // Java saves the direction/vertical flag but not tickCount or pushedEntity.
        gust.age = 0;
        gust.pushed = None;
        gust.motion = [0.; 3];
    } else if event.phase == Phase::Tick {
        if !tick(world, actor, &mut gust) {
            actor.discard();
            return false;
        }
    } else {
        return false;
    }
    if let Ok(data) = serde_json::to_vec(&gust) {
        event.actor.set_data(&data);
    }
    false
}

fn tick(world: World<'_>, actor: Entity<'_>, gust: &mut Gust) -> bool {
    let (Some(view), Ok(es), Ok(m), Ok(actors)) = (
        actor.view(),
        entities::require(),
        mobs::require(),
        native_entity::require(),
    ) else {
        return false;
    };
    let at = view.position;
    gust.age += 1;
    if gust.age > 300
        || super::dimension_environment(world)
            .is_some_and(|dimension| at[1] > f64::from(dimension.max_y))
    {
        return false;
    }
    if let Ok(fx) = effects::require() {
        // shortcut: stock dust approximates the source's client-only orbiting sprite.
        let jitter = || super::random(1 << 24) as f64 / f64::from(1 << 24);
        let origin = at.map(|v| v + 0.5 * (jitter() - 0.5));
        let color = [0xf3c389_u32, 0xefb578, 0xf8d49a, 0xffe6ad][super::random(4) as usize];
        let [_, r, g, b] = color.to_be_bytes();
        fx.particles_with_options(
            world,
            "minecraft:dust",
            origin,
            [0.; 3],
            0.,
            1,
            effects::ParticleOption::Dust {
                rgb: [r, g, b],
                scale: (0.4 + jitter() * 1.4) as f32,
            },
            None,
        );
    }
    // Capture the direction before impacts, as in the source tick.
    let direction = gust.direction();
    if gust.age > 4 {
        let (target, block) = impact(world, actor, at, gust.motion);
        if block.is_some_and(|p| water(world, p)) {
            return false;
        }
        if let Some(id) = target {
            let merged = es
                .with_entity(world, id, |e| {
                    if let Some(mut other) = actors
                        .data(e)
                        .and_then(|b| serde_json::from_slice::<Gust>(&b).ok())
                    {
                        let Some(v) = e.view() else { return false };
                        other.merge(gust);
                        if let Ok(bytes) = serde_json::to_vec(&other)
                            && actors.set_data(e, &bytes)
                        {
                            e.set_position(add(at, v.position).map(|v| v / 2.));
                            return true;
                        }
                    } else {
                        gust.pushed = m.uuid(e);
                    }
                    false
                })
                .unwrap_or(false);
            if merged {
                return false;
            }
        }
    }
    if wet(world, at) {
        return false;
    }
    let (min, max) = bounds(at, 0.1);
    let touching = es.entities_matching(world, min, max, actor.id(), 0);
    let motion = gust.next_motion();
    gust.motion = motion;
    actor.set_position(add(at, direction));
    actor.change(&EntityChange {
        mask: entities::SET_MOTION,
        motion,
        ..Default::default()
    });
    if let Some(uuid) = gust.pushed {
        let keep = m
            .by_uuid(world, &uuid)
            .and_then(|id| {
                es.with_entity(world, id, |e| {
                    if e.view().is_some_and(|v| {
                        v.position
                            .into_iter()
                            .zip(at)
                            .map(|(a, b)| (a - b).powi(2))
                            .sum::<f64>()
                            <= 4.
                    }) {
                        push(e, motion, false);
                        true
                    } else {
                        false
                    }
                })
            })
            .unwrap_or(false);
        if !keep {
            gust.pushed = None;
        }
    }
    for id in touching {
        es.with_entity(world, id, |e| push(e, motion, true));
    }
    true
}

fn spawn(world: World<'_>, p: Pos, facing: usize) {
    let direction = FACES[facing].1;
    let position = add(
        [
            f64::from(p.x) + 0.5,
            f64::from(p.y) + 0.15,
            f64::from(p.z) + 0.5,
        ],
        direction.map(|v| v * 0.7),
    );
    let Ok(data) = serde_json::to_vec(&Gust::new(direction)) else {
        return;
    };
    spawn_projectile(world, "alexsmobs:gust", position, &data);
    // Neither EntityGust nor BlockGustmaker plays a sound in the source.
}

pub(super) fn spawn_projectile(
    world: World<'_>,
    kind: &str,
    position: [f64; 3],
    data: &[u8],
) -> bool {
    projectile_world::require_named()
        .is_ok_and(|types| types.spawn(world, kind, new_actor_uuid(), position, data))
}

pub(super) fn new_actor_uuid() -> [u8; 16] {
    let mut uuid = [0; 16];
    for chunk in uuid.as_chunks_mut::<8>().0 {
        chunk.copy_from_slice(&RandomState::new().build_hasher().finish().to_le_bytes());
    }
    uuid[6] = (uuid[6] & 0x0f) | 0x40;
    uuid[8] = (uuid[8] & 0x3f) | 0x80;
    uuid
}

pub(super) fn spawn_sized_actor(
    world: World<'_>,
    position: [f64; 3],
    width: f32,
    height: f32,
    physics: bool,
    data: &[u8],
) -> bool {
    spawn_configured_actor(
        world,
        &Spawn {
            uuid: new_actor_uuid(),
            position,
            width,
            height,
            physics,
            data,
        },
    )
}

#[allow(dead_code)] // shortcut: unused after the train-2 merge; remove once no queued branch calls it
pub(super) fn spawn_sized_actor_id(
    world: World<'_>,
    position: [f64; 3],
    width: f32,
    height: f32,
    physics: bool,
    data: &[u8],
) -> Option<[u8; 16]> {
    let uuid = new_actor_uuid();
    let spawn = Spawn {
        uuid,
        position,
        width,
        height,
        physics,
        data,
    };
    spawn_configured_actor(world, &spawn).then_some(uuid)
}

pub(super) fn spawn_configured_actor(world: World<'_>, spawn: &Spawn<'_>) -> bool {
    let (Ok(actors), Some(kind)) = (native_entity::require(), actor_kind()) else {
        return false;
    };
    actors.spawn(&world, kind, spawn)
}

fn selector(facing: usize, triggered: bool) -> String {
    format!("{ID}[facing={},triggered={triggered}]", FACES[facing].0)
}
fn state(c: content::Content, id: u32) -> Option<(usize, bool)> {
    let name = c.describe_state(id)?;
    let properties = name
        .strip_prefix(ID)?
        .strip_prefix('[')?
        .strip_suffix(']')?;
    let facing = FACES.iter().position(|(name, _)| {
        properties
            .split(',')
            .any(|p| p.strip_prefix("facing=") == Some(*name))
    })?;
    Some((facing, properties.split(',').any(|p| p == "triggered=true")))
}
pub(super) fn place(p: Placement<'_>) -> Option<u32> {
    let yaw = f64::from(p.yaw).to_radians();
    let pitch = f64::from(p.pitch).to_radians();
    let opposite = [
        yaw.sin() * pitch.cos(),
        pitch.sin(),
        -yaw.cos() * pitch.cos(),
    ];
    let dot = |d: [f64; 3]| d.into_iter().zip(opposite).map(|(a, b)| a * b).sum::<f64>();
    let facing = (0..6).max_by(|&a, &b| dot(FACES[a].1).total_cmp(&dot(FACES[b].1)))?;
    content::require().ok()?.state(&selector(facing, false))
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?;
    entities::require_dimension_destinations()?;
    projectile_world::require_named_commands()?;
    block_ticks::require()?.require_neighbor()?;
    let c = content::require()?;
    c.require_block_material()?;
    for extension in [
        WorldExtension::NeighborSignal,
        WorldExtension::CompareTransition,
        WorldExtension::CollisionShape,
        WorldExtension::Raycast,
        WorldExtension::FluidId,
    ] {
        c.require_extension(extension)?;
    }
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let actors = native_entity::require().map_err(missing)?;
    let _ = KIND.set(actors.register(reg, event)?);
    let types = projectile_world::require_named_commands().map_err(missing)?;
    for (kind, width, height) in PROJECTILE_TYPES {
        types.register::<Factory>(reg, kind, width, height)?;
    }
    let c = content::require().map_err(missing)?;
    let variants: Vec<_> = (0..6)
        .flat_map(|f| [false, true].map(|on| (f, on)))
        .collect();
    let props: Vec<_> = variants
        .iter()
        .map(|&(f, on)| format!("facing={},triggered={on}", FACES[f].0))
        .collect();
    let states: Vec<_> = variants
        .iter()
        .zip(&props)
        .map(|(&(f, _), properties)| {
            // shortcut: vanilla dispenser models until the original asset pack is available.
            let (x, y) = [(0, 0), (0, 180), (0, 270), (0, 90), (180, 0), (0, 0)][f];
            State {
                properties,
                physical: "minecraft:sandstone",
                model: if f >= 4 {
                    "minecraft:block/dispenser_vertical"
                } else {
                    "minecraft:block/dispenser"
                },
                rotating_model: "",
                x,
                y,
                orientation: [0., 0., 0., 1.],
                shape: &[],
            }
        })
        .collect();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Gustmaker",
            entity: "",
            item_model: "minecraft:item/dispenser",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    c.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:sandstone",
            hardness: Some(1.5),
            map_color: Some("sand"),
        },
    )?;
    block_ticks::require()
        .map_err(missing)?
        .register::<Gustmaker>(reg, ID)
}

struct Gustmaker;

impl ScheduledBlock for Gustmaker {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(Self::neighbor_changed);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(Self::neighbor_changed);

    fn tick(world: World<'_>, pos: Pos, current: u32) {
        Self::update(world, pos, current, true);
    }
}

impl Gustmaker {
    fn neighbor_changed(world: World<'_>, pos: Pos, state: u32) {
        Self::update(world, pos, state, false);
    }

    fn update(world: World<'_>, pos: Pos, current: u32, scheduled: bool) {
        let (Ok(content), Ok(ticks)) = (content::require(), block_ticks::require()) else {
            return;
        };
        let Some((facing, triggered)) = state(content, current) else {
            return;
        };
        let powered = [
            pos,
            Pos {
                y: pos.y - 1,
                ..pos
            },
            Pos {
                y: pos.y + 1,
                ..pos
            },
        ]
        .into_iter()
        .any(|probe| world.has_neighbor_signal(probe));
        if (triggered && !scheduled) || (!triggered && !powered) {
            return;
        }
        let Some(next) = content.state(&selector(facing, !triggered)) else {
            return;
        };
        if world.compare_transition(
            BlockUpdate {
                position: pos,
                state: next,
                flags: UPDATE_CLIENTS,
            },
            current,
            None,
        ) {
            if !triggered {
                spawn(world, pos, facing);
            }
            ticks.schedule(world, pos, 20);
        }
    }
}

pub fn restore_maker_ticks(world: World<'_>, events: &[ContentEvent]) {
    let (Ok(content), Ok(ticks)) = (content::require(), block_ticks::require()) else {
        return;
    };
    for event in events
        .iter()
        .filter(|event| event.reason == content::LOADED)
    {
        if state(content, event.state).is_some() {
            ticks.schedule(world, event.position, 20);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn gust_moves_at_fixed_direction_and_lifts_contacts() {
        let gust = Gust::new([1., 0., 0.]);
        let motion = gust.next_motion();
        assert!((gust.direction()[0] - 0.1).abs() < 1e-7);
        assert!((motion[1] + 0.06).abs() < 1e-7);
        assert!((push_motion(motion, true)[1] - 0.008).abs() < 1e-7);
        assert!((push_motion(motion, false)[1] - 0.003).abs() < 1e-7);
        let down = Gust::new([0., -1., 0.]);
        assert!(down.vertical);
        assert!(push_motion(down.next_motion(), true)[1].abs() < 1e-7);
        assert!(push_motion(down.next_motion(), false)[1] < 0.);
    }
    #[test]
    fn gusts_add_float_directions_without_drag() {
        let mut a = Gust::new([1., 0., 0.]);
        a.merge(&Gust::new([0., 1., 0.]));
        assert!((a.direction()[0] - 0.1).abs() < 1e-7);
        assert!((a.direction()[1] - 0.1).abs() < 1e-7);
        a.merge(&Gust::new([-1., 0., 0.]));
        assert!(a.direction()[0].abs() < 1e-7);
    }
    #[test]
    fn sweep_respects_segment_and_initial_overlap() {
        assert!(
            (entry([0.; 3], [2., 0., 0.], [1., -1., -1.], [2., 1., 1.]).unwrap() - 0.5).abs()
                < 1e-7
        );
        assert_eq!(entry([0.; 3], [0.; 3], [-1.; 3], [1.; 3]), Some(0.));
        assert_eq!(entry([0.; 3], [0., 1., 0.], [1.; 3], [2.; 3]), None);
    }
}
