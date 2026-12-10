//! Short-lived, nonpersistent item display effects. The companion owns rendering.
use crate::visuals::{DISPLAYS, display_tick};
use fastnbt::Value;
use moddedmc_api::{
    RegistrationError, Registry,
    content::World,
    entities::Entity,
    items::{Item, Items},
    stacks::ItemDisplay,
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const MAGMA: &str = "saintsdragons:ignivorus_magma_pillar_display";
pub const AMETHYST: &str = "saintsdragons:amethyst_pillar_display";
const ARC: &str = "saintsdragons:lightning_arc_display";
pub const FIREBALL: &str = "saintsdragons:cindervane_fireball_display";
pub const IGNIVORUS_FIREBALL_1: &str = "saintsdragons:ignivorus_fireball_1_display";
pub const IGNIVORUS_FIREBALL_2: &str = "saintsdragons:ignivorus_fireball_2_display";
pub const IGNIVORUS_FIREBALL_3: &str = "saintsdragons:ignivorus_fireball_3_display";
pub const POISON_ORB: &str = "saintsdragons:volitans_poison_orb_display";
pub const SPINE: &str = "saintsdragons:volitans_spine_display";
pub const VENOM_ARROW: &str = "saintsdragons:arrow_of_venom_display";

pub fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for id in [
        MAGMA,
        AMETHYST,
        ARC,
        FIREBALL,
        IGNIVORUS_FIREBALL_1,
        IGNIVORUS_FIREBALL_2,
        IGNIVORUS_FIREBALL_3,
        POISON_ORB,
        SPINE,
        VENOM_ARROW,
    ] {
        items.add_item(
            registry,
            &Item {
                id,
                model: if id == ARC {
                    "saintsdragons:item/vfx_textures"
                } else {
                    "minecraft:item/paper"
                },
                display_name: "Visual Effect",
                carrier: "minecraft:paper",
            },
        )?;
    }
    Ok(())
}

pub(crate) fn stack(id: &str, data: HashMap<String, Value>) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.to_owned())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(data),
            )])),
        ),
    ]))
    .expect("effect stack has fixed NBT fields")
}

fn display(position: [f64; 3], yaw: f32) -> ItemDisplay {
    let half = -yaw.to_radians() * 0.5;
    ItemDisplay {
        position,
        rotation: [0.0, half.sin(), 0.0, half.cos()],
        scale: 1.0,
        context: 0,
        interpolation: 0,
    }
}

fn pillar_stack(id: &str, clip: &str) -> Vec<u8> {
    stack(
        id,
        HashMap::from([(
            "moddedmc:rig_clip".to_owned(),
            Value::String(clip.to_owned()),
        )]),
    )
}

pub fn pillar(
    world: World<'_>,
    id: &str,
    clip: &str,
    position: [f64; 3],
    yaw: f32,
    scale: f32,
) -> Option<i32> {
    DISPLAYS.get()?.spawn_item(
        world,
        &pillar_stack(id, clip),
        &ItemDisplay {
            scale,
            ..display(position, yaw)
        },
    )
}

pub fn pillar_clip(world: World<'_>, display: i32, id: &str, clip: &str) {
    if let Some(displays) = DISPLAYS.get() {
        displays.set_item(world, display, &pillar_stack(id, clip));
    }
}

pub fn remove(world: World<'_>, id: i32) {
    if let Some(displays) = DISPLAYS.get() {
        displays.remove(world, id);
    }
}

/// Keep a release model attached to a simulated projectile. A short lease
/// removes the display even if its owner unloads or the projectile is discarded.
pub fn projectile(
    world: World<'_>,
    handle: &mut Option<i32>,
    model: &str,
    position: [f64; 3],
    velocity: [f64; 3],
    scale: f32,
) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let yaw = (-velocity[0]).atan2(velocity[2]) as f32;
    let pitch = (-velocity[1]).atan2(velocity[0].hypot(velocity[2])) as f32;
    let (sy, cy) = (-yaw * 0.5).sin_cos();
    let (sp, cp) = (pitch * 0.5).sin_cos();
    let frame = ItemDisplay {
        position,
        rotation: [cy * sp, sy * cp, -sy * sp, cy * cp],
        scale,
        context: 0,
        interpolation: 1,
    };
    let mut leases = ARCS.lock().unwrap_or_else(|e| e.into_inner());
    let active = leases.entry(dimension).or_default();
    if let Some(id) = *handle
        && let Some(entry) = active.iter_mut().find(|entry| entry.0 == id)
        && displays.update(world, id, &frame)
    {
        entry.1 = display_tick(world) + 2;
        return;
    }
    *handle = displays.spawn_item(world, &stack(model, HashMap::new()), &frame);
    if let Some(id) = *handle {
        active.push((id, display_tick(world) + 2));
    }
}

// RaevyxGroundRendTrailRenderer.renderLayer: scale, width, jitter, RGBA.
const RED: [[f32; 7]; 3] = [
    [1.0, 0.17, 0.020, 0.36, 0.01, 0.025, 0.52],
    [0.72, 0.11, 0.013, 1.0, 0.035, 0.085, 0.72],
    [0.38, 0.065, 0.007, 1.0, 0.78, 0.82, 0.92],
];
const BLUE: [[f32; 7]; 3] = [
    [1.0, 0.18, 0.012, 0.45, 0.45, 0.50, 0.26],
    [0.74, 0.12, 0.008, 0.66, 0.77, 0.98, 0.31],
    [0.46, 0.07, 0.004, 0.96, 0.98, 1.0, 0.36],
];

