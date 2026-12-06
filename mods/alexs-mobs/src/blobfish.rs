//! Alex's Mobs 1.22.9, EntityBlobfish and AnimalAISwimBottom.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, World},
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    items::{self, Item},
    mob_ai::{self, Goal, goal_control, goal_phase, native_goal_kind},
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:blobfish";
const BUCKET: &str = "alexsmobs:blobfish_bucket";
pub const WATER: u64 = 0x424c_4601;
pub const BOTTOM: u64 = 0x424c_4602;

#[derive(Serialize, Deserialize)]
struct State {
    scale: f32,
    slimed: bool,
    depressurized: bool,
    air: i32,
    water_destination: Option<[f64; 3]>,
    bottom_destination: Option<[f64; 3]>,
}

impl Default for State {
    fn default() -> Self {
        Self {
            // EntityBlobfish.java:267–269.
            scale: 0.75 + super::random(1 << 24) as f32 / (1 << 24) as f32 * 0.5,
            slimed: false,
            depressurized: false,
            air: 300,
            water_destination: None,
            bottom_destination: None,
        }
    }
}

const BUCKET_STATE: &str = "alexsmobs:blobfish";

fn bucket_released(mob: Entity<'_>) {
    if let Some(state) = super::fish_bucket::load::<State>(mob, BUCKET_STATE) {
        State {
            scale: state.scale,
            slimed: state.slimed,
            ..State::default()
        }
        .save(mob);
    }
}

impl State {
    fn load(mob: Entity<'_>) -> Self {
        super::fish_bucket::load(mob, BUCKET_STATE).unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        super::fish_bucket::save(mob, BUCKET_STATE, self)
    }

    // EntityBlobfish.java:79–89. The roll is drawn only at air exhaustion.
    fn air_tick(&mut self, wet: bool) -> bool {
        if wet || self.slimed {
            self.air = 2000;
        } else {
            self.air -= 1;
            if self.air == -20 {
                self.air = 0;
                return true;
            }
        }
        false
    }
}

fn pos(v: [f64; 3]) -> Pos {
    Pos {
        x: v[0].floor() as i32,
        y: v[1].floor() as i32,
        z: v[2].floor() as i32,
    }
}

fn center(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 0.5, p.z as f64 + 0.5]
}

fn water(w: World<'_>, p: Pos) -> bool {
    matches!(
        w.fluid_id(p).as_deref(),
        Some("minecraft:water" | "minecraft:flowing_water")
    )
}

fn wet(e: Entity<'_>) -> bool {
    e.water_contact()
        .map_or(e.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0, |v| v.0)
}

fn has_clearance(mut cell: impl FnMut(i32) -> bool) -> bool {
    (0..10).all(&mut cell)
}

pub fn spawn_rule(w: World<'_>, check: &SpawnCheck<'_>) -> bool {
    // EntityBlobfish.java:313–315; the callback is for natural spawning.
    let p = check.position;
    p.y <= super::config::blobfish_spawn_height()
        && water(w, p)
        && water(w, Pos { y: p.y + 1, ..p })
        && super::config::spawn_allowed(KIND)
}

fn water_site(w: World<'_>, p: Pos) -> Option<[f64; 3]> {
    // TryFindWaterGoal: search a 5 x 3 x 5 box while stranded on land.
    for x in -2..=2 {
        for y in -1..=1 {
            for z in -2..=2 {
                let q = Pos {
                    x: p.x + x,
                    y: p.y + y,
                    z: p.z + z,
                };
                if water(w, q) {
                    return Some(center(q));
                }
            }
        }
    }
    None
}

fn bottom_site(w: World<'_>, p: Pos) -> Option<[f64; 3]> {
    // AnimalAISwimBottom.java:20–39. Shortcut: the host exposes water and
    // solidity, not Java's DefaultRandomPos scoring or WATER path predicate.
    let q = bottom_start(
        || {
            Some(Pos {
                x: p.x + super::random(21) as i32 - 10,
                y: p.y + super::random(15) as i32 - 7,
                z: p.z + super::random(21) as i32 - 10,
            })
        },
        |q| water(w, q) && w.block_solid(q) == Some(false),
    )?;
    let rise = 1 + super::random(3);
    Some(center(bottom_destination(q, rise, |p| {
        water(w, p) && w.block_solid(p) == Some(false)
    })))
}

