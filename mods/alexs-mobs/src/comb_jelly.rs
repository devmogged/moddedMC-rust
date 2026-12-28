//! Comb jelly from Alex's Mobs 1.22.9 (EntityCombJelly).
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    content::{self, World, WorldExtension},
    effects,
    entities::{self, Entity, EntityChange},
    interaction::{self, ItemUse, ItemUseStagePhase, PreUseRay, UseMob, UseResult},
    items::{self, Item},
    mob_ai,
    mobs::{self, Mob, Spawn, SpawnCategory, SpawnCheck, SpawnLocation},
    player_swing,
    player_transactions::{self, SlotEdit},
};
use serde::{Deserialize, Serialize};

pub const KIND: &str = "alexsmobs:comb_jelly";
const BUCKET: &str = "alexsmobs:comb_jelly_bucket";
const JELLY: &str = "alexsmobs:rainbow_jelly";
const RAINBOW_DATA: &str = "alexsmobs:rainbow_type";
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

// EntityCombJelly.java:165-169 compares the fluid type to Fluids.WATER.
fn source_water_column(p: Pos, fluid_id: impl Fn(Pos) -> Option<String>) -> bool {
    fluid_id(p).as_deref() == Some("minecraft:water")
        && fluid_id(Pos { y: p.y + 1, ..p }).as_deref() == Some("minecraft:water")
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

const BUCKET_STATE: &str = "alexsmobs:comb_jelly";

fn bucket_released(mob: Entity<'_>) {
    if let Some(mut state) = super::fish_bucket::load::<State>(mob, BUCKET_STATE) {
        state.reset_transient();
        super::fish_bucket::save(mob, BUCKET_STATE, &state);
    }
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let world = content::require()?;
    world.require_extension(WorldExtension::Survival)?;
    world.require_extension(WorldExtension::SkyLight)?;
    world.require_extension(WorldExtension::RawBrightness)?;
    entities::require()?.require_extension(entities::EntitiesExtension::Movement)?;
    entities::require()?.require_extension(entities::EntitiesExtension::FluidDepths)?;
    entities::require()?.require_extension(entities::EntitiesExtension::PlayerInventory)?;
    player_transactions::require()?;
    player_swing::require()?;
    interaction::require()?.require_extension(interaction::InteractionExtension::BlockUse)?;
    mobs::require_physics()?;
    mobs::require_fish_buckets()?.require_preserved_data()?;
    mobs::require_loot()?.require_select_default()?;
    mobs::require_presentation()?;
    effects::require()?.require_mob_sounds()?;
    effects::require()?.require_particle_options()?;
    Ok(())
}

// ItemRainbowJelly.java:62-80; RainbowUtil.java:40-43.
fn rainbow_type(name: &str) -> i32 {
    let name = name.to_lowercase();
    if name.contains("nonbi") || name.contains("non-bi") {
        3
    } else if name.contains("trans") {
        2
    } else if name.contains("bi") {
        4
    } else if name.contains("asexual") || name.contains("ace") {
        5
    } else if name.contains("weezer") {
        6
    } else if name.contains("brazil") {
        7
    } else {
        1
    }
}

fn text_name(value: &fastnbt::Value) -> String {
    use fastnbt::Value;
    match value {
        Value::String(text) => text.clone(),
        Value::Compound(fields) => ["text", "extra"]
            .into_iter()
            .filter_map(|key| fields.get(key))
            .map(text_name)
            .collect(),
        Value::List(parts) => parts.iter().map(text_name).collect(),
        _ => String::new(),
    }
}

fn jelly_type(bytes: &[u8]) -> Option<i32> {
    use fastnbt::Value;
    let stack = fastnbt::from_bytes::<super::MobNbt>(bytes).ok()?;
    if stack.get("id") != Some(&Value::String(JELLY.into())) {
        return None;
    }
    let name = match stack.get("components") {
        Some(Value::Compound(fields)) => fields.get("minecraft:custom_name").map(text_name),
        _ => None,
    };
    Some(rainbow_type(name.as_deref().unwrap_or_default()))
}

fn read_rainbow(entity: Entity<'_>) -> i32 {
    use fastnbt::Value;
    entity
        .data(RAINBOW_DATA)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .and_then(|tag| match tag.get("Type") {
            Some(Value::Int(value)) => Some(*value),
            _ => None,
        })
        .unwrap_or(0)
}

fn set_rainbow(entity: Entity<'_>, kind: i32) -> bool {
    let data = super::MobNbt::from([("Type".into(), fastnbt::Value::Int(kind))]);
    fastnbt::to_bytes(&data).is_ok_and(|bytes| entity.set_data(RAINBOW_DATA, &bytes))
}

fn sponge_removes_rainbow(item: &str, kind: i32) -> bool {
    item == "minecraft:sponge" && kind > 0
}

fn wet_sponge() -> Option<Vec<u8>> {
    let wet = super::MobNbt::from([
        (
            "id".into(),
            fastnbt::Value::String("minecraft:wet_sponge".into()),
        ),
        ("count".into(), fastnbt::Value::Int(1)),
    ]);
    fastnbt::to_bytes(&wet).ok()
}

// ServerEvents.onUseItemAir: a miss washes the player, never a targeted block.
// Only an empty offhand may fall back to the selected main-hand stack.
pub(super) fn wash_self(ctx: &PreUseRay<'_>, held: Option<super::MobNbt>) -> Option<()> {
    if ctx.block.is_some() || (held.is_none() && ctx.main_hand) {
        return None;
    }
    let player = ctx.player;
    let kind = read_rainbow(player);
    if kind <= 0 {
        return None;
    }
    let slot = if ctx.main_hand || held.is_none() {
        player.player_selected_slot()?
    } else {
        40
    };
    let fallback;
    let (before, stack) = match held {
        Some(stack) => (ctx.stack_nbt, stack),
        None => {
            fallback = player.player_inventory_stack(slot)?;
            (fallback.as_slice(), fastnbt::from_bytes(&fallback).ok()?)
        }
    };
    let fastnbt::Value::String(id) = stack.get("id")? else {
        return None;
    };
    if !sponge_removes_rainbow(id, kind) {
        return None;
    }
    let mode = mobs::require().ok()?.game_mode(player)?;
    let remaining = super::pack2_items::debit_one(stack)?;
    let wet = wet_sponge()?;
    let tx = player_transactions::require().ok()?;
    let interaction = interaction::require().ok()?;
    let swing = player_swing::require().ok()?;
    let actor = player.as_player()?;
    if !(0..=2).contains(&mode) || !set_rainbow(player, 0) {
        return None;
    }
    // PreUseRay lends a snapshot, not a mutable hand. Debit the exact slot
    // before ordinary inventory insertion (or a loose wet sponge on overflow).
    let swap = |expected: &[u8], replacement: &[u8]| {
        tx.compare(
            ctx.world,
            player,
            &[SlotEdit {
                slot,
                expected,
                replacement,
            }],
            None,
        )
    };
    if mode != 1 && !swap(before, &remaining) {
        set_rainbow(player, kind);
        return None;
    }
    if !interaction.give(player, &wet) {
        if mode != 1 {
            swap(&remaining, before);
        }
        set_rainbow(player, kind);
        return None;
    }
    swing.swing(actor, true);
    Some(())
}

// ServerEvents.java:399-410: a dry sponge removes the effect and becomes wet.
pub(super) fn remove_rainbow(click: &mut UseMob<'_>) -> UseResult {
    let (Some(target), Some(_)) = (click.mob, click.player) else {
        return UseResult::Pass;
    };
    let Some(dry) = click.stack.read() else {
        return UseResult::Pass;
    };
    let Some(item) = super::pack2_items::item(&dry) else {
        return UseResult::Pass;
    };
    let kind = read_rainbow(target);
    if !sponge_removes_rainbow(&item, kind) {
        return UseResult::Pass;
    }
    let Some(bytes) = wet_sponge() else {
        return UseResult::Fail;
    };
    if !set_rainbow(target, 0) {
        return UseResult::Fail;
    }
    // 1.22.9 debits before insertion. If this was the only dry sponge,
    // the used slot can now take the wet one even in a full inventory.
    if !click.creative {
        click.stack.shrink(1);
    }
    if !click.give(&bytes) {
        if !click.creative {
            click.stack.write(&dry);
        }
        set_rainbow(target, kind);
        return UseResult::Fail;
    }
    UseResult::Success
}

// ItemRainbowJelly.java:24-42. Save the type before acknowledging or debiting.
pub(super) fn apply_jelly(click: &mut UseMob<'_>) -> UseResult {
    let (Some(target), Some(_)) = (click.mob, click.player) else {
        return UseResult::Pass;
    };
    let Some(kind) = click.stack.read().as_deref().and_then(jelly_type) else {
        return UseResult::Pass;
    };
    if read_rainbow(target) == kind {
        return UseResult::Pass;
    }
    if !set_rainbow(target, kind) {
        return UseResult::Fail;
    }
    if let (Ok(fx), Some(view)) = (effects::require(), target.view()) {
        let mut at = view.position;
        at[1] += 0.5;
        fx.particles_with_options(
            click.world,
            "minecraft:item",
            at,
            [0.3, 0.25, 0.3],
            0.02,
            6 + super::random(3) as u32,
            effects::ParticleOption::Item("minecraft:glow_ink_sac"),
            None,
        );
        fx.emit_game_event(
            click.world,
            "minecraft:item_interact_start",
            view.position,
            Some(target.id()),
        );
        fx.play_sound(
            click.world,
            view.position,
            "minecraft:entity.slime.squish_small",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
    if !click.creative {
        click.stack.shrink(1);
    }
    UseResult::Success
}

// ItemRainbowJelly.java:45-47. Native food components own the consumption.
pub(super) fn finish_jelly(ctx: &ItemUse<'_, ItemUseStagePhase>) {
    if ctx.item == JELLY
        && ctx.phase == ItemUseStagePhase::Finish
        && let Some(player) = ctx.player
        && let Some(kind) = ctx.stack.read().as_deref().and_then(jelly_type)
    {
        set_rainbow(player, kind);
    }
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
    super::fish_bucket::register_cod_carrier(reg, BUCKET, "Bucket of Comb Jelly")?;
    let buckets = mobs::require_fish_buckets().map_err(missing)?;
    buckets.bind(reg, BUCKET, KIND)?;
    buckets.preserve_data(reg, BUCKET, BUCKET_STATE, bucket_released)?;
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
    // shortcut: rendering the saved rainbow type needs client presentation support.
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
    // Original audio assets are withheld, but use the released sound event ID.
    effects::require().map_err(missing)?.mob_sounds(
        reg,
        KIND,
        "",
        "alexsmobs:comb_jelly_hurt",
        "alexsmobs:comb_jelly_hurt",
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

    fn reset_transient(&mut self) {
        self.pitch = 0.;
        self.land_progress = 0;
        self.target = None;
    }
}

fn delta(from: [f64; 3], to: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|i| to[i] - from[i])
}

fn squared(v: [f64; 3]) -> f64 {
    v.iter().map(|x| x * x).sum()
}

fn center(p: Pos) -> [f64; 3] {
    p.center()
}

fn turn(yaw: f32, target: f32) -> f32 {
    let difference = (target - yaw + 180.).rem_euclid(360.) - 180.;
    let yaw = yaw + difference.clamp(-1., 1.);
    if yaw < 0. {
        yaw + 360.
    } else if yaw > 360. {
        yaw - 360.
    } else {
        yaw
    }
}

fn shallow_water(
    depths: Option<[f64; 2]>,
    height: Option<f64>,
    fallback: impl FnOnce() -> bool,
) -> bool {
    match (depths, height) {
        (Some([water, _]), Some(height))
            if water.is_finite() && water >= 0.0 && height.is_finite() && height > 0.0 =>
        {
            water < height
        }
        _ => fallback(),
    }
}

fn swim_motion(
    mut motion: [f64; 3],
    target: Option<[f64; 3]>,
    shallow: bool,
    horizontal_collision: Option<bool>,
    pitch: f32,
) -> ([f64; 3], f32) {
    // EntityCombJelly.travel already applied drag. Only add the new tick impulses here.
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
    if horizontal_collision == Some(true) {
        motion[1] += f64::from(0.2_f32);
    }
    (motion, pitch - pitch.clamp(-0.5, 0.5))
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(m), Some(v)) = (mobs::require(), mob.view()) else {
        return;
    };
    let mut s: State = super::fish_bucket::load(mob, BUCKET_STATE).unwrap_or_else(|| {
        State::new(
            super::random(3) as usize,
            super::random(1 << 24) as f32 / (1 << 24) as f32,
        )
    });
    if mob.age() == Some(1) {
        // Java saves only variant and scale; motion target and presentation
        // progress are transient fields.
        s.reset_transient();
    }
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
            if source_water_column(q, |pos| world.fluid_id(pos)) {
                s.target = Some(center(q));
            }
        }
        // Prefer native water depth and current body height when both are valid.
        // Preserve the legacy point-fluid fallback when either is unavailable.
        let height = mob.body().map(|body| body.max[1] - body.min[1]);
        let shallow = shallow_water(mob.fluid_depths(), height, || {
            let top = Pos {
                y: (v.position[1] + 0.8).floor() as i32,
                ..p
            };
            !water(world, p) || !water(world, top)
        });
        if shallow {
            s.target = None;
        }
        let target = s.target.map(|at| delta(v.position, at));
        // EntityCombJelly.tick lifts the jelly on horizontal contact, not floor contact.
        let (motion, pitch) = swim_motion(
            v.motion,
            target,
            shallow,
            mob.horizontal_collision(),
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
            if wet { "swim" } else { "land" },
            VARIANTS[s.variant.min(2)],
        );
        let mut root = mobs::MobPart::new("root");
        let mut stripe_root = mobs::MobPart::new("stripe_root");
        let scale = if s.scale.is_finite() && s.scale > 0. && s.scale <= 16. {
            s.scale
        } else {
            1.
        };
        root.scale = [scale; 3];
        stripe_root.scale = root.scale;
        let land = f32::from(s.land_progress.min(5));
        let mut body = mobs::MobPart::new("body");
        body.rotation = [
            s.pitch.to_radians() * (1. - land * 0.2),
            0.,
            land * 0.2 * std::f32::consts::FRAC_PI_2,
        ];
        body.translation = [land, land * 1.85 + (s.pitch * 0.07).abs(), 0.];
        if !wet {
            body.scale = [0.95 - 0.1 * land, 1.05, 0.95];
        }
        let mut stripe_body = mobs::MobPart::new("stripe_body");
        stripe_body.rotation = body.rotation;
        stripe_body.translation = body.translation;
        stripe_body.scale = body.scale;
        presentation.set_parts(world, mob, &[root, stripe_root, body, stripe_body]);
    }
    super::fish_bucket::save(mob, BUCKET_STATE, &s);
}

