//! Comb jelly from Alex's Mobs 1.22.9 (EntityCombJelly).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    items::{self, Item},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:comb_jelly";
const BUCKET: &str = "alexsmobs:comb_jelly_bucket";
const JELLY: &str = "alexsmobs:rainbow_jelly";
const BIOMES: &str = "minecraft:frozen_ocean|minecraft:deep_frozen_ocean|alexscaves:abyssal_chasm";
const VARIANTS: [&str; 3] = ["blue", "green", "red"];

fn water(world: World<'_>, p: Pos) -> bool {
    world
        .fluid_id(p)
        .is_some_and(|f| matches!(f.as_str(), "minecraft:water" | "minecraft:flowing_water"))
}

fn two_water(world: World<'_>, p: Pos) -> bool {
    water(world, p) && water(world, Pos { y: p.y + 1, ..p })
}

// Java 1.20.1 DimensionType.timeOfDay uses a cosine-smoothed fraction.
fn time_of_day(ticks: i64) -> f64 {
    let fraction = (ticks.rem_euclid(24000) as f64 / 24000. - 0.25).rem_euclid(1.);
    (2. * fraction + (1. - (fraction * std::f64::consts::PI).cos()) / 2.) / 3.
}

fn spawn_allowed(light: u8, time: f64) -> bool {
    light <= 4 && time > 0.27 && time <= 0.8
}

pub fn spawn_rule(world: World<'_>, check: &SpawnCheck<'_>) -> bool {
    two_water(world, check.position)
        && world.day_time().is_some_and(|t| {
            world.sky_darken().and_then(|d| world.raw_brightness(check.position, d))
                .is_some_and(|light| spawn_allowed(light, time_of_day(t.ticks)))
        })
        // Java actually uses terrapinSpawnRolls, which defaults to zero.
        && super::config::spawn_allowed("alexsmobs:terrapin")
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/comb_jelly");
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let world = content::require()?;
    world.require_extension(WorldExtension::Survival)?;
    world.require_extension(WorldExtension::SkyLight)?;
    world.require_extension(WorldExtension::RawBrightness)?;
    mobs::require()?.require_extension(mobs::MobsExtension::MovementCollision)?;
    mobs::require_fish_buckets()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 6.),
                ("minecraft:movement_speed", 0.2_f32 as f64),
                ("minecraft:attack_damage", 2.),
                ("minecraft:follow_range", 32.),
            ],
        },
    )?;
    entities::require()
        .map_err(missing)?
        .mob_geometry(reg, KIND, [0.65, 0.8, 0.68], false, "")?;
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: BIOMES,
            category: SpawnCategory::WaterAmbient,
            weight: 5,
            min_count: 2,
            max_count: 3,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Comb Jelly",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    // shortcut: native fish buckets preserve vanilla health/name/persistence,
    // but do not yet transfer arbitrary mod state (variant and jelly scale).
    mobs::require_fish_buckets()
        .map_err(missing)?
        .bind(reg, BUCKET, KIND)?;
    let food = fastnbt::Value::Compound(super::MobNbt::from([
        ("nutrition".into(), fastnbt::Value::Int(1)),
        ("saturation".into(), fastnbt::Value::Float(0.4)),
    ]));
    let consumable = fastnbt::Value::Compound(super::MobNbt::from([
        ("consume_seconds".into(), fastnbt::Value::Float(3.2)),
        ("animation".into(), fastnbt::Value::String("eat".into())),
        ("has_consume_particles".into(), fastnbt::Value::Byte(1)),
    ]));
    let stack = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:paper".into()),
        ),
        (
            "components".into(),
            fastnbt::Value::Compound(super::MobNbt::from([
                ("minecraft:food".into(), food),
                ("minecraft:consumable".into(), consumable),
            ])),
        ),
    ]);
    // shortcut: rainbow jelly's entity glint needs a separate presentation mechanic.
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: JELLY,
            display_name: "Rainbow Jelly",
            carrier: "minecraft:paper",
            model: "minecraft:item/glow_ink_sac",
        },
        &fastnbt::to_bytes(&stack).map_err(|_| RegistrationError::InvalidDefinition)?,
    )?;
    // No registered Java AI goals; its own tick drives all swimming.
    mob_ai::require()
        .map_err(missing)?
        .replace_goals(reg, KIND)?;
    // shortcut: use the same vanilla hurt sound for hurt and death until original audio is imported.
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.hurt",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )
}

#[derive(Serialize, Deserialize)]
struct State {
    variant: usize,
    scale: f32,
    pitch: f32,
    land_progress: u8,
    target: Option<[f64; 3]>,
}

impl State {
    fn new(variant: usize, fraction: f32) -> Self {
        Self {
            variant,
            scale: 0.8 + fraction * 0.4,
            pitch: 0.,
            land_progress: 0,
            target: None,
        }
    }