fn arc_stack(delta: [f64; 3], blood: bool, lifetime: i32, seed: i32, scale: f32) -> Vec<u8> {
    let layers = if blood { RED } else { BLUE }
        .into_iter()
        .map(|layer| Value::List(layer.into_iter().map(Value::Float).collect()))
        .collect();
    stack(
        ARC,
        HashMap::from([(
            "moddedmc:arc".to_owned(),
            Value::Compound(HashMap::from([
                ("x".to_owned(), Value::Float(delta[0] as f32)),
                ("y".to_owned(), Value::Float(delta[1] as f32)),
                ("z".to_owned(), Value::Float(delta[2] as f32)),
                ("lifetime".to_owned(), Value::Int(lifetime)),
                ("seed".to_owned(), Value::Int(seed)),
                ("scale".to_owned(), Value::Float(scale)),
                ("grow".to_owned(), Value::Byte(i8::from(blood))),
                ("layers".to_owned(), Value::List(layers)),
            ])),
        )]),
    )
}

type Active = HashMap<&'static str, Vec<(i32, u64)>>;
static ARCS: LazyLock<Mutex<Active>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// DragonWaterSplashEntity: a fixed 12-tick, oriented four-frame water wake.
pub(crate) fn water_wake(world: World<'_>, at: [f64; 3], yaw: f32, scale: f32) -> bool {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return false;
    };
    let item = stack(
        ARC,
        HashMap::from([(
            "moddedmc:water_wake".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(
                        "saintsdragons:textures/particle/shared/water/watersplash/watersplash"
                            .to_owned(),
                    ),
                ),
                ("yaw".to_owned(), Value::Float(yaw)),
                ("scale".to_owned(), Value::Float(scale)),
            ])),
        )]),
    );
    let Some(id) = displays.spawn_item(world, &item, &display(at, 0.0)) else {
        return false;
    };
    ARCS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(dimension)
        .or_default()
        .push((id, display_tick(world) + 12));
    true
}

/// SonicRingData: a stationary, oriented textured quad with a 16-tick life.
pub fn sonic_ring(world: World<'_>, origin: [f64; 3], yaw: f64, pitch: f64, scale: f64) -> bool {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return false;
    };
    let item = stack(
        ARC,
        HashMap::from([(
            "moddedmc:oriented_ring".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(
                        "saintsdragons:textures/particle/shared/rings/sonic_ring.png".to_owned(),
                    ),
                ),
                ("yaw".to_owned(), Value::Float(yaw as f32)),
                ("pitch".to_owned(), Value::Float(pitch as f32)),
                ("scale".to_owned(), Value::Float(scale as f32)),
                ("lifetime".to_owned(), Value::Int(16)),
            ])),
        )]),
    );
    let Some(id) = displays.spawn_item(world, &item, &display(origin, 0.0)) else {
        return false;
    };
    ARCS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(dimension)
        .or_default()
        .push((id, display_tick(world) + 16));
    true
}

#[derive(Clone, Copy)]
struct Ribbon {
    texture: &'static str,
    frames: i32,
    width: f32,
    alpha: f32,
    repeats: i32,
    color: [f32; 3],
    /// Scroll cycles per tick, beam-end fade fraction, tile overlap fraction.
    scroll: [f32; 3],
}

fn ribbon_stack(
    delta: [f64; 3],
    lifetime: i32,
    flat: bool,
    source: i32,
    styles: &[Ribbon],
) -> Vec<u8> {
    let layers = styles
        .iter()
        .map(|style| {
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(format!("saintsdragons:textures/particle/{}", style.texture)),
                ),
                ("frames".to_owned(), Value::Int(style.frames)),
                ("width".to_owned(), Value::Float(style.width)),
                ("alpha".to_owned(), Value::Float(style.alpha)),
                ("repeats".to_owned(), Value::Int(style.repeats)),
                ("r".to_owned(), Value::Float(style.color[0])),
                ("g".to_owned(), Value::Float(style.color[1])),
                ("b".to_owned(), Value::Float(style.color[2])),
                ("scroll".to_owned(), Value::Float(style.scroll[0])),
                ("edge_fade".to_owned(), Value::Float(style.scroll[1])),
                ("overlap".to_owned(), Value::Float(style.scroll[2])),
            ]))
        })
        .collect();
    stack(
        ARC,
        HashMap::from([(
            "moddedmc:ribbon".to_owned(),
            Value::Compound(HashMap::from([
                ("x".to_owned(), Value::Float(delta[0] as f32)),
                ("y".to_owned(), Value::Float(delta[1] as f32)),
                ("z".to_owned(), Value::Float(delta[2] as f32)),
                ("lifetime".to_owned(), Value::Int(lifetime)),
                ("flat".to_owned(), Value::Byte(i8::from(flat))),
                ("source".to_owned(), Value::Int(source)),
                ("layers".to_owned(), Value::List(layers)),
            ])),
        )]),
    )
}