fn bottom_start(
    mut sample: impl FnMut() -> Option<Pos>,
    mut pathfindable: impl FnMut(Pos) -> bool,
) -> Option<Pos> {
    let mut q = sample()?;
    for _ in 0..10 {
        if pathfindable(q) {
            return Some(q);
        }
        q = sample()?;
    }
    Some(q)
}

fn bottom_destination(mut q: Pos, rise: u64, mut swimmable: impl FnMut(Pos) -> bool) -> Pos {
    while q.y > 1 && swimmable(q) {
        q.y -= 1;
    }
    q.y += 1;
    for _ in 0..rise {
        if !swimmable(q) {
            break;
        }
        q.y += 1;
    }
    // The release returns the first obstruction too; navigation decides
    // whether the resulting position is reachable.
    q
}

pub fn owns(key: u64) -> bool {
    matches!(key, WATER | BOTTOM)
}

pub fn goal(phase: u32, key: u64, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Ok(ai), Some(v)) = (mob_ai::require(), mob.view()) else {
        return false;
    };
    let mut s = State::load(mob);
    let destination = if key == WATER {
        &mut s.water_destination
    } else {
        &mut s.bottom_destination
    };
    let result = match phase {
        goal_phase::CAN_START => {
            let target = if key == WATER && !wet(mob) && v.on_ground {
                water_site(world, pos(v.position))
            } else if key == BOTTOM
                && mobs::require().is_ok_and(|m| m.passengers(mob).is_empty())
                && super::random(7) == 0
            {
                bottom_site(world, pos(v.position))
            } else {
                None
            };
            if let Some(target) = target {
                *destination = Some(target);
            }
            target.is_some()
        }
        goal_phase::START => {
            if let Some(target) = *destination {
                ai.walk_to(mob, target, 1.);
            }
            false
        }
        goal_phase::CONTINUE => ai.navigating(mob) && (key != WATER || !wet(mob)),
        goal_phase::STOP => {
            *destination = None;
            ai.stop(mob);
            false
        }
        _ => false,
    };
    s.save(mob);
    result
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    if mob.age() == Some(1)
        && let Ok(g) = mob_ai::require_goal_control()
    {
        g.add(mob, native_goal_kind::ESCAPE_DANGER, 2, 1., "");
    }
    let mut s = State::load(mob);
    if mob
        .attribute_value("minecraft:scale")
        .is_some_and(|value| (value - f64::from(s.scale)).abs() > 1e-6)
        && let Ok(health) = mobs::require_health()
    {
        health.set_attribute(mob, "minecraft:scale", f64::from(s.scale));
    }
    // Keep carrier air above its native dry-out damage threshold. The source
    // has a 2000-tick reserve, then a 50% chance of one drown damage per 20 ticks.
    let exhausted = s.air_tick(wet(mob));
    mob.set_air_supply(s.air.max(1));
    if exhausted && super::random(2) == 0 {
        mob.hurt("minecraft:drown", 1.);
    }
    let p = pos(v.position);
    // EntityBlobfish.java:151–161, 277, 291–298.
    s.depressurized = !has_clearance(|dy| {
        let q = Pos { y: p.y + dy, ..p };
        water(world, q) || world.block_solid(q) == Some(true)
    });
    mob.set_pitch(-(v.motion[1] as f32 * 2.2).to_degrees());
    // Shortcut: the carrier still supplies travel, drag and land physics.
    if s.slimed {
        m.make_persistent(mob);
    }
    s.save(mob);
}

