//! Dragon animation state and stock-client model attached to the living carrier.

mod cindervane_layers;
mod hunt_clips;
pub(crate) mod mounted_meters;

use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    content::{ContentEvent, World},
    entities::{ENTITY_ALIVE, Entity, EntityView},
    items::{Item, Items},
    stacks::{self, Displays, ItemDisplay},
    tick_count,
};

use crate::{ENTITIES, abilities::Attack, appearance::Appearance};

const PARTS: usize = 5;
const SCALE: f64 = 1.85;
const MODELS: [(&str, &str, [f64; 3]); PARTS] = [
    (
        "saintsdragons:cindervane_display",
        "saintsdragons:item/cindervane_body",
        [0.0, 0.0, 0.0],
    ),
    (
        "saintsdragons:cindervane_head",
        "saintsdragons:item/cindervane_head",
        [0.0, 4.0, 8.0],
    ),
    (
        "saintsdragons:cindervane_tail",
        "saintsdragons:item/cindervane_tail",
        [0.0, 0.0, -6.0],
    ),
    (
        "saintsdragons:cindervane_wing_left",
        "saintsdragons:item/cindervane_wing_left",
        [-4.0, 2.0, 3.0],
    ),
    (
        "saintsdragons:cindervane_wing_right",
        "saintsdragons:item/cindervane_wing_right",
        [4.0, 2.0, 3.0],
    ),
];
const REFRESH: u64 = 40;
const LEASE: u64 = 80;

struct Rig {
    ids: [i32; PARTS],
    seen: u64,
    last_refresh: u64,
    frames: [ItemDisplay; PARTS],
    pose: Pose,
    animation: RigAnimation,
    species: String,
    appearance: Option<Appearance>,
    mount_id: i32,
    sneak_descends: bool,
    hidden: bool,
    equipment: u8,
    pitch_key: Option<bool>,
    dive_hold: Option<u8>,
    bank: Option<[f32; 2]>,
    beaming: bool,
    beam_energy: Option<crate::combat_raevyx::RiderBeamEnergy>,
    meters: Option<mounted_meters::Meters>,
}

struct Pose {
    grounded: bool,
    transition: Option<(&'static str, u64)>,
    attack: Option<(Attack, &'static str)>,
}

impl Pose {
    fn new(view: EntityView) -> Self {
        Self {
            grounded: view.on_ground,
            transition: None,
            attack: None,
        }
    }

    fn clip(
        &mut self,
        view: EntityView,
        now: u64,
        autonomous_landing: Option<bool>,
        attack: Option<Attack>,
    ) -> &'static str {
        if self.grounded != view.on_ground {
            self.grounded = view.on_ground;
            self.transition = if view.on_ground {
                Some(("landed", now + 34))
            } else if view.motion[1] > 0.08 {
                Some(("takeoff", now + 23))
            } else {
                None
            };
        }
        if let Some(attack) = attack {
            self.transition = None;
            if let Some((previous, clip)) = self.attack
                && attack == previous
            {
                return clip;
            }
            let clip = match (attack, view.on_ground) {
                (Attack::Bite, true) => "bite",
                (Attack::Bite, false) => "bite_air",
                (Attack::DoubleBite, true) => "double_bite",
                (Attack::DoubleBite, false) => "double_bite_air",
                (Attack::SlashGrab, _) => "cindervane_slash_left",
                (Attack::MagmaVolley, _) => "magma_volley",
            };
            self.attack = Some((attack, clip));
            return clip;
        }
        self.attack = None;
        if let Some((clip, _)) = self.transition.filter(|(_, end)| now < *end) {
            return clip;
        }
        self.transition = None;
        Self::locomotion(view, autonomous_landing)
    }

    fn locomotion(view: EntityView, autonomous_landing: Option<bool>) -> &'static str {
        let speed = view.motion[0].hypot(view.motion[2]);
        let vertical = view.motion[1];
        if view.on_ground {
            if speed > 0.32 {
                "run"
            } else if speed > 0.035 {
                "walk"
            } else {
                "idle"
            }
        } else if autonomous_landing == Some(true) && vertical < -0.08 {
            "landing"
        } else if speed < 0.13 && vertical < -0.2 {
            "falling"
        } else if speed > 1.6 && vertical >= -0.15 {
            "sprint_flap"
        } else if vertical > 0.1 {
            "flap"
        } else if speed < 0.13 {
            "fly_idle"
        } else {
            "glide"
        }
    }
}

pub(crate) static DISPLAYS: OnceLock<Displays> = OnceLock::new();
// A mob changing dimension can briefly have an expiring rig in its previous world.
static RIGS: LazyLock<Mutex<HashMap<i32, Vec<Rig>>>> = LazyLock::new(Mutex::default);
static HURT: LazyLock<Mutex<HashMap<i32, u64>>> = LazyLock::new(Mutex::default);
static INTERACTION_EAT: LazyLock<Mutex<HashMap<i32, u64>>> = LazyLock::new(Mutex::default);
// Dead carriers stop running visual goals; retain their rigs until the host removes them.
static DYING: LazyLock<Mutex<HashMap<(usize, i32), DyingRig>>> = LazyLock::new(Mutex::default);
static HAS_DYING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct DyingRig {
    rig: Rig,
    position: [f64; 3],
}

/// The game clock advances with entity ticks, including /tick step, but not during a freeze.
pub(crate) fn display_tick(world: World<'_>) -> u64 {
    world.game_time().unwrap_or_default().max(0) as u64
}

/// HurtAbility's one-shot overlay, using the released adult animation lengths.
pub fn hurt_reaction(world: World<'_>, mob: Entity<'_>, kind: &str) {
    if !cfg!(feature = "original-assets") {
        return;
    }
    let Some(ticks) = hurt_animation_ticks(kind) else {
        return;
    };
    HURT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(mob.id(), display_tick(world) + ticks);
}

fn hurt_animation_ticks(kind: &str) -> Option<u64> {
    Some(match kind {
        "saintsdragons:cindervane" => 50,
        "saintsdragons:ignivorus" => 35,
        "saintsdragons:varasuchus" => 40,
        "saintsdragons:stegonaut" => 25,
        "saintsdragons:raevyx" | "saintsdragons:volitans" => 17,
        "saintsdragons:atroxiia" => 15,
        "saintsdragons:hakuguma" => 17,
        "saintsdragons:sylvestria" => 20,
        "saintsdragons:nulljaw" => 13,
        crate::barbed_pagif::KIND => 6,
        _ => return None,
    })
}

fn hurt_clip(id: i32, now: u64) -> Option<&'static str> {
    HURT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .filter(|until| now < **until)
        .map(|_| "hurt")
}