fn ribbon(
    world: World<'_>,
    from: [f64; 3],
    to: [f64; 3],
    lifetime: i32,
    flat: bool,
    source: i32,
    styles: &[Ribbon],
) {
    let delta = std::array::from_fn(|i| to[i] - from[i]);
    if delta.iter().map(|v| v * v).sum::<f64>() < 1.0e-6 {
        return;
    }
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let midpoint = std::array::from_fn(|i| (from[i] + to[i]) * 0.5);
    if let Some(id) = displays.spawn_item(
        world,
        &ribbon_stack(delta, lifetime, flat, source, styles),
        &display(midpoint, 0.0),
    ) {
        ARCS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .push((id, display_tick(world) + lifetime as u64));
    }
}

/// The released particle is centered at the snapped damage actor, with no extra Y offset.
pub fn fissure_decal(world: World<'_>, at: [f64; 3], yaw: f32, radius: f32, duration: u32) {
    ground_decal(
        world,
        at,
        yaw,
        radius,
        duration,
        "saintsdragons:textures/particle/shared/ground/ground_crack_fissure.png",
        true,
    );
}

pub fn ground_crack(world: World<'_>, at: [f64; 3], yaw: f32) {
    ground_decal(
        world,
        [at[0], at[1] + 0.002, at[2]],
        yaw,
        7.0,
        34,
        "saintsdragons:textures/particle/shared/ground/ground_crack.png",
        false,
    );
}

pub fn volitans_impact_ground(world: World<'_>, at: [f64; 3], yaw: f32) {
    ground_crack(world, at, yaw);
    impact_ring(world, at, 1.0);
}

const IMPACT_RING_DURATION: u64 = 16;

fn impact_ring_stack(visual_scale: f32) -> Vec<u8> {
    let scale = visual_scale.max(0.05);
    stack(
        ARC,
        HashMap::from([(
            "moddedmc:impact".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(
                        "saintsdragons:textures/particle/shared/rings/impact_ring/impact_ring"
                            .to_owned(),
                    ),
                ),
                ("size".to_owned(), Value::Float(4.6 * 8.0 * scale)),
                ("start_radius".to_owned(), Value::Float(0.8 * 8.0 * scale)),
                ("frames".to_owned(), Value::Int(4)),
                ("ticks_per_frame".to_owned(), Value::Float(4.0)),
                ("flat".to_owned(), Value::Byte(1)),
                ("quadratic_fade".to_owned(), Value::Byte(1)),
            ])),
        )]),
    )
}

/// ImpactRingEntity: a horizontal, four-frame expanding quad with a 16-tick life.
pub fn impact_ring(world: World<'_>, at: [f64; 3], visual_scale: f32) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let mut position = above(at, 0.12);
    let start = crate::flight::cell(above(at, 0.5));
    for dy in 0..7 {
        let pos = moddedmc_api::Pos {
            y: start.y - dy,
            ..start
        };
        let Some(shape) = world.collision_shape(pos) else {
            break;
        };
        if let Some(top) = shape.iter().map(|b| b.max[1]).reduce(f64::max) {
            position[1] = f64::from(pos.y) + top + 0.002;
            break;
        }
    }
    if let Some(id) = displays.spawn_item(
        world,
        &impact_ring_stack(visual_scale),
        &display(position, 0.0),
    ) {
        ARCS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .push((id, display_tick(world) + IMPACT_RING_DURATION));
    }
}

fn ground_decal(
    world: World<'_>,
    at: [f64; 3],
    yaw: f32,
    radius: f32,
    duration: u32,
    texture: &str,
    fissure: bool,
) {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let data = stack(
        ARC,
        HashMap::from([(
            "moddedmc:decal".to_owned(),
            Value::Compound(HashMap::from([
                ("texture".to_owned(), Value::String(texture.to_owned())),
                ("yaw".to_owned(), Value::Float(yaw)),
                ("radius".to_owned(), Value::Float(radius)),
                ("lifetime".to_owned(), Value::Int(duration as i32)),
                (
                    "y_offset".to_owned(),
                    Value::Float(if fissure { 0.0 } else { 0.005 }),
                ),
                (
                    "growth_start".to_owned(),
                    Value::Float(if fissure { 0.72 } else { 4.0 / 7.0 }),
                ),
                ("quadratic_fade".to_owned(), Value::Byte(i8::from(!fissure))),
            ])),
        )]),
    );
    if let Some(id) = displays.spawn_item(world, &data, &display(at, 0.0)) {
        ARCS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .push((id, display_tick(world) + u64::from(duration)));
    }
}

/// Released CindervaneFireImpactParticle parameters (half-size, frames, ticks/frame).
fn impact_layer(
    world: World<'_>,
    at: [f64; 3],
    texture: &str,
    size: f32,
    frames: i32,
    ticks_per_frame: f32,
    style: (bool, bool),
) {
    let (flat, orange) = style;
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let duration = (frames as f32 * ticks_per_frame).ceil() as i32;
    let data = stack(
        ARC,
        HashMap::from([(
            "moddedmc:impact".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(format!("saintsdragons:textures/particle/{texture}")),
                ),
                ("size".to_owned(), Value::Float(size)),
                ("frames".to_owned(), Value::Int(frames)),
                ("ticks_per_frame".to_owned(), Value::Float(ticks_per_frame)),
                ("flat".to_owned(), Value::Byte(i8::from(flat))),
                ("orange".to_owned(), Value::Byte(i8::from(orange))),
            ])),
        )]),
    );
    if let Some(id) = displays.spawn_item(world, &data, &display(at, 0.0)) {
        ARCS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .push((id, display_tick(world) + duration as u64));
    }
}