pub fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Ok(m)) = (click.mob, mobs::require()) else {
        return UseResult::Pass;
    };
    if click.stack.count() == 0
        || !m.health(mob).is_some_and(|(hp, _)| hp > 0.)
        || click
            .stack
            .read()
            .and_then(|b| super::pack2_items::item(&b))
            .as_deref()
            != Some("minecraft:slime_ball")
    {
        return UseResult::Pass;
    }
    let mut s = State::load(mob);
    if s.slimed {
        return UseResult::Pass;
    }
    // EntityBlobfish.java:211–224 consumes one even in creative mode.
    s.slimed = true;
    if !s.save(mob) {
        return UseResult::Fail;
    }
    m.make_persistent(mob);
    click.stack.shrink(1);
    if let (Ok(fx), Some(v)) = (effects::require(), mob.view()) {
        let (width, height) = mob
            .body()
            .map_or((0.7 * f64::from(s.scale), 0.45 * f64::from(s.scale)), |b| {
                (b.max[0] - b.min[0], b.max[1] - b.min[1])
            });
        emit_slime_particles(
            || super::random(3),
            || {
                let sample =
                    std::array::from_fn(|_| super::random(1 << 24) as f64 / (1 << 24) as f64);
                fx.particles_with_options(
                    click.world,
                    "minecraft:item",
                    slime_particle_origin(v.position, width, height, sample),
                    [0.; 3],
                    0.02,
                    1,
                    effects::ParticleOption::Item("minecraft:slime_ball"),
                    None,
                );
            },
        );
    }
    UseResult::Success
}

fn slime_particle_origin(at: [f64; 3], width: f64, height: f64, sample: [f64; 3]) -> [f64; 3] {
    [
        at[0] + (sample[0] - 0.5) * width,
        at[1] + (0.5 + sample[1] * 0.5) * height,
        at[2] + (sample[2] - 0.5) * width,
    ]
}

fn emit_slime_particles(mut roll: impl FnMut() -> u64, mut emit: impl FnMut()) {
    let mut count = 0;
    while count < 6 + roll() {
        emit();
        count += 1;
    }
}

fn death(_: World<'_>, mob: Entity<'_>) {
    if let Ok(loot) = mobs::require_loot() {
        loot.select_default(mob, "alexsmobs:entities/blobfish");
    }
}