pub(crate) fn interaction_eat(world: World<'_>, mob: Entity<'_>, species: &str) {
    let Some(ticks) = interaction_eat_ticks(species) else {
        return;
    };
    INTERACTION_EAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .insert(mob.id(), display_tick(world) + ticks);
}

// 0.9.88 animation.<species>.eat, in 20 Hz ticks rounded up to the
// end of the clip. A later successful bite restarts this controller.
fn interaction_eat_ticks(species: &str) -> Option<u64> {
    match species {
        "stegonaut" => Some(21),
        "nulljaw" => Some(51),
        "sylvestria" => Some(28),
        _ => hunt_clips::ticks(species),
    }
}

fn interaction_clip(id: i32, species: &str, now: u64) -> Option<&'static str> {
    if species == "baby_sylvestria" {
        return crate::baby::sylvestria_eating_clip(id);
    }
    if let Some(hurt) = hurt_clip(id, now) {
        return Some(hurt);
    }
    interaction_eat_ticks(species.strip_prefix("baby_").unwrap_or(species))?;
    INTERACTION_EAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&id)
        .filter(|until| now < **until)
        .map(|_| "eat")
}

static STACKS: LazyLock<[Vec<u8>; PARTS]> = LazyLock::new(|| {
    MODELS.map(|(id, _, _)| {
        fastnbt::to_bytes(&HashMap::from([
            ("id", Value::String(id.to_owned())),
            ("count", Value::Int(1)),
        ]))
        .unwrap_or_default()
    })
});

pub fn invalidate_appearance(mob_id: i32) {
    let mut rigs = RIGS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(rigs) = rigs.get_mut(&mob_id) {
        for rig in rigs {
            rig.appearance = None;
        }
    }
}

#[derive(Clone, Copy)]
struct RigLink {
    owner: i32,
    mount: i32,
    sneak_descends: bool,
    dying: bool,
    pitch_key: Option<bool>,
    dive_hold: Option<u8>,
    bank: Option<[f32; 2]>,
    beaming: bool,
    beam_energy: Option<crate::combat_raevyx::RiderBeamEnergy>,
    meters: Option<mounted_meters::Meters>,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub(crate) struct AnimationLayers {
    pub movement: Option<&'static str>,
    pub action: Option<&'static str>,
    pub fast_action: Option<&'static str>,
    pub flight: Option<&'static str>,
    pub air_action: Option<&'static str>,
    pub interaction: Option<&'static str>,
}

#[derive(Clone, Copy, Eq, PartialEq)]
struct RigAnimation {
    clip: &'static str,
    layers: Option<AnimationLayers>,
}

impl From<&'static str> for RigAnimation {
    fn from(clip: &'static str) -> Self {
        Self { clip, layers: None }
    }
}

fn sylvestria_bones(baby: bool, appearance: &Appearance) -> HashMap<String, Value> {
    let (horns, moss) = appearance.grown.unwrap_or((true, true));
    let mut bones = HashMap::with_capacity(if baby { 4 } else { 19 });
    let (male, female) = if baby {
        (
            ["male_horn_left", "male_horn_right"],
            ["female_horn_left", "female_horn_right"],
        )
    } else {
        (
            ["left_male_horn", "right_male_horn"],
            ["lefthorn", "righthorn"],
        )
    };
    let mut visible = |name: &str, value: bool| {
        bones.insert(
            name.to_owned(),
            Value::Compound(HashMap::from([(
                "visible".to_owned(),
                Value::Byte(i8::from(value)),
            )])),
        );
    };
    for name in male {
        visible(name, horns && !appearance.female);
    }
    for name in female {
        visible(name, horns && appearance.female);
    }
    if !baby {
        // Keep the embedded space in "male_ foliage_layer" from the release geometry.
        for name in [
            "foliage_layer8",
            "foliage_layer7",
            "foliage_layer6",
            "foliage_layer5",
            "foliage_layer",
            "foliage_layer12",
            "foliage_layer2",
            "male_ foliage_layer",
            "male_foliage_layer2",
            "foliage_layer4",
            "foliage_layer13",
            "foliage_layer3",
            "foliage_layer9",
            "foliage_layer10",
            "foliage_layer11",
        ] {
            visible(name, moss);
        }
    }
    bones
}

fn display_frame(mut frame: ItemDisplay, species: &str, appearance: &Appearance) -> ItemDisplay {
    // Juvenile geometry already describes a smaller animal. The logical carrier's
    // collision scale is independent from the renderer's gender scale.
    if matches!(species, "sylvestria" | "baby_sylvestria") && !appearance.female {
        frame.scale *= 0.78;
    }
    frame
}

fn rig_texture(species: &str, appearance: &Appearance) -> Option<String> {
    // VarasuchusModel.getBabyTexture consults the pending adult variant only for Void-Kissed.
    if species == "baby_varasuchus"
        && let Some(key) = appearance.texture("varasuchus")
        && matches!(key.as_str(), "void_kissed" | "void_kissed_female")
    {
        return Some(key);
    }
    appearance.texture(species)
}