const FIRE_EXPLOSION: &str = "shared/explosions/fire_explosion/fire_explosion";
/// RaevyxLightningStormData: eight stationary, full-bright frames at a fixed size.
pub fn storm_particle(world: World<'_>, at: [f64; 3], size: f32) -> bool {
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return false;
    };
    let data = stack(
        ARC,
        HashMap::from([(
            "moddedmc:impact".to_owned(),
            Value::Compound(HashMap::from([
                (
                    "texture".to_owned(),
                    Value::String(
                        "saintsdragons:textures/particle/raevyx/default/lightning_storm_"
                            .to_owned(),
                    ),
                ),
                ("size".to_owned(), Value::Float(size)),
                ("frames".to_owned(), Value::Int(8)),
                ("ticks_per_frame".to_owned(), Value::Float(1.0)),
                ("fixed_billboard".to_owned(), Value::Byte(1)),
            ])),
        )]),
    );
    let Some(id) = displays.spawn_item(world, &data, &display(at, 0.0)) else {
        return false;
    };
    ARCS.lock()
        .unwrap_or_else(|e| e.into_inner())
        .entry(dimension)
        .or_default()
        .push((id, display_tick(world) + 8));
    true
}

const SMALL_EXPLOSION: &str = "shared/explosions/smaller_fire_explosion/smaller_fire_explosion";
const GROUND_IMPACT: &str = "shared/explosions/fire_ground_impact/fire_ground_impact";
const CIRCLE: &str = "shared/rings/circle_thinning/circle_thinning";

fn skyfall_ring_stack(age: u32) -> Vec<u8> {
    stack(
        ARC,
        HashMap::from([(
            "moddedmc:impact".to_owned(),
            Value::Compound(HashMap::from([
                ("texture".to_owned(), Value::String("saintsdragons:textures/particle/shared/explosions/sharp_impact/sharp_impact".to_owned())),
                ("size".to_owned(), Value::Float(80.0)),
                ("frames".to_owned(), Value::Int(8)),
                ("ticks_per_frame".to_owned(), Value::Float(2.5)),
                ("flat".to_owned(), Value::Byte(1)),
                ("linear_growth".to_owned(), Value::Byte(1)),
                ("initial_age".to_owned(), Value::Int(age as i32)),
            ])),
        )]),
    )
}

/// Ground-only expanding Skyfall ring. The saved actor controls its lifetime.
pub(crate) fn skyfall_ring(world: World<'_>, at: [f64; 3], age: u32) -> Option<i32> {
    let data = skyfall_ring_stack(age);
    DISPLAYS
        .get()?
        .spawn_item(world, &data, &display(above(at, 0.1), 0.0))
}

fn above(at: [f64; 3], height: f64) -> [f64; 3] {
    [at[0], at[1] + height, at[2]]
}

fn impact_visible(impact: [f64; 3], viewer: [f64; 3], range: f64) -> bool {
    impact
        .into_iter()
        .zip(viewer)
        .map(|(a, b)| (a - b).powi(2))
        .sum::<f64>()
        <= range * range
}

fn impact_ember_velocity(random: [f64; 3]) -> [f64; 3] {
    let angle = random[0] * std::f64::consts::TAU;
    let rise = 0.1 + random[1] * 0.75;
    let horizontal = (1.0 - rise * rise).sqrt();
    let speed = 0.22 + random[2] * 0.28;
    [
        angle.cos() * horizontal * speed,
        rise * speed,
        angle.sin() * horizontal * speed,
    ]
}

#[derive(Clone, Copy)]
struct ImpactEmbers {
    count: u32,
    height: f64,
    spread: [f64; 3],
    forced: bool,
}

const FIREBALL_EMBERS: ImpactEmbers = ImpactEmbers {
    count: 24,
    height: 0.4,
    spread: [0.12, 0.08, 0.12],
    forced: true,
};
const CRASH_EMBERS: ImpactEmbers = ImpactEmbers {
    count: 64,
    height: 0.8,
    spread: [1.5, 0.4, 1.5],
    forced: true,
};
// IgnivorusMagmaPillarEntity.spawnImpactEffects uses normal particle range.
const MAGMA_PILLAR_EMBERS: ImpactEmbers = ImpactEmbers {
    count: 64,
    height: 0.75,
    spread: [0.35, 0.22, 0.35],
    forced: false,
};

// IgnivorusFireballEntity.java:288-308,333-349 uses the same emitter.
fn ignivorus_embers(scale: f32) -> Option<ImpactEmbers> {
    if scale >= 8.0 {
        None
    } else if scale > 4.01 {
        Some(ImpactEmbers {
            count: 72,
            height: 0.9,
            spread: [0.3, 0.18, 0.3],
            forced: true,
        })
    } else {
        Some(ImpactEmbers {
            count: 48,
            height: 0.6,
            spread: [0.18, 0.12, 0.18],
            forced: true,
        })
    }
}

impl ImpactEmbers {
    fn position(self, impact: [f64; 3], gaussian: [f64; 3]) -> [f64; 3] {
        let origin = above(impact, self.height);
        std::array::from_fn(|i| origin[i] + self.spread[i] * gaussian[i])
    }

    fn visible_to(self, impact: [f64; 3], viewer: [f64; 3]) -> bool {
        if self.forced {
            impact_visible(impact, viewer, 256.0)
        } else {
            impact_visible(above(impact, self.height), viewer, 32.0)
        }
    }
}