fn food_defaults() -> super::MobNbt {
    use fastnbt::Value;
    // AMItemRegistry.java:101. Nutrition 3, saturation modifier 0.4,
    // guaranteed Poison I for 120 ticks.
    let food = Value::Compound(super::MobNbt::from([
        ("nutrition".into(), Value::Int(3)),
        ("saturation".into(), Value::Float(2.4)),
    ]));
    let consumable = Value::Compound(super::MobNbt::from([
        ("consume_seconds".into(), Value::Float(1.6)),
        ("animation".into(), Value::String("eat".into())),
        ("has_consume_particles".into(), Value::Byte(1)),
        (
            "on_consume_effects".into(),
            super::pack6_food::on_consume_effect("minecraft:poison", 120, 1.),
        ),
    ]));
    super::MobNbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([
                ("minecraft:food".into(), food),
                ("minecraft:consumable".into(), consumable),
            ])),
        ),
    ])
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    mobs::require_lifecycle()?;
    mobs::require_health()?.require_attributes()?;
    mobs::require_fish_buckets()?.require_preserved_data()?;
    mobs::require_loot()?.require_select_default()?;
    entities::require()?.require_extension(entities::EntitiesExtension::WaterContact)?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_particle_options()?;
    mob_ai::require_goal_control()?;
    content::require()?;
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    let m = mobs::require().map_err(missing)?;
    // EntityBlobfish.java:71–73; AMEntityRegistry.java:60, 268.
    m.add_mob(
        reg,
        &Mob {
            id: KIND,
            carrier: "minecraft:cod",
            attributes: &[
                ("minecraft:max_health", 8.),
                ("minecraft:movement_speed", 0.25),
                ("minecraft:attack_damage", 2.),
                ("minecraft:follow_range", 32.),
                ("minecraft:scale", 1.),
            ],
        },
    )?;
    entities::require().map_err(missing)?.mob_geometry(
        reg,
        KIND,
        [0.7, 0.45, 0.45 * 0.65],
        false,
        "",
    )?;
    // AMWorldRegistry.java:124–125; DefaultBiomes.java:316–317.
    m.add_spawn(
        reg,
        &Spawn {
            kind: KIND,
            biomes: "#minecraft:is_deep_ocean",
            category: SpawnCategory::WaterAmbient,
            weight: 30,
            min_count: 2,
            max_count: 2,
            location: SpawnLocation::InWater,
            carrier_rules: false,
        },
        super::spawn_rule,
    )?;
    m.on_death(reg, KIND, death)?;
    let ai = mob_ai::require().map_err(missing)?;
    ai.replace_goals(reg, KIND)?;
    for (key, priority) in [(WATER, 1), (BOTTOM, 3)] {
        ai.add_goal(
            reg,
            &Goal {
                kind: KIND,
                key,
                priority,
                controls: goal_control::MOVE,
            },
        )?;
    }
    interaction::require()
        .map_err(missing)?
        .on_use_mob(reg, KIND, super::pack2::use_mob)?;
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "minecraft:entity.cod.hurt",
        "minecraft:entity.cod.death",
        "",
    )?;
    mobs::require_lifecycle().map_err(missing)?.configure(
        reg,
        KIND,
        0,
        Some(super::pack5::lifecycle_tick),
        None,
    )?;
    items::require().map_err(missing)?.add_item(
        reg,
        &Item {
            id: BUCKET,
            display_name: "Bucket of Blobfish",
            carrier: "minecraft:cod_bucket",
            model: "minecraft:item/cod_bucket",
        },
    )?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)?;
    items::require_defaults().map_err(missing)?.add_item(
        reg,
        &Item {
            id: KIND,
            display_name: "Blobfish",
            carrier: "minecraft:paper",
            model: "minecraft:item/pufferfish",
        },
        &fastnbt::to_bytes(&food_defaults()).map_err(|_| RegistrationError::InvalidDefinition)?,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blobfish_poison_has_all_native_codec_fields() {
        use fastnbt::Value;
        let Value::Compound(components) = &food_defaults()["components"] else {
            panic!("components")
        };
        let Value::Compound(consumable) = &components["minecraft:consumable"] else {
            panic!("consumable")
        };
        crate::pack6_food::assert_consume_effect(consumable, "minecraft:poison", 120, 1.);
    }

    #[test]
    fn bottom_swim_keeps_last_sample_after_ten_retries() {
        let mut n = 0;
        let result = bottom_start(
            || {
                n += 1;
                Some(Pos { x: n, y: 5, z: 0 })
            },
            |_| false,
        );
        assert_eq!(n, 11);
        assert_eq!(result.unwrap().x, 11);
        assert!(bottom_start(|| None, |_| true).is_none());
    }

    #[test]
    fn slime_particles_use_scaled_upper_body_and_resample_limit() {
        let at = [1., 2., 3.];
        for (sample, expected) in [([0.; 3], [0.5, 2.25, 2.5]), ([1.; 3], [1.5, 2.5, 3.5])] {
            for (actual, expected) in slime_particle_origin(at, 1., 0.5, sample)
                .into_iter()
                .zip(expected)
            {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        let mut rolls = [0; 6].into_iter().chain([2, 0]);
        let mut count = 0;
        emit_slime_particles(|| rolls.next().unwrap(), || count += 1);
        assert_eq!(count, 7);
    }

    #[test]
    fn bottom_swim_keeps_the_column_endpoint_when_rise_leaves_water() {
        let start = Pos { x: 3, y: 5, z: 7 };
        let shallow = |p: Pos| (4..=5).contains(&p.y);
        let end = bottom_destination(start, 3, shallow);
        assert_eq!((end.x, end.y, end.z), (3, 6, 7));
        let end = bottom_destination(start, 1, shallow);
        assert_eq!(end.y, 5);
        let end = bottom_destination(start, 2, |_| true);
        assert_eq!(end.y, 4);
    }

    #[test]
    fn pressure_requires_all_ten_cells_to_be_water_or_solid() {
        assert!(has_clearance(|_| true));
        for gap in 0..10 {
            assert!(!has_clearance(|y| y != gap));
        }
    }

    #[test]
    fn air_reserve_and_slime_prevent_drowning() {
        let mut s = State::default();
        assert!(!s.air_tick(true));
        assert_eq!(s.air, 2000);
        for _ in 0..2019 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        assert_eq!(s.air, 0);
        for _ in 0..19 {
            assert!(!s.air_tick(false));
        }
        assert!(s.air_tick(false));
        s.slimed = true;
        assert!(!s.air_tick(false));
        assert_eq!(s.air, 2000);
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn state_roundtrips_scale_and_slime() {
        let mut s = State::default();
        assert!((0.75..=1.25).contains(&s.scale));
        s.slimed = true;
        s.depressurized = true;
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.scale, s.scale);
        assert!(restored.slimed && restored.depressurized);
    }
}