fn body_stack(
    species: &str,
    animation: RigAnimation,
    appearance: &Appearance,
    link: RigLink,
    hidden: bool,
    equipment: u8,
) -> Vec<u8> {
    let RigAnimation { clip, layers } = animation;
    let name = species.strip_prefix("baby_").unwrap_or(species);
    let clip = if species == "baby_mossback" {
        format!("baby_mossback.animation.{clip}")
    } else if matches!(
        name,
        "latcher" | "winged" | "whettled" | "barbed_pagif" | crate::ivy::SPECIES
    ) {
        format!("{name}.animation.{clip}")
    } else {
        format!("animation.{name}.{clip}")
    };
    let mut custom = HashMap::from([
        ("moddedmc:rig_clip".to_owned(), Value::String(clip)),
        ("moddedmc:rig_mount".to_owned(), Value::Int(link.mount)),
        ("moddedmc:rig_owner".to_owned(), Value::Int(link.owner)),
        (
            "moddedmc:rig_dying".to_owned(),
            Value::Byte(i8::from(link.dying)),
        ),
        (
            "moddedmc:rig_hidden".to_owned(),
            Value::Byte(i8::from(hidden)),
        ),
        (
            "moddedmc:rig_equipment".to_owned(),
            Value::Int(i32::from(equipment)),
        ),
    ]);
    if let Some(layers) = layers {
        let clips = [
            ("movement".to_owned(), layers.movement),
            (
                if name == "barbed_pagif" {
                    "action".to_owned()
                } else {
                    format!("{name}Action")
                },
                layers.action,
            ),
            (format!("{name}FastAction"), layers.fast_action),
            ("flight".to_owned(), layers.flight),
            (format!("{name}AirAction"), layers.air_action),
            ("interaction".to_owned(), layers.interaction),
        ]
        .into_iter()
        .filter_map(|(controller, clip)| {
            clip.map(|clip| {
                (
                    controller,
                    Value::String(if name == "barbed_pagif" {
                        format!("{name}.animation.{clip}")
                    } else {
                        format!("animation.{name}.{clip}")
                    }),
                )
            })
        })
        .collect();
        custom.insert("moddedmc:rig_clips".to_owned(), Value::Compound(clips));
    }
    if let Some(requested) = link.pitch_key {
        custom.insert(
            "moddedmc:rig_pitch_key".to_owned(),
            Value::Byte(i8::from(requested)),
        );
    }
    if let Some(hold) = link.dive_hold {
        custom.insert(
            "moddedmc:rig_dive_hold".to_owned(),
            Value::Int(i32::from(hold)),
        );
    }
    if let Some([previous, current]) = link.bank {
        custom.insert(
            "moddedmc:rig_bank_previous".to_owned(),
            Value::Float(previous),
        );
        custom.insert("moddedmc:rig_bank".to_owned(), Value::Float(current));
    }
    if name == "raevyx" {
        custom.insert(
            "moddedmc:rig_beaming".to_owned(),
            Value::Byte(i8::from(link.beaming)),
        );
        if species == "raevyx"
            && !link.dying
            && link.mount == link.owner
            && link.mount >= 0
            && let Some(energy) = link.beam_energy
        {
            custom.insert(
                "saintsdragons:beam_energy".to_owned(),
                Value::Float(energy.unit()),
            );
            custom.insert(
                "saintsdragons:melee_secondary".to_owned(),
                Value::Byte(i8::from(energy.secondary())),
            );
        }
    }
    if !link.dying
        && link.mount >= 0
        && link.mount == link.owner
        && let Some(meters) = link.meters
    {
        meters.write(species, &mut custom);
    }
    if let Some(texture) = rig_texture(species, appearance) {
        custom.insert("moddedmc:rig_texture".to_owned(), Value::String(texture));
    }
    if name == "sylvestria" {
        custom.insert(
            "moddedmc:rig_bones".to_owned(),
            Value::Compound(sylvestria_bones(species == "baby_sylvestria", appearance)),
        );
    }
    if link.sneak_descends {
        custom.insert(
            "moddedmc:rig_sneak_action".to_owned(),
            Value::String("saintsdragons:descend".to_owned()),
        );
    }
    fastnbt::to_bytes(&HashMap::from([
        (
            "id",
            Value::String(format!("saintsdragons:{species}_display")),
        ),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(custom),
            )])),
        ),
    ]))
    .expect("Dragon display stack has fixed NBT fields")
}

pub fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    for (id, model, _) in MODELS {
        items.add_item(
            registry,
            &Item {
                id,
                model,
                display_name: "Cindervane Model",
                carrier: "minecraft:paper",
            },
        )?;
    }
    crate::vfx::register(items, registry)
}

#[derive(Clone, Copy)]
struct Rotation([f64; 4]);

impl Rotation {
    fn axis(axis: usize, angle: f64) -> Self {
        let (sin, cos) = (angle * 0.5).sin_cos();
        let mut rotation = [0.0, 0.0, 0.0, cos];
        rotation[axis] = sin;
        Self(rotation)
    }

    fn then(self, local: Self) -> Self {
        let [x, y, z, w] = self.0;
        let [a, b, c, d] = local.0;
        Self([
            w * a + x * d + y * c - z * b,
            w * b - x * c + y * d + z * a,
            w * c + x * b - y * a + z * d,
            w * d - x * a - y * b - z * c,
        ])
    }

    fn point(self, [a, b, c]: [f64; 3]) -> [f64; 3] {
        let [x, y, z, w] = self.0;
        let [u, v, t] = [
            2.0 * (y * c - z * b),
            2.0 * (z * a - x * c),
            2.0 * (x * b - y * a),
        ];
        [
            a + w * u + y * t - z * v,
            b + w * v + z * u - x * t,
            c + w * t + x * v - y * u,
        ]
    }
}