/// The release's impact emitter chooses its own outward/upward velocity for
/// each particle independently of the packet's zero speed.
fn impact_embers(world: World<'_>, at: [f64; 3], burst: ImpactEmbers) {
    let (Some(effects), Some(entities)) = (crate::EFFECTS.get(), crate::ENTITIES.get()) else {
        return;
    };
    // Let the companion sample and render the released emitter from one burst packet.
    if cfg!(feature = "original-assets")
        && effects.custom_particles(
            world,
            "saintsdragons:cindervane_impact_emitter",
            above(at, burst.height),
            burst.spread,
            0.0,
            burst.count,
            if burst.forced { 256.0 } else { 32.0 },
        )
    {
        return;
    }
    let viewers: Vec<_> = entities
        .players(world)
        .into_iter()
        .filter(|id| {
            entities
                .with_entity(world, *id, |player| {
                    player
                        .view()
                        .is_some_and(|view| burst.visible_to(at, view.position))
                })
                .unwrap_or(false)
        })
        .collect();
    if viewers.is_empty() {
        return;
    }
    let random = || (crate::ai::random(1 << 24) as f64 + 0.5) / f64::from(1 << 24);
    let gaussian = || (-2.0 * random().ln()).sqrt() * (std::f64::consts::TAU * random()).cos();
    for _ in 0..burst.count {
        let position = burst.position(at, std::array::from_fn(|_| gaussian()));
        let velocity = impact_ember_velocity(std::array::from_fn(|_| random()));
        for &viewer in &viewers {
            effects.particles_with_options(
                world,
                "minecraft:small_flame",
                position,
                velocity,
                1.0,
                0,
                moddedmc_api::effects::ParticleOption::None,
                Some(viewer),
            );
        }
    }
}

/// CindervaneFireballEntity.spawnImpactEffects: two airborne sprites and a
/// separate ground sprite only if the downward collision ray hits.
pub fn cindervane_fireball_impact(world: World<'_>, at: [f64; 3], source: i32) {
    impact_layer(
        world,
        above(at, 1.2),
        FIRE_EXPLOSION,
        4.375,
        7,
        1.0,
        (false, false),
    );
    impact_layer(
        world,
        above(at, 0.6),
        SMALL_EXPLOSION,
        2.75,
        5,
        1.0,
        (false, false),
    );
    if let Some(ground) = impact_ground(world, at, 0.5, 6.0, source) {
        impact_layer(
            world,
            above(ground, 0.04),
            GROUND_IMPACT,
            6.75,
            6,
            2.0,
            (true, false),
        );
    }
    impact_embers(world, at, FIREBALL_EMBERS);
}

fn impact_ground(
    world: World<'_>,
    at: [f64; 3],
    top: f64,
    depth: f64,
    except: i32,
) -> Option<[f64; 3]> {
    // Recover the exact vertical hit from the collision boxes of the hit block.
    let (block, _) = world.raycast(above(at, top), above(at, -depth), Some(except))?;
    let block = block?;
    let base = [f64::from(block.x), f64::from(block.y), f64::from(block.z)];
    let shape = world.collision_shape(block)?;
    impact_surface(&shape, at, base, top, depth)
}

fn impact_surface(
    shape: &[moddedmc_api::abi::CollisionBox],
    at: [f64; 3],
    base: [f64; 3],
    top: f64,
    depth: f64,
) -> Option<[f64; 3]> {
    let local = [at[0] - base[0], at[1] - base[1], at[2] - base[2]];
    let height = impact_height(shape, local, top, depth)?;
    Some([at[0], base[1] + height, at[2]])
}

fn impact_height(
    shape: &[moddedmc_api::abi::CollisionBox],
    at: [f64; 3],
    top: f64,
    depth: f64,
) -> Option<f64> {
    let start = at[1] + top;
    let end = at[1] - depth;
    shape
        .iter()
        .filter(|b| {
            (b.min[0]..=b.max[0]).contains(&at[0])
                && (b.min[2]..=b.max[2]).contains(&at[2])
                && b.min[1] <= start
                && b.max[1] >= end
        })
        .map(|b| b.max[1].min(start))
        .reduce(f64::max)
}

#[test]
fn ground_impact_uses_collision_surface_at_hit_position() {
    use moddedmc_api::abi::CollisionBox;
    let stairs = [
        CollisionBox {
            min: [0.0; 3],
            max: [1.0, 0.5, 1.0],
        },
        CollisionBox {
            min: [0.5, 0.5, 0.0],
            max: [1.0; 3],
        },
    ];
    assert_eq!(
        impact_height(&stairs, [0.25, 2.0, 0.5], 0.5, 6.0),
        Some(0.5)
    );
    assert_eq!(
        impact_height(&stairs, [0.75, 2.0, 0.5], 0.5, 6.0),
        Some(1.0)
    );
    assert_eq!(impact_height(&stairs, [0.25, 2.0, 0.5], 0.5, 1.0), None);
}