#[cfg(test)]
mod tests {
    use super::swim_motion;

    #[test]
    fn only_affirmative_horizontal_contact_adds_the_lift() {
        // The draft travel_override applies [0.9, 0.6, 0.9] before these tick impulses.
        let motion = [0.2, 0.5, -0.4];
        let after_travel = [motion[0] * 0.9, motion[1] * 0.6, motion[2] * 0.9];
        let (free, pitch) = swim_motion(after_travel, None, false, Some(false), 0.);
        assert_eq!(free, after_travel);
        assert_eq!(
            swim_motion(after_travel, None, false, None, 0.),
            (free, pitch)
        );
        let (wall, wall_pitch) = swim_motion(after_travel, None, false, Some(true), 0.);
        assert_eq!(wall, [free[0], free[1] + f64::from(0.2_f32), free[2]]);
        assert_eq!(wall_pitch, pitch);
        let (surface, _) = swim_motion(after_travel, Some([1., 0., 0.]), true, Some(false), 0.);
        assert_eq!(surface, [free[0], free[1] - 0.02, free[2]]);
    }

    #[test]
    fn a_sheet_of_water_sinks_the_jelly_but_only_a_wall_lifts_it() {
        let after_travel = [0.09, 0., 0.];
        let (free, _) = swim_motion(after_travel, None, false, Some(false), 0.);
        assert_eq!(free, after_travel);
        let (surface, _) = swim_motion(after_travel, Some([1., 0., 0.]), true, Some(false), 0.);
        assert_eq!(surface, [0.09, -0.02, 0.]);
        let (wall, _) = swim_motion(after_travel, None, false, Some(true), 0.);
        assert_eq!(wall, [0.09, f64::from(0.2_f32), 0.]);
    }
}