    fn land_step(&mut self, wet: bool) {
        self.land_progress = if wet {
            self.land_progress.saturating_sub(1)
        } else {
            (self.land_progress + 1).min(5)
        };
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn squared(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

fn turn(yaw: f32, target: f32) -> f32 {
    let difference = (target - yaw + 180.).rem_euclid(360.) - 180.;
    (yaw + difference.clamp(-1., 1.)).rem_euclid(360.)
}

fn swim_motion(
    mut motion: [f64; 3],
    target: Option<[f64; 3]>,
    shallow: bool,
    collided: bool,
    pitch: f32,
) -> ([f64; 3], f32) {
    // Java travel applies drag before the entity's tick adds its next movement.
    motion[0] *= 0.9;
    motion[1] *= 0.6;
    motion[2] *= 0.9;
    if shallow {
        motion[1] -= 0.02;
    } else if let Some(d) = target {
        let length = squared(d).sqrt();
        if length > 0. {
            for i in 0..3 {
                motion[i] += d[i] / length * f64::from(0.004_f32);
            }
        }
    }
    let pitch = (pitch + ((motion[0].abs() + motion[2].abs()) * 30.) as f32).clamp(-90., 90.);
    if collided {
        motion[1] += f64::from(0.2_f32);
    }
    (motion, pitch - pitch.clamp(-0.5, 0.5))
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let mut s: State = m
        .state(mob)
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_else(|| {
            State::new(
                super::random(3) as usize,
                super::random(1 << 24) as f32 / (1 << 24) as f32,
            )
        });
    let p = Pos {
        x: v.position[0].floor() as i32,
        y: v.position[1].floor() as i32,
        z: v.position[2].floor() as i32,
    };
    let wet = mob.flags() & abi::ENTITY_IN_WATER != 0;
    s.land_step(wet);
    m.set_no_gravity(mob, wet);
    if wet {
        let mut eye = v.position;
        eye[1] += mob.eye_height().unwrap_or(0.68);
        let refresh = s.target.is_none_or(|at| {
            super::random(120) == 0
                || squared(delta(v.position, at)) < 5.
                || (mob.age().unwrap_or(0) % 10 == 0
                    && world
                        .raycast(eye, at, Some(mob.id()))
                        .is_some_and(|(block, _)| {
                            block.is_some_and(|q| squared(delta(center(q), at)) > 1.)
                        }))
        });
        if refresh {
            let q = Pos {
                x: p.x + super::random(10) as i32 - 5,
                y: p.y + super::random(6) as i32 - 3,
                z: p.z + super::random(10) as i32 - 5,
            };
            if two_water(world, q) {
                s.target = Some(center(q));
            }
        }
        // shortcut: the host exposes block fluids but not the exact submerged fluid height.
        let top = Pos {
            y: (v.position[1] + 0.8).floor() as i32,
            ..p
        };
        let shallow = !water(world, p) || !water(world, top);
        if shallow {
            s.target = None;
        }
        let target = s.target.map(|at| delta(v.position, at));
        // shortcut: movement_collided is the native collision flag, not a separate horizontal flag.
        let (motion, pitch) = swim_motion(
            v.motion,
            target,
            shallow,
            m.movement_collided(mob).unwrap_or(false),
            s.pitch,
        );
        s.pitch = pitch;
        let mut change = EntityChange {
            mask: entities::SET_MOTION,
            motion,
            ..Default::default()
        };
        if let Some(d) = target {
            let yaw = turn(v.yaw, (d[2].atan2(d[0]).to_degrees() - 90.) as f32);
            change.mask |= entities::SET_YAW | entities::SET_BODY_YAW;
            change.yaw = yaw;
            change.body_yaw = yaw;
        }
        mob.change(&change);
    }
    if let Ok(presentation) = mobs::require_presentation() {
        presentation.set(
            world,
            mob,
            if wet { "" } else { "land" },
            VARIANTS[s.variant.min(2)],
        );
    }
    if let Ok(bytes) = serde_json::to_vec(&s) {
        m.set_state(mob, &bytes);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_night_spawn_window_matches_java() {
        assert!(!spawn_allowed(4, 0.27));
        assert!(spawn_allowed(4, 0.8));
        assert!(!spawn_allowed(5, 0.5));
        assert!(!spawn_allowed(0, 0.81));
        assert!(spawn_allowed(4, time_of_day(18000)));
        assert!(!spawn_allowed(0, time_of_day(6000)));
        assert_eq!(time_of_day(-6000), time_of_day(18000));
    }

    #[test]
    fn swimming_drags_accelerates_and_sinks_at_surface() {
        let (motion, pitch) = swim_motion([0.1, 0.1, 0.], Some([3., 0., 0.]), false, false, 0.);
        assert!((motion[0] - 0.094).abs() < 1e-8);
        assert!((motion[1] - 0.06).abs() < 1e-8);
        assert!((pitch - 2.32).abs() < 1e-5);
        let (motion, _) = swim_motion([0.; 3], None, true, false, 0.);
        assert!((motion[1] + 0.02).abs() < 1e-8);
        let (motion, pitch) = swim_motion([0.; 3], None, false, true, 90.);
        assert!((motion[1] - 0.2).abs() < 1e-8);
        assert_eq!(pitch, 89.5);
        assert_eq!(turn(359., 10.), 0.);
        assert_eq!(turn(0., 350.), 359.);
    }

    #[test]
    fn variant_scale_and_land_progress_survive_state_roundtrip() {
        let mut s = State::new(2, 0.5);
        for _ in 0..6 {
            s.land_step(false);
        }
        assert_eq!(s.land_progress, 5);
        s.land_step(true);
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.variant, 2);
        assert!((restored.scale - 1.).abs() < 1e-6);
        assert_eq!(restored.land_progress, 4);
    }
}