#[test]
fn crash_ground_layers_require_a_collider_surface() {
    // Cindervane.java:1340-1358 emits ground layers only at the collider hit.
    let base = [-4.0, 10.0, -2.0];
    let impact = [-3.75, 12.0, -1.5];
    let slab = [moddedmc_api::abi::CollisionBox {
        min: [0.0; 3],
        max: [1.0, 0.5, 1.0],
    }];
    assert_eq!(
        impact_surface(&slab, impact, base, 1.0, 16.0),
        Some([-3.75, 10.5, -1.5])
    );
    assert_eq!(impact_surface(&[], impact, base, 1.0, 16.0), None);
    assert_eq!(impact_surface(&slab, impact, base, 1.0, 1.0), None);
}

pub fn cindervane_crash(world: World<'_>, at: [f64; 3], source: i32) {
    let ground = impact_ground(world, at, 1.0, 16.0, source);
    impact_layer(
        world,
        above(at, 3.1),
        "shared/explosions/splatter_orange/splatter_orange",
        10.0,
        10,
        1.0,
        (false, false),
    );
    impact_layer(
        world,
        above(at, 3.0),
        FIRE_EXPLOSION,
        9.0,
        7,
        1.5,
        (false, false),
    );
    impact_embers(world, at, CRASH_EMBERS);
    if let Some(ground) = ground {
        impact_layer(
            world,
            above(ground, 0.04),
            GROUND_IMPACT,
            12.0,
            6,
            2.0,
            (true, false),
        );
        impact_layer(
            world,
            above(ground, 0.07),
            CIRCLE,
            13.0,
            12,
            0.75,
            (true, true),
        );
    }
}

pub(crate) fn magma_pillar_impact(world: World<'_>, at: [f64; 3], scale: f32) {
    // shortcut: impact displays preserve release frames, timings and placement,
    // but use the companion's common size/fade curve instead of each Java provider.
    impact_layer(
        world,
        above(at, 0.02),
        GROUND_IMPACT,
        8.0,
        6,
        0.85,
        (true, false),
    );
    impact_layer(
        world,
        above(at, 0.04),
        GROUND_IMPACT,
        8.0,
        6,
        0.5,
        (true, true),
    );
    impact_layer(
        world,
        above(at, 2.0 + f64::from(scale) * 0.35),
        "shared/explosions/toon_explosion/toon_explosion",
        9.0,
        8,
        0.5,
        (false, true),
    );
    impact_embers(world, at, MAGMA_PILLAR_EMBERS);
}

pub fn ignivorus_impact(world: World<'_>, at: [f64; 3], scale: f32, source: i32) {
    if scale >= 8.0 {
        if let Some(ground) = impact_ground(world, at, 0.5, 12.0, source) {
            for (texture, size, frames, ticks, flat, height) in [
                (
                    "shared/explosions/violet_smoke_bomb/violet_smoke_bomb",
                    12.0,
                    10,
                    1.0,
                    true,
                    0.04,
                ),
                (
                    "shared/rings/violet_impact/violet_impact",
                    14.0,
                    10,
                    1.0,
                    true,
                    0.07,
                ),
                (
                    "shared/stars/violet_swirl_glitter",
                    15.0,
                    17,
                    0.75,
                    true,
                    0.10,
                ),
                (
                    "shared/explosions/violet_splatter_large/violet_splatter_large",
                    12.0,
                    10,
                    1.0,
                    false,
                    3.0,
                ),
                (
                    "shared/explosions/violet_splatter_small/violet_splatter_small",
                    7.0,
                    10,
                    1.0,
                    false,
                    1.5,
                ),
                (
                    "shared/explosions/violet_toon_explosion/violet_toon_explosion",
                    10.0,
                    8,
                    1.0,
                    false,
                    4.0,
                ),
            ] {
                impact_layer(
                    world,
                    above(ground, height),
                    texture,
                    size,
                    frames,
                    ticks,
                    (flat, false),
                );
            }
        }
        return;
    }
    let second = scale > 4.01;
    let multiplier = if second { 2.25 } else { 1.5 };
    impact_layer(
        world,
        above(at, if second { 2.7 } else { 1.8 }),
        FIRE_EXPLOSION,
        4.375 * multiplier,
        7,
        1.0,
        (false, false),
    );
    impact_layer(
        world,
        above(at, if second { 1.35 } else { 0.9 }),
        SMALL_EXPLOSION,
        2.75 * multiplier,
        5,
        1.0,
        (false, false),
    );
    if second {
        impact_layer(
            world,
            above(at, 2.0),
            "shared/explosions/toon_explosion/toon_explosion",
            10.0,
            8,
            1.0,
            (false, false),
        );
    }
    if let Some(ground) = impact_ground(world, at, 0.5, if second { 12.0 } else { 6.0 }, source) {
        impact_layer(
            world,
            above(ground, 0.04),
            GROUND_IMPACT,
            6.75 * multiplier,
            6,
            2.0,
            (true, false),
        );
        if second {
            impact_layer(
                world,
                above(ground, 0.07),
                CIRCLE,
                13.0 * 1.2,
                12,
                0.75,
                (true, true),
            );
        }
    }
    if let Some(burst) = ignivorus_embers(scale) {
        impact_embers(world, at, burst);
    }
}