#[cfg(test)]
mod shallow_water_tests {
    use super::shallow_water;

    #[test]
    fn valid_native_water_depth_is_authoritative_and_strict() {
        for (depths, height, expected) in [
            ([0.0, 4.0], 0.8, true),
            ([0.4, 0.0], 0.8, true),
            ([0.8, 0.0], 0.8, false),
            ([1.2, 0.0], 0.8, false),
            ([0.4, f64::NAN], 0.3, false),
        ] {
            assert_eq!(
                shallow_water(Some(depths), Some(height), || {
                    panic!("valid water depth and height must not read point fluids")
                }),
                expected
            );
        }
    }

    #[test]
    fn unavailable_or_invalid_water_readings_use_exact_fallback() {
        for (depths, height) in [
            (None, Some(0.8)),
            (Some([0.4, 0.0]), None),
            (Some([-0.1, 0.0]), Some(0.8)),
            (Some([f64::NAN, 0.0]), Some(0.8)),
            (Some([f64::INFINITY, 0.0]), Some(0.8)),
            (Some([0.4, 0.0]), Some(0.0)),
            (Some([0.4, 0.0]), Some(-0.8)),
            (Some([0.4, 0.0]), Some(f64::NAN)),
            (Some([0.4, 0.0]), Some(f64::INFINITY)),
        ] {
            for expected in [false, true] {
                let mut calls = 0;
                assert_eq!(
                    shallow_water(depths, height, || {
                        calls += 1;
                        expected
                    }),
                    expected
                );
                assert_eq!(calls, 1);
            }
        }
    }
}