fn frames(
    view: EntityView,
    time: u64,
    striking: bool,
    roll: f64,
    tail_bank: f64,
) -> [ItemDisplay; PARTS] {
    let elapsed = (time % 20_000) as f64;
    let speed = view.motion[0].hypot(view.motion[2]);
    let air = !view.on_ground;
    let pitch = if air {
        (-view.motion[1] * 0.36).clamp(-0.27, 0.27)
    } else {
        0.0
    };
    let body = Rotation::axis(1, -f64::from(view.yaw).to_radians())
        .then(Rotation::axis(0, pitch))
        .then(Rotation::axis(2, roll));
    let bob = if air {
        0.065 * (elapsed * 0.32).sin()
    } else {
        0.03 * (elapsed * 0.58).sin() * (speed * 6.0).min(1.0)
    };
    let relative_head = f64::from(view.head_yaw - view.yaw).to_radians();
    let head_yaw = relative_head
        .sin()
        .atan2(relative_head.cos())
        .clamp(-0.66, 0.66);
    let head_pitch = f64::from(view.pitch).to_radians().clamp(-0.48, 0.48);
    let wing = if air {
        0.62 * (elapsed * 0.34).sin() + 0.08
    } else {
        0.51 + 0.06 * (elapsed * 0.16).sin()
    };
    let locals = [
        Rotation::axis(0, 0.0),
        Rotation::axis(1, -head_yaw).then(Rotation::axis(
            0,
            head_pitch + if striking { 0.24 } else { 0.0 },
        )),
        Rotation::axis(1, (elapsed * if air { 0.28 } else { 0.14 }).sin() * 0.23)
            .then(Rotation::axis(2, tail_bank)),
        Rotation::axis(2, -wing),
        Rotation::axis(2, wing),
    ];
    let root = [
        view.position[0],
        view.position[1] + 1.15 + bob,
        view.position[2],
    ];
    std::array::from_fn(|i| {
        let pivot = body.point(MODELS[i].2.map(|value| value * SCALE / 16.0));
        ItemDisplay {
            position: std::array::from_fn(|axis| root[axis] + pivot[axis]),
            rotation: body.then(locals[i]).0.map(|value| value as f32),
            scale: SCALE as f32,
            context: 0,
            interpolation: 2,
        }
    })
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(crate) fn teleport_body(world: World<'_>, mob: Entity<'_>, position: [f64; 3]) {
    let (Some(displays), Some(entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let mut rigs = RIGS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(rig) = rigs.get_mut(&mob.id()).and_then(|rigs| {
        rigs.iter_mut().find(|rig| {
            rig.mount_id == mob.id() && entities.with_entity(world, rig.ids[0], |_| ()).is_some()
        })
    }) else {
        return;
    };
    let frame = ItemDisplay {
        position,
        ..rig.frames[0]
    };
    if displays.update(world, rig.ids[0], &frame) {
        rig.frames[0] = frame;
    }
}

pub fn tick(world: World<'_>, mob: Entity<'_>) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let Some(view) = mob.view() else { return };
    crate::particles::flight_effects(world, mob, view, None);
    let now = display_tick(world);
    crate::audio::tick(world, mob, view, tick_count());
    let attack = crate::combat::active_attack(mob);
    let landing = crate::flight::landing(mob.id());
    let (bank, tail_bank) = crate::combat::visual_bank(mob, view);
    let descriptions = frames(
        view,
        now + (mob.id() as u64 % 47),
        attack.is_some(),
        crate::rider_flight::roll(mob.id(), tick_count()) - bank,
        tail_bank,
    );
    draw(world, mob, "cindervane", view, &descriptions, |pose| {
        let clip = crate::baby::cindervane_eating_clip(mob.id())
            .or_else(|| crate::roost::sleep_clip(mob.id()))
            .or_else(|| crate::combat::sit_clip(mob))
            .unwrap_or_else(|| {
                if crate::combat::flexing(mob) {
                    "flex"
                } else if attack.is_none() && crate::cindervane_wild::drinking(mob.id()) {
                    "drinking"
                } else {
                    let clip = pose.clip(view, now, landing, attack);
                    if attack.is_none() {
                        let aerial = crate::flight::released_active(mob.id())
                            || crate::rider_flight::airborne(mob.id(), tick_count());
                        let wet = mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER != 0;
                        cindervane_water_clip(
                            wet,
                            aerial,
                            crate::rider_flight::visual_clip(mob.id(), tick_count())
                                .unwrap_or(clip),
                        )
                    } else {
                        clip
                    }
                }
            });
        // Baby Cindervanes have a separate rig and leave ai::tick before this path.
        // Only the matched original-assets pack declares the additional controllers.
        let layers = if cfg!(feature = "original-assets")
            && !view.on_ground
            && mob.flags() & moddedmc_api::abi::ENTITY_IN_WATER == 0
        {
            cindervane_layers::active(clip, || {
                let in_flight = crate::combat::cindervane_combat_air(mob)
                    || crate::flight::released_active(mob.id())
                    || crate::rider_flight::airborne(mob.id(), tick_count());
                in_flight.then(|| {
                    crate::rider_flight::visual_clip(mob.id(), tick_count())
                        .unwrap_or_else(|| Pose::locomotion(view, landing))
                })
            })
        } else {
            None
        };
        layered_interaction(
            "cindervane",
            clip,
            layers,
            interaction_clip(mob.id(), "cindervane", now),
        )
    });
}

fn cindervane_water_clip(wet: bool, aerial: bool, clip: &'static str) -> &'static str {
    if wet && !aerial { "swim" } else { clip }
}

/// Raevyx suppresses powered flight within 45 degrees of any inverted roll.
fn raevyx_inverted_clip(clip: &'static str, roll: f64) -> &'static str {
    let nearest = ((roll - std::f64::consts::PI) / std::f64::consts::TAU).round()
        * std::f64::consts::TAU
        + std::f64::consts::PI;
    if matches!(clip, "flap" | "sprint_flap" | "fly_idle")
        && (roll - nearest).abs() <= std::f64::consts::FRAC_PI_4
    {
        "fly_glide"
    } else {
        clip
    }
}

pub fn tick_species(
    world: World<'_>,
    mob: Entity<'_>,
    species: &str,
    view: EntityView,
    clip: &'static str,
) {
    tick_species_layered(world, mob, species, view, clip, None);
}

pub(crate) fn tick_species_layered(
    world: World<'_>,
    mob: Entity<'_>,
    species: &str,
    view: EntityView,
    clip: &'static str,
    layers: Option<AnimationLayers>,
) {
    if mob.flags() & ENTITY_ALIVE == 0 {
        return;
    }
    let (clip, layers) = if matches!(species, "sylvestria" | "baby_sylvestria") && layers.is_none()
    {
        crate::rider_flight::sylvestria::display(world, mob, species, clip)
    } else {
        (clip, layers)
    };
    if matches!(species, "raevyx" | "ignivorus" | "volitans") {
        crate::particles::flight_effects(world, mob, view, Some(clip));
    }
    if matches!(species, "ignivorus" | "baby_ignivorus") {
        crate::multipart::tick(world, mob, view, clip);
    }
    let clip = match (species, clip) {
        ("raevyx", "takeoff")
            if crate::rider_flight::visual_clip(mob.id(), tick_count()).is_some() =>
        {
            "rider_takeoff"
        }
        ("ignivorus", "takeoff") if crate::combat_ignivorus::phase_two(mob) => "phase2_takeoff",
        ("ignivorus", "takeoff") => "take_off",
        ("ignivorus", "landed") if crate::combat_ignivorus::phase_two(mob) => "phase2_landed",
        _ => clip,
    };
    let (pitch, bank, roll) = if species == "volitans" {
        crate::combat_volitans::visual_angles(world, mob, view)
    } else if species == "varasuchus" {
        crate::combat_varasuchus::visual_angles(world, mob, view)
    } else if species == "atroxiia" {
        crate::combat_atroxiia::visual_angles(world, mob, view)
    } else if species == "raevyx" {
        let (pitch, bank) = crate::combat::raevyx_visual_angles(mob, view);
        (
            pitch,
            bank,
            crate::rider_flight::roll(mob.id(), tick_count()),
        )
    } else {
        (0.0, 0.0, crate::rider_flight::roll(mob.id(), tick_count()))
    };
    let clip = if species == "raevyx" {
        raevyx_inverted_clip(clip, roll)
    } else {
        clip
    };
    let description = ItemDisplay {
        position: view.position,
        rotation: Rotation::axis(1, -f64::from(view.yaw).to_radians())
            .then(Rotation::axis(0, pitch))
            .then(Rotation::axis(2, roll - bank))
            .0
            .map(|value| value as f32),
        scale: 1.0,
        context: 0,
        interpolation: 2,
    };
    draw(world, mob, species, view, &[description], |_| {
        let now = display_tick(world);
        layered_interaction(
            species,
            clip,
            layers,
            interaction_clip(mob.id(), species, now),
        )
    });
}

fn layered_interaction(
    species: &str,
    clip: &'static str,
    layers: Option<AnimationLayers>,
    interaction: Option<&'static str>,
) -> RigAnimation {
    if matches!(species, "sylvestria" | "baby_sylvestria") {
        let mut tracks = layers.unwrap_or_default();
        if tracks.movement.is_none() && tracks.flight.is_none() {
            if species == "sylvestria"
                && matches!(
                    clip,
                    "takeoff"
                        | "glide_down"
                        | "fly_idle"
                        | "flap"
                        | "sprint_flap"
                        | "fly_glide"
                        | "landing"
                )
            {
                tracks.flight = Some(clip);
            } else {
                tracks.movement = Some(clip);
            }
        }
        tracks.interaction = interaction.or(tracks.interaction);
        return RigAnimation {
            clip: tracks.interaction.unwrap_or(clip),
            layers: Some(tracks),
        };
    }
    if species == "barbed_pagif" {
        let mut tracks = layers.unwrap_or_default();
        tracks.action = tracks.action.or(interaction);
        return RigAnimation {
            clip: tracks.action.unwrap_or(clip),
            layers: Some(tracks),
        };
    }
    let layers = layers
        .or_else(|| {
            (matches!(
                species,
                "cindervane"
                    | "atroxiia"
                    | "ignivorus"
                    | "nulljaw"
                    | "raevyx"
                    | "stegonaut"
                    | "hakuguma"
                    | "baby_hakuguma"
            ))
            .then_some(AnimationLayers {
                movement: Some(clip),
                ..AnimationLayers::default()
            })
        })
        .map(|mut layers| {
            layers.interaction = interaction.or(layers.interaction);
            layers
        });
    RigAnimation {
        // Older staged packs without controller descriptors still have a clip.
        clip: interaction.unwrap_or(clip),
        layers,
    }
}

fn draw(
    world: World<'_>,
    mob: Entity<'_>,
    species: &str,
    view: EntityView,
    descriptions: &[ItemDisplay],
    select: impl FnOnce(&mut Pose) -> RigAnimation,
) {
    let (Some(displays), Some(entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let now = display_tick(world);
    // Slash-grab uses a different server-side attachment, not a normal rider seat.
    let grabbed = species == "cindervane"
        && crate::MOBS.get().is_some_and(|mobs| {
            mobs.passengers(mob)
                .iter()
                .any(|&id| crate::combat::holding(mob, id))
        });
    let mount_id = if grabbed { -1 } else { mob.id() };
    let sneak_descends = matches!(
        species,
        "cindervane" | "ignivorus" | "raevyx" | "volitans" | "sylvestria"
    ) && !grabbed
        && crate::MOBS
            .get()
            .is_some_and(|mobs| !mobs.passengers(mob).is_empty())
        && !mob
            .water_contact()
            .is_some_and(|(water, _, lava)| water || lava)
        && (!view.on_ground
            || if species == "volitans" {
                crate::combat_volitans::rider_airborne(mob)
            } else {
                crate::rider_flight::airborne(mob.id(), tick_count())
            });
    let (pitch_key, beaming, beam_energy) = if species == "raevyx" {
        let (pitch, active, energy) = crate::combat_raevyx::rig_inputs(mob);
        (Some(pitch), active, energy)
    } else {
        (None, false, None)
    };
    let link = RigLink {
        owner: mob.id(),
        mount: mount_id,
        sneak_descends,
        dying: false,
        pitch_key,
        bank: (species == "raevyx").then(|| crate::combat::raevyx_bank_sample(mob)),
        beaming,
        beam_energy,
        meters: if matches!(species, "ignivorus" | "volitans") {
            crate::MOBS
                .get()
                .and_then(|mobs| mobs.passengers(mob).first().copied())
                .and_then(|id| {
                    // No attack input is required for a valid mount to show the full, idle gauge.
                    let owns = entities.with_entity(world, id, |p| {
                        p.vehicle() == Some(mob.id()) && crate::taming::is_owner(mob, p)
                    }) == Some(true);
                    if !owns {
                        return None;
                    }
                    match species {
                        "ignivorus" => crate::combat_ignivorus::rig_meters(mob, id),
                        "volitans" => crate::combat_volitans::rig_meters(mob, id),
                        _ => None,
                    }
                })
        } else {
            None
        },
        dive_hold: (species == "raevyx")
            .then(|| crate::rider_flight::dive_hold(mob.id(), tick_count())),
    };
    let hidden = species == "nulljaw" && crate::combat_nulljaw::cloaked(mob);
    let equipment = if matches!(
        species,
        "cindervane" | "atroxiia" | "stegonaut" | "hakuguma"
    ) {
        crate::taming::visual_equipment(mob)
    } else {
        0
    };
    let refresh = {
        let mut all = RIGS.lock().unwrap_or_else(PoisonError::into_inner);
        let rigs = all.entry(mob.id()).or_default();
        if let Some(rig) = rigs.iter_mut().find(|rig| {
            rig.ids
                .iter()
                .any(|&id| id != 0 && entities.with_entity(world, id, |_| ()).is_some())
        }) {
            rig.seen = now;
            let species_changed = species != rig.species;
            let visibility_changed = rig.hidden != hidden;
            if species_changed {
                rig.pose = Pose::new(view);
            }
            let mut animation = select(&mut rig.pose);
            if species == "sylvestria"
                && let Some((clip, aerial)) = crate::combat_sylvestria::clip(mob)
            {
                animation.clip = clip;
                let layers = animation.layers.get_or_insert_default();
                if aerial {
                    layers.flight = Some(clip);
                } else {
                    layers.movement = Some(clip);
                }
            }
            crate::audio::tick_clip(world, mob, species, view, animation.clip, tick_count());
            if species == "nulljaw" {
                animation.clip =
                    crate::audio::nulljaw_vocal_clip(mob.id(), tick_count(), animation.clip);
            }
            let appearance = rig
                .appearance
                .clone()
                .unwrap_or_else(|| Appearance::load(mob));
            if (animation != rig.animation
                || species_changed
                || rig.appearance.is_none()
                || rig.mount_id != mount_id
                || rig.sneak_descends != sneak_descends
                || rig.equipment != equipment
                || rig.pitch_key != link.pitch_key
                || rig.dive_hold != link.dive_hold
                || rig.bank != link.bank
                || rig.beaming != link.beaming
                || rig.beam_energy != link.beam_energy
                || rig.meters != link.meters
                || rig.hidden != hidden)
                && displays.set_item(
                    world,
                    rig.ids[0],
                    &body_stack(species, animation, &appearance, link, hidden, equipment),
                )
            {
                rig.animation = animation;
                species.clone_into(&mut rig.species);
                rig.appearance = Some(appearance.clone());
                rig.mount_id = mount_id;
                rig.sneak_descends = sneak_descends;
                rig.hidden = hidden;
                rig.equipment = equipment;
                rig.pitch_key = link.pitch_key;
                rig.dive_hold = link.dive_hold;
                rig.bank = link.bank;
                rig.beaming = link.beaming;
                rig.beam_energy = link.beam_energy;
                rig.meters = link.meters;
            }
            if species_changed {
                // A juvenile Cindervane has one display; its adult has five.
                for id in &mut rig.ids[descriptions.len()..] {
                    if *id != 0 {
                        displays.remove(world, *id);
                        *id = 0;
                    }
                }
            }
            if species_changed || (now + mob.id() as u64).is_multiple_of(2) {
                for (i, &description) in descriptions.iter().enumerate() {
                    let description = display_frame(description, species, &appearance);
                    if rig.ids[i] == 0
                        || species_changed
                        || rig.frames[i].position != description.position
                        || rig.frames[i].rotation != description.rotation
                        || rig.frames[i].scale != description.scale
                    {
                        if rig.ids[i] == 0 || !displays.update(world, rig.ids[i], &description) {
                            let body;
                            let stack = if i == 0 {
                                body = body_stack(
                                    species,
                                    animation,
                                    &appearance,
                                    link,
                                    hidden,
                                    equipment,
                                );
                                &body
                            } else {
                                &STACKS[i]
                            };
                            let Some(id) = displays.spawn_item(world, stack, &description) else {
                                continue;
                            };
                            rig.ids[i] = id;
                            if i == 0 {
                                rig.animation = animation;
                                species.clone_into(&mut rig.species);
                                rig.appearance = Some(appearance.clone());
                                rig.mount_id = mount_id;
                                rig.sneak_descends = sneak_descends;
                                rig.hidden = hidden;
                                rig.equipment = equipment;
                                rig.pitch_key = link.pitch_key;
                                rig.dive_hold = link.dive_hold;
                                rig.bank = link.bank;
                                rig.beaming = link.beaming;
                                rig.beam_energy = link.beam_energy;
                                rig.meters = link.meters;
                            }
                        }
                        rig.frames[i] = description;
                    }
                }
            }
            if visibility_changed || now.saturating_sub(rig.last_refresh) >= REFRESH {
                rig.last_refresh = now;
                true
            } else {
                false
            }
        } else {
            let mut pose = Pose::new(view);
            let mut animation = select(&mut pose);
            if species == "sylvestria"
                && let Some((clip, aerial)) = crate::combat_sylvestria::clip(mob)
            {
                animation.clip = clip;
                let layers = animation.layers.get_or_insert_default();
                if aerial {
                    layers.flight = Some(clip);
                } else {
                    layers.movement = Some(clip);
                }
            }
            crate::audio::tick_clip(world, mob, species, view, animation.clip, tick_count());
            if species == "nulljaw" {
                animation.clip =
                    crate::audio::nulljaw_vocal_clip(mob.id(), tick_count(), animation.clip);
            }
            let appearance = Appearance::load(mob);
            let body = body_stack(species, animation, &appearance, link, hidden, equipment);
            let mut ids = [0; PARTS];
            for (i, description) in descriptions.iter().enumerate() {
                let description = &display_frame(*description, species, &appearance);
                if let Some(id) =
                    displays.spawn_item(world, if i == 0 { &body } else { &STACKS[i] }, description)
                {
                    ids[i] = id;
                } else {
                    for id in ids.into_iter().take(i) {
                        displays.remove(world, id);
                    }
                    return;
                }
            }
            rigs.push(Rig {
                ids,
                seen: now,
                last_refresh: now,
                frames: std::array::from_fn(|i| {
                    display_frame(
                        *descriptions.get(i).unwrap_or(&descriptions[0]),
                        species,
                        &appearance,
                    )
                }),
                pose,
                animation,
                species: species.to_owned(),
                appearance: Some(appearance),
                mount_id,
                sneak_descends,
                hidden,
                equipment,
                pitch_key: link.pitch_key,
                dive_hold: link.dive_hold,
                bank: link.bank,
                beaming: link.beaming,
                beam_energy: link.beam_energy,
                meters: link.meters,
            });
            true
        }
    };
    if refresh {
        mob.add_effect("minecraft:invisibility", LEASE as i32, 0, true, false);
    }
}

pub fn sweep(world: World<'_>, time: u64, _events: &[ContentEvent]) {
    let (Some(displays), Some(entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    sweep_dying(world, displays, entities);
    if !time.is_multiple_of(REFRESH) {
        return;
    }
    crate::audio::sweep(tick_count());
    let now = display_tick(world);
    HURT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|_, until| *until > now);
    INTERACTION_EAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|_, until| *until > now);
    RIGS.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|_, rigs| {
            rigs.retain(|rig| {
                let age = now.saturating_sub(rig.seen);
                if age < LEASE {
                    return true;
                }
                if rig
                    .ids
                    .iter()
                    .any(|&id| id != 0 && entities.with_entity(world, id, |_| ()).is_some())
                {
                    for id in rig.ids.into_iter().filter(|&id| id != 0) {
                        displays.remove(world, id);
                    }
                    return false;
                }
                age < LEASE * 3
            });
            !rigs.is_empty()
        });
}

/// DragonEntity.tickDeath and IvyTheDragonMerchant.tickDeath.
fn death_animation(species: &str, recruited: bool) -> (RigAnimation, u8) {
    let (clip, ticks) = match species.strip_prefix("baby_").unwrap_or(species) {
        "cindervane" => ("die", 50),
        "ignivorus" => ("die", 80),
        "varasuchus" => ("die", 56),
        "stegonaut" => ("die", 43),
        "raevyx" => ("die", 62),
        "volitans" => ("die", 55),
        "atroxiia" | "hakuguma" => ("die", 40),
        "nulljaw" => ("die", 44),
        "sylvestria" => {
            // 1.0.0c DieAbility stops locomotion and triggers the interaction controller.
            // Sylvestria keeps the final frame until the longer death sound finishes.
            let animation = RigAnimation {
                clip: "die",
                layers: Some(AnimationLayers {
                    interaction: Some("die"),
                    ..Default::default()
                }),
            };
            return (animation, 51);
        }
        "latcher" | "winged" | "whettled" => ("die", 20),
        "ivy_oleander" if recruited => ("die", 32),
        "ivy_oleander" => ("actually_die", 76),
        // These released animation files do not contain a death clip.
        _ => ("idle", 20),
    };
    (clip.into(), ticks)
}

pub fn death(world: World<'_>, mob: Entity<'_>) {
    INTERACTION_EAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&mob.id());
    HURT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&mob.id());
    let (Some(displays), Some(entities), Some(view), Some(kind)) = (
        DISPLAYS.get(),
        ENTITIES.get(),
        mob.view(),
        crate::MOBS.get().and_then(|mobs| mobs.kind(mob)),
    ) else {
        return;
    };
    let name = kind.trim_start_matches("saintsdragons:");
    let species =
        if crate::eggs::is_juvenile(mob) || (name == "mossback" && crate::mossback::baby(mob)) {
            format!("baby_{name}")
        } else {
            name.to_owned()
        };
    let (animation, ticks) = death_animation(&species, crate::taming::is_tamed(mob));
    if let Some(health) = crate::MOB_HEALTH.get() {
        health.set_death_animation_ticks(mob, ticks);
    }

    // A mob can be killed before its first visual goal (e.g. a command).
    let present = RIGS
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .get(&mob.id())
        .is_some_and(|rigs| {
            rigs.iter()
                .any(|rig| entities.with_entity(world, rig.ids[0], |_| ()).is_some())
        });
    if !present {
        if species == "cindervane" {
            draw(
                world,
                mob,
                &species,
                view,
                &frames(view, display_tick(world), false, 0.0, 0.0),
                |_| animation,
            );
        } else {
            let description = ItemDisplay {
                position: view.position,
                rotation: Rotation::axis(1, -f64::from(view.yaw).to_radians())
                    .0
                    .map(|v| v as f32),
                scale: 1.0,
                context: 0,
                interpolation: 2,
            };
            draw(world, mob, &species, view, &[description], |_| animation);
        }
    }
    let mut all = RIGS.lock().unwrap_or_else(PoisonError::into_inner);
    let Some(rigs) = all.get_mut(&mob.id()) else {
        return;
    };
    let Some(index) = rigs
        .iter()
        .position(|rig| entities.with_entity(world, rig.ids[0], |_| ()).is_some())
    else {
        return;
    };
    let mut rig = rigs.swap_remove(index);
    if rigs.is_empty() {
        all.remove(&mob.id());
    }
    drop(all);
    let link = RigLink {
        owner: mob.id(),
        mount: -1,
        sneak_descends: false,
        dying: true,
        pitch_key: None,
        dive_hold: None,
        bank: None,
        beaming: false,
        beam_energy: None,
        meters: None,
    };
    let appearance = rig
        .appearance
        .clone()
        .unwrap_or_else(|| Appearance::load(mob));
    displays.set_item(
        world,
        rig.ids[0],
        &body_stack(
            &rig.species,
            animation,
            &appearance,
            link,
            false,
            rig.equipment,
        ),
    );
    rig.animation = animation;
    rig.hidden = false;
    mob.add_effect(
        "minecraft:invisibility",
        i32::from(ticks) + 2,
        0,
        true,
        false,
    );
    HAS_DYING.store(true, std::sync::atomic::Ordering::Relaxed);
    DYING.lock().unwrap_or_else(PoisonError::into_inner).insert(
        (world.id(), mob.id()),
        DyingRig {
            rig,
            position: view.position,
        },
    );
}

fn sweep_dying(world: World<'_>, displays: &Displays, entities: &moddedmc_api::entities::Entities) {
    if !HAS_DYING.load(std::sync::atomic::Ordering::Relaxed) {
        return;
    }
    let mut dying_map = DYING.lock().unwrap_or_else(PoisonError::into_inner);
    dying_map.retain(|&(world_id, owner), dying| {
        if world_id != world.id() {
            return true;
        }
        if let Some(Some(view)) = entities.with_entity(world, owner, |mob| mob.view()) {
            // Follow the carrier's death knockback/fall without restarting the death clip.
            let delta: [f64; 3] =
                std::array::from_fn(|axis| view.position[axis] - dying.position[axis]);
            if delta != [0.0; 3] {
                for (id, frame) in dying.rig.ids.iter().zip(&mut dying.rig.frames) {
                    if *id == 0 {
                        continue;
                    }
                    frame.position = std::array::from_fn(|axis| frame.position[axis] + delta[axis]);
                    displays.update(world, *id, frame);
                }
                dying.position = view.position;
            }
            return true;
        }
        for id in dying.rig.ids.into_iter().filter(|&id| id != 0) {
            displays.remove(world, id);
        }
        false
    });
    if dying_map.is_empty() {
        HAS_DYING.store(false, std::sync::atomic::Ordering::Relaxed);
    }
}

/// A captured/discarded mob has no death animation.
pub fn discard(world: World<'_>, mob: Entity<'_>) {
    INTERACTION_EAT
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&mob.id());
    HURT.lock()
        .unwrap_or_else(PoisonError::into_inner)
        .remove(&mob.id());
    let (Some(displays), Some(entities)) = (DISPLAYS.get(), ENTITIES.get()) else {
        return;
    };
    let mut all = RIGS.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(rigs) = all.get_mut(&mob.id()) {
        rigs.retain(|rig| {
            if rig
                .ids
                .iter()
                .any(|&id| id != 0 && entities.with_entity(world, id, |_| ()).is_some())
            {
                for id in rig.ids.into_iter().filter(|&id| id != 0) {
                    displays.remove(world, id);
                }
                return false;
            }
            true
        });
    }
}

pub fn is_display(id: i32) -> bool {
    id != 0
        && (RIGS
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .values()
            .flatten()
            .any(|rig| rig.ids.contains(&id))
            || DYING
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .values()
                .any(|dying| dying.rig.ids.contains(&id)))
}

#[cfg(test)]
mod mounted_beam_wire {
    use super::*;
    use crate::combat_raevyx::RiderBeamEnergy;

    fn fields(species: &str, link: RigLink) -> HashMap<String, Value> {
        let bytes = body_stack(
            species,
            "idle".into(),
            &Appearance::default(),
            link,
            false,
            0,
        );
        let mut stack: HashMap<String, Value> = fastnbt::from_bytes(&bytes).unwrap();
        let Some(Value::Compound(mut components)) = stack.remove("components") else {
            panic!("missing components")
        };
        let Some(Value::Compound(data)) = components.remove("minecraft:custom_data") else {
            panic!("missing custom_data")
        };
        data
    }

    #[test]
    fn varasuchus_hatchling_uses_pending_void_kissed_and_current_gender() {
        for (variant, female, expected) in [
            (0, false, None),
            (0, true, Some("default_female")),
            (1, false, Some("void_kissed")),
            (1, true, Some("void_kissed_female")),
        ] {
            let appearance: Appearance = serde_json::from_value(serde_json::json!({
                "variant": variant, "female": female
            }))
            .unwrap();
            assert_eq!(
                rig_texture("baby_varasuchus", &appearance).as_deref(),
                expected
            );
        }
    }

    #[test]
    fn sylvestria_sex_and_regrowth_select_actual_release_bones() {
        for female in [false, true] {
            for horns in [false, true] {
                for moss in [false, true] {
                    let mut appearance = Appearance::default();
                    appearance.female = female;
                    appearance.grown = Some((horns, moss));
                    let adult = sylvestria_bones(false, &appearance);
                    let baby = sylvestria_bones(true, &appearance);
                    let visible = |bones: &HashMap<String, Value>, key: &str| {
                        let Value::Compound(row) = &bones[key] else {
                            panic!("expected bone map")
                        };
                        matches!(row["visible"], Value::Byte(1))
                    };
                    assert_eq!(adult.len(), 19);
                    assert_eq!(baby.len(), 4);
                    assert_eq!(visible(&adult, "lefthorn"), female && horns);
                    assert_eq!(visible(&adult, "right_male_horn"), !female && horns);
                    assert_eq!(visible(&baby, "male_horn_left"), !female && horns);
                    assert_eq!(visible(&baby, "female_horn_right"), female && horns);
                    assert_eq!(visible(&adult, "male_ foliage_layer"), moss);
                    assert_eq!(visible(&adult, "foliage_layer13"), moss);
                }
            }
        }
    }

    #[test]
    fn sylvestria_flight_is_separate_from_food_and_hurt() {
        let tracks = layered_interaction("sylvestria", "flap", None, Some("hurt"))
            .layers
            .unwrap();
        assert_eq!(tracks.flight, Some("flap"));
        assert_eq!(tracks.movement, None);
        assert_eq!(tracks.interaction, Some("hurt"));
        let tracks = layered_interaction("baby_sylvestria", "swim", None, Some("eat"))
            .layers
            .unwrap();
        assert_eq!(tracks.flight, None);
        assert_eq!(tracks.movement, Some("swim"));
        assert_eq!(tracks.interaction, Some("eat"));
    }

    #[test]
    fn sylvestria_death_holds_the_interaction_alone_through_the_sound() {
        for species in ["sylvestria", "baby_sylvestria"] {
            for recruited in [false, true] {
                let (animation, ticks) = death_animation(species, recruited);
                assert_eq!(ticks, 51);
                assert_eq!(animation.clip, "die");
                assert_eq!(
                    animation.layers,
                    Some(AnimationLayers {
                        interaction: Some("die"),
                        ..Default::default()
                    })
                );
            }
        }
    }

    #[test]
    fn species_charge_and_shared_breath_wire_are_typed_and_removed_for_nonmatching_bodies() {
        use mounted_meters::{Meters, Unit};
        let gauge = Unit::checked(0.25).unwrap();
        for bad in [f32::NAN, f32::INFINITY, -0.01, 1.001] {
            assert!(Unit::checked(bad).is_none());
        }
        let link = RigLink {
            owner: 7,
            mount: 7,
            sneak_descends: false,
            dying: false,
            pitch_key: None,
            dive_hold: None,
            bank: None,
            beaming: false,
            beam_energy: None,
            meters: Some(Meters::Ignivorus {
                charge: 2,
                energy: gauge,
                active: false,
            }),
        };
        let fire = fields("ignivorus", link);
        assert_eq!(fire["saintsdragons:fireball_charge"], Value::Int(2));
        assert_eq!(fire["saintsdragons:fire_energy"], Value::Float(0.25));
        assert_eq!(fire["saintsdragons:fire_active"], Value::Byte(0));
        assert!(!fire.contains_key("saintsdragons:beam_energy"));
        for (species, x) in [
            (
                "ignivorus",
                RigLink {
                    dying: true,
                    ..link
                },
            ),
            ("ignivorus", RigLink { mount: -1, ..link }),
            (
                "ignivorus",
                RigLink {
                    meters: None,
                    ..link
                },
            ),
            ("baby_ignivorus", link),
            ("volitans", link),
            ("cindervane", link),
        ] {
            assert!(!fields(species, x).contains_key("saintsdragons:fire_energy"));
        }
        for mode in [false, true] {
            let x = RigLink {
                meters: Some(Meters::Volitans {
                    energy: gauge,
                    poison: mode,
                    active: true,
                }),
                ..link
            };
            let pool = fields("volitans", x);
            assert_eq!(pool["saintsdragons:breath_energy"], Value::Float(0.25));
            assert_eq!(pool["saintsdragons:breath_active"], Value::Byte(1));
            assert_eq!(
                pool["saintsdragons:breath_poison"],
                Value::Byte(i8::from(mode))
            );
            assert!(!fields("ignivorus", x).contains_key("saintsdragons:breath_energy"));
        }
    }

    #[test]
    fn only_living_linked_adult_raevyx_forwards_native_float_and_keeps_old_flag() {
        let link = RigLink {
            owner: 7,
            mount: 7,
            sneak_descends: false,
            dying: false,
            pitch_key: None,
            dive_hold: None,
            bank: None,
            beaming: true,
            meters: None,
            beam_energy: RiderBeamEnergy::observed(Some(44), Some(44), 0.375),
        };
        let actual = fields("raevyx", link);
        assert_eq!(actual["saintsdragons:beam_energy"], Value::Float(0.375));
        assert_eq!(actual["saintsdragons:melee_secondary"], Value::Byte(0));
        assert_eq!(actual["moddedmc:rig_beaming"], Value::Byte(1));
        for (species, link) in [
            (
                "raevyx",
                RigLink {
                    beam_energy: None,
                    ..link
                },
            ),
            ("raevyx", RigLink { mount: -1, ..link }),
            ("raevyx", RigLink { mount: 19, ..link }),
            (
                "raevyx",
                RigLink {
                    dying: true,
                    ..link
                },
            ),
            ("baby_raevyx", link),
            ("cindervane", link),
        ] {
            assert!(!fields(species, link).contains_key("saintsdragons:beam_energy"));
        }
    }
}

#[cfg(test)]
mod hakuguma_tests {
    use super::*;
    #[test]
    fn hurt_does_not_replace_the_movement_layer() {
        assert_eq!(hurt_animation_ticks("saintsdragons:hakuguma"), Some(17));
        for id in ["hakuguma", "baby_hakuguma"] {
            let (animation, ticks) = death_animation(id, false);
            assert_eq!((animation.clip, ticks), ("die", 40));
            assert_eq!(animation.layers, None);
            let a = layered_interaction(id, "swim", None, Some("hurt"));
            assert_eq!(a.layers.unwrap().movement, Some("swim"));
            assert_eq!(a.layers.unwrap().interaction, Some("hurt"));
        }
    }
}