/// RaevyxBeamLightningRenderer's five scrolling release layers.
pub fn beam(world: World<'_>, mob: Entity<'_>, from: [f64; 3], to: [f64; 3]) {
    let color = if crate::appearance::Appearance::load(mob)
        .texture("raevyx")
        .is_some_and(|name| name.starts_with("night_gold"))
    {
        [1.0, 0.75, 0.15]
    } else {
        [1.0, 0.0, 0.0]
    };
    let styles = [
        Ribbon {
            texture: "raevyx/beam/lightning_beam",
            frames: 1,
            width: 0.75,
            alpha: 1.0,
            repeats: 2,
            color,
            scroll: [0.075, 0.12, 0.28],
        },
        Ribbon {
            texture: "raevyx/beam/lightning_beam_aura",
            frames: 1,
            width: 0.92,
            alpha: 0.72,
            repeats: 2,
            color,
            scroll: [0.11, 0.12, 0.28],
        },
        Ribbon {
            texture: "raevyx/beam/lightning_beam_aura",
            frames: 1,
            width: 1.16,
            alpha: 0.05,
            repeats: 2,
            color: color.map(|v| v * 0.05),
            scroll: [0.14, 0.12, 0.28],
        },
        Ribbon {
            texture: "raevyx/beam/lightning_beam_swirl",
            frames: 1,
            width: 0.88,
            alpha: 0.85,
            repeats: 2,
            color,
            scroll: [0.09, 0.5, 0.28],
        },
        Ribbon {
            texture: "raevyx/beam/lightning_beam_second_swirl",
            frames: 1,
            width: 0.62,
            alpha: 0.60,
            repeats: 2,
            color: [0.0; 3],
            scroll: [0.10, 0.5, 0.28],
        },
    ];
    ribbon(world, from, to, 3, false, mob.id(), &styles);
}

pub enum Element {
    Fire,
    Poison,
    Water,
}

/// Sample the existing swept breath path with the released animated textures.
pub fn breath(world: World<'_>, from: [f64; 3], to: [f64; 3], element: Element, width: f32) {
    let (texture, frames) = match element {
        Element::Fire => ("shared/fire/fire/fire", 17),
        Element::Poison => ("volitans/poison/volitans_poison/volitans_poison", 5),
        Element::Water => ("volitans/water/volitans_water/volitans_water", 5),
    };
    let length = (0..3)
        .map(|i| (to[i] - from[i]).powi(2))
        .sum::<f64>()
        .sqrt();
    let style = Ribbon {
        texture,
        frames,
        width,
        alpha: 0.85,
        repeats: (length / 2.0).ceil().clamp(1.0, 48.0) as i32,
        color: [1.0; 3],
        scroll: [0.0; 3],
    };
    ribbon(world, from, to, 5, false, -1, &[style]);
}

/// Released animated impact and dash sprites, sampled at the combat event.
pub fn burst(
    world: World<'_>,
    at: [f64; 3],
    radius: f32,
    texture: &'static str,
    frames: i32,
    flat: bool,
) {
    let r = f64::from(radius);
    let (from, to) = if flat {
        ([at[0] - r, at[1], at[2]], [at[0] + r, at[1], at[2]])
    } else {
        ([at[0], at[1] - r, at[2]], [at[0], at[1] + r, at[2]])
    };
    ribbon(
        world,
        from,
        to,
        frames,
        flat,
        -1,
        &[Ribbon {
            texture,
            frames,
            width: radius,
            alpha: 1.0,
            repeats: 1,
            color: [1.0; 3],
            scroll: [0.0; 3],
        }],
    );
}

/// LightningVisualEntity: a seeded segment centered between its endpoints.
pub fn arc(world: World<'_>, from: [f64; 3], to: [f64; 3], blood: bool, lifetime: i32, scale: f32) {
    let delta = std::array::from_fn(|i| to[i] - from[i]);
    if delta.iter().map(|v| v * v).sum::<f64>() < 1.0e-6 {
        return;
    }
    let (Some(displays), Some(dimension)) = (DISPLAYS.get(), world.dimension_id()) else {
        return;
    };
    let midpoint = std::array::from_fn(|i| (from[i] + to[i]) * 0.5);
    let seed = crate::ai::random(u64::from(u32::MAX)) as i32;
    if let Some(id) = displays.spawn_item(
        world,
        &arc_stack(delta, blood, lifetime, seed, scale),
        &display(midpoint, 0.0),
    ) {
        ARCS.lock()
            .unwrap_or_else(|e| e.into_inner())
            .entry(dimension)
            .or_default()
            .push((id, display_tick(world) + lifetime as u64));
    }
}

pub fn tick(world: World<'_>) {
    let Some(dimension) = world.dimension_id() else {
        return;
    };
    let mut arcs = ARCS.lock().unwrap_or_else(|e| e.into_inner());
    let Some(active) = arcs.get_mut(dimension) else {
        return;
    };
    if active.is_empty() {
        return;
    }
    let now = display_tick(world);
    active.retain(|&(id, expires)| {
        if now >= expires {
            remove(world, id);
            false
        } else {
            true
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fireball_impact_embers_rise_with_release_speed_and_viewer_range() {
        let velocity = impact_ember_velocity([0.25, 0.5, 0.5]);
        assert!(velocity[0].abs() < 1e-9);
        assert!((velocity[1] - 0.171).abs() < 1e-9);
        assert!((velocity.into_iter().map(|v| v * v).sum::<f64>().sqrt() - 0.36).abs() < 1e-9);
        assert!(FIREBALL_EMBERS.visible_to([0.0; 3], [0.0, -256.0, 0.0]));
        assert!(!FIREBALL_EMBERS.visible_to([0.0; 3], [200.0, 200.0, 0.0]));
    }
    #[test]
    fn magma_pillar_embers_use_release_burst_and_normal_viewer_range() {
        let burst = MAGMA_PILLAR_EMBERS;
        let at = [10.0, 20.0, 30.0];
        let center = burst.position(at, [0.0; 3]);
        assert_eq!(burst.count, 64);
        assert_eq!(center, [10.0, 20.75, 30.0]);
        let point = burst.position(at, [-1.0, 2.0, 0.5]);
        for (actual, expected) in point.into_iter().zip([9.65, 21.19, 30.175]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert!(burst.visible_to(at, [10.0, 20.75, 62.0]));
        assert!(!burst.visible_to(at, [10.0, 20.75, 62.01]));
    }
    #[test]
    fn crash_impact_embers_use_release_count_height_and_spread() {
        assert_eq!(CRASH_EMBERS.count, 64);
        let point = CRASH_EMBERS.position([10.0, 20.0, 30.0], [-1.0, 2.0, 0.5]);
        for (actual, expected) in point.into_iter().zip([8.5, 21.6, 30.75]) {
            assert!((actual - expected).abs() < 1e-9);
        }
        assert_eq!(FIREBALL_EMBERS.count, 24);
        let point = FIREBALL_EMBERS.position([10.0, 20.0, 30.0], [-1.0, 2.0, 0.5]);
        for (actual, expected) in point.into_iter().zip([9.88, 20.56, 30.06]) {
            assert!((actual - expected).abs() < 1e-9);
        }
    }
    #[test]
    fn ignivorus_impact_embers_follow_charge_stage() {
        // IgnivorusFireballEntity.java:288-349: only stages one and two emit embers.
        for (scale, count, expected) in [
            (4.01, 48, [9.82, 20.84, 30.09]),
            (4.02, 72, [9.7, 21.26, 30.15]),
            (7.99, 72, [9.7, 21.26, 30.15]),
        ] {
            let burst = ignivorus_embers(scale).unwrap();
            assert_eq!(burst.count, count);
            let point = burst.position([10.0, 20.0, 30.0], [-1.0, 2.0, 0.5]);
            for (actual, expected) in point.into_iter().zip(expected) {
                assert!((actual - expected).abs() < 1e-9);
            }
        }
        assert!(ignivorus_embers(8.0).is_none());
    }
    #[test]
    fn skyfall_ring_carries_release_dimensions_and_animation_age() {
        let nbt: HashMap<String, Value> = fastnbt::from_bytes(&skyfall_ring_stack(12)).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!()
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!()
        };
        let Value::Compound(ring) = &data["moddedmc:impact"] else {
            panic!()
        };
        assert_eq!(ring["size"], Value::Float(80.0));
        assert_eq!(ring["frames"], Value::Int(8));
        assert_eq!(ring["ticks_per_frame"], Value::Float(2.5));
        assert_eq!(ring["linear_growth"], Value::Byte(1));
        assert_eq!(ring["flat"], Value::Byte(1));
        assert_eq!(ring["initial_age"], Value::Int(12));
        assert_eq!(
            ring["texture"],
            Value::String(
                "saintsdragons:textures/particle/shared/explosions/sharp_impact/sharp_impact"
                    .into()
            )
        );
    }
    #[test]
    fn ribbon_carries_texture_frames_and_tint() {
        let style = Ribbon {
            texture: "shared/fire/fire/fire",
            frames: 17,
            width: 0.75,
            alpha: 0.8,
            repeats: 2,
            color: [1.0, 0.75, 0.15],
            scroll: [0.0; 3],
        };
        let nbt: HashMap<String, Value> =
            fastnbt::from_bytes(&ribbon_stack([2.0, 0.0, 3.0], 5, false, -1, &[style])).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!()
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!()
        };
        let Value::Compound(ribbon) = &data["moddedmc:ribbon"] else {
            panic!()
        };
        assert_eq!(ribbon["lifetime"], Value::Int(5));
        assert_eq!(ribbon["z"], Value::Float(3.0));
        let Value::List(layers) = &ribbon["layers"] else {
            panic!()
        };
        let Value::Compound(layer) = &layers[0] else {
            panic!()
        };
        assert_eq!(
            layer["texture"],
            Value::String("saintsdragons:textures/particle/shared/fire/fire/fire".into())
        );
        assert_eq!(layer["frames"], Value::Int(17));
        assert_eq!(layer["g"], Value::Float(0.75));
    }

    #[test]
    fn arc_carries_release_style_and_endpoints() {
        let nbt: HashMap<String, Value> =
            fastnbt::from_bytes(&arc_stack([2.0, -3.0, 4.0], true, 5, 123, 1.0)).unwrap();
        assert_eq!(nbt["id"], Value::String(ARC.to_owned()));
        let Value::Compound(components) = &nbt["components"] else {
            panic!()
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!()
        };
        let Value::Compound(arc) = &data["moddedmc:arc"] else {
            panic!()
        };
        assert_eq!(arc["y"], Value::Float(-3.0));
        assert_eq!(arc["lifetime"], Value::Int(5));
        assert_eq!(arc["grow"], Value::Byte(1));
        assert_eq!(
            arc["layers"],
            Value::List(
                RED.into_iter()
                    .map(|layer| Value::List(layer.into_iter().map(Value::Float).collect()))
                    .collect()
            )
        );
    }
}
