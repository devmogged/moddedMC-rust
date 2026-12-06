//! Dragon animation state and stock-client model attached to the living carrier.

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
const REFRESH: u64 = 20;
const LEASE: u64 = 40;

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
        "saintsdragons:nulljaw" => 13,
        _ => return None,
    })
}

#[test]
fn nulljaw_hurt_animation_uses_released_clip_length() {
    assert_eq!(hurt_animation_ticks("saintsdragons:nulljaw"), Some(13));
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

fn interaction_eat_ticks(species: &str) -> Option<u64> {
    match species {
        "stegonaut" => Some(21),
        "nulljaw" => Some(51),
        _ => None,
    }
}

fn eat_clip(until: Option<u64>, now: u64) -> Option<&'static str> {
    until.filter(|&until| now < until).map(|_| "eat")
}

#[test]
fn stegonaut_eating_clip_expires_after_21_ticks() {
    assert_eq!(eat_clip(Some(121), 100), Some("eat"));
    assert_eq!(eat_clip(Some(121), 120), Some("eat"));
    assert_eq!(eat_clip(Some(121), 121), None);
    assert_eq!(eat_clip(None, 100), None);
}

#[test]
fn nulljaw_eating_clip_last_for_released_animation() {
    let until = 100 + interaction_eat_ticks("nulljaw").unwrap();
    assert_eq!(eat_clip(Some(until), 150), Some("eat"));
    assert_eq!(eat_clip(Some(until), 151), None);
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
        "latcher" | "winged" | "whettled" | crate::ivy::SPECIES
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
            (format!("{name}Action"), layers.action),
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
                    Value::String(format!("animation.{name}.{clip}")),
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
    }
    if let Some(texture) = appearance.texture(species) {
        custom.insert("moddedmc:rig_texture".to_owned(), Value::String(texture));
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
        layered_interaction("cindervane", clip, None, hurt_clip(mob.id(), now))
    });
}

fn cindervane_water_clip(wet: bool, aerial: bool, clip: &'static str) -> &'static str {
    if wet && !aerial { "swim" } else { clip }
}

#[test]
fn cindervane_swims_only_outside_aerial_state() {
    assert_eq!(cindervane_water_clip(true, false, "falling"), "swim");
    assert_eq!(cindervane_water_clip(true, true, "takeoff"), "takeoff");
    assert_eq!(cindervane_water_clip(false, false, "idle"), "idle");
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

#[test]
fn raevyx_inverted_glide_preserves_attack_and_transition_clips() {
    for turn in [-1.0, 0.0, 1.0] {
        let inverted = std::f64::consts::PI + turn * std::f64::consts::TAU;
        assert_eq!(raevyx_inverted_clip("flap", inverted), "fly_glide");
        assert_eq!(
            raevyx_inverted_clip("flap", inverted + 44_f64.to_radians()),
            "fly_glide"
        );
        assert_eq!(
            raevyx_inverted_clip("flap", inverted + 46_f64.to_radians()),
            "flap"
        );
        assert_eq!(
            raevyx_inverted_clip("dodge_air_left", inverted),
            "dodge_air_left"
        );
        assert_eq!(raevyx_inverted_clip("takeoff", inverted), "takeoff");
    }
    assert_eq!(raevyx_inverted_clip("flap", 0.0), "flap");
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
    if matches!(species, "raevyx" | "ignivorus" | "volitans") {
        crate::particles::flight_effects(world, mob, view, Some(clip));
    }
    if matches!(species, "ignivorus" | "baby_ignivorus") {
        crate::multipart::tick(
            world,
            mob,
            view,
            clip,
            hurt_clip(mob.id(), display_tick(world)).is_some(),
        );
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
        let eat =
            if interaction_eat_ticks(species.strip_prefix("baby_").unwrap_or(species)).is_some() {
                eat_clip(
                    INTERACTION_EAT
                        .lock()
                        .unwrap_or_else(PoisonError::into_inner)
                        .get(&mob.id())
                        .copied(),
                    now,
                )
            } else {
                None
            };
        layered_interaction(species, clip, layers, hurt_clip(mob.id(), now).or(eat))
    });
}

fn layered_interaction(
    species: &str,
    clip: &'static str,
    layers: Option<AnimationLayers>,
    interaction: Option<&'static str>,
) -> RigAnimation {
    let layers = layers
        .or_else(|| {
            (matches!(
                species,
                "cindervane" | "atroxiia" | "ignivorus" | "nulljaw" | "raevyx" | "stegonaut"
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

#[test]
fn nulljaw_hurt_keeps_the_active_flight_clip() {
    let animation = layered_interaction("nulljaw", "glide", None, Some("hurt"));
    let layers = animation.layers.unwrap();
    assert_eq!(layers.movement, Some("glide"));
    assert_eq!(layers.interaction, Some("hurt"));
    assert_eq!(animation.clip, "hurt");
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
    let sneak_descends = matches!(species, "cindervane" | "ignivorus" | "raevyx" | "volitans")
        && !grabbed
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
    let link = RigLink {
        owner: mob.id(),
        mount: mount_id,
        sneak_descends,
        dying: false,
        pitch_key: (species == "raevyx").then(|| crate::combat_raevyx::rider_key_pitch(mob)),
        bank: (species == "raevyx").then(|| crate::combat::raevyx_bank_sample(mob)),
        beaming: species == "raevyx" && crate::combat_raevyx::beaming(mob),
        dive_hold: (species == "raevyx")
            .then(|| crate::rider_flight::dive_hold(mob.id(), tick_count())),
    };
    let hidden = species == "nulljaw" && crate::combat_nulljaw::cloaked(mob);
    let equipment = if matches!(species, "cindervane" | "atroxiia" | "stegonaut") {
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
            crate::audio::tick_clip(world, mob, species, view, animation.clip, tick_count());
            if species == "nulljaw" {
                animation.clip =
                    crate::audio::nulljaw_vocal_clip(mob.id(), tick_count(), animation.clip);
            }
            let appearance = Appearance::load(mob);
            let body = body_stack(species, animation, &appearance, link, hidden, equipment);
            let mut ids = [0; PARTS];
            for (i, description) in descriptions.iter().enumerate() {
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
                frames: std::array::from_fn(|i| *descriptions.get(i).unwrap_or(&descriptions[0])),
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

/// DragonEntity.tickDeath and IvyTheDragonMerchant.tickDeath, release 0.9.88.
fn death_animation(species: &str, recruited: bool) -> (&'static str, u8) {
    match species.strip_prefix("baby_").unwrap_or(species) {
        "cindervane" => ("die", 50),
        "ignivorus" => ("die", 80),
        "varasuchus" => ("die", 56),
        "stegonaut" => ("die", 43),
        "raevyx" => ("die", 62),
        "volitans" => ("die", 55),
        "atroxiia" => ("die", 40),
        "nulljaw" => ("die", 44),
        "latcher" | "winged" | "whettled" => ("die", 20),
        "ivy_oleander" if recruited => ("die", 32),
        "ivy_oleander" => ("actually_die", 76),
        // These released animation files do not contain a death clip.
        _ => ("idle", 20),
    }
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
    let (clip, ticks) = death_animation(&species, crate::taming::is_tamed(mob));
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
                |_| clip.into(),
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
            draw(world, mob, &species, view, &[description], |_| clip.into());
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
            clip.into(),
            &appearance,
            link,
            false,
            rig.equipment,
        ),
    );
    rig.animation = clip.into();
    rig.hidden = false;
    mob.add_effect(
        "minecraft:invisibility",
        i32::from(ticks) + 2,
        0,
        true,
        false,
    );
    DYING.lock().unwrap_or_else(PoisonError::into_inner).insert(
        (world.id(), mob.id()),
        DyingRig {
            rig,
            position: view.position,
        },
    );
}

fn sweep_dying(world: World<'_>, displays: &Displays, entities: &moddedmc_api::entities::Entities) {
    DYING
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .retain(|&(world_id, owner), dying| {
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
                        frame.position =
                            std::array::from_fn(|axis| frame.position[axis] + delta[axis]);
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
mod tests {
    use super::*;

    #[test]
    fn death_clips_and_durations_follow_release() {
        assert_eq!(death_animation("cindervane", false), ("die", 50));
        assert_eq!(death_animation("baby_ignivorus", false), ("die", 80));
        assert_eq!(death_animation("ivy_oleander", false), ("actually_die", 76));
        assert_eq!(death_animation("ivy_oleander", true), ("die", 32));
        assert_eq!(death_animation("moop", false), ("idle", 20));
    }

    #[test]
    fn publishes_flight_and_attack_clips_then_resumes_movement() {
        let ground = EntityView {
            on_ground: true,
            ..EntityView::default()
        };
        let rising = EntityView {
            on_ground: false,
            motion: [0.3, 0.3, 0.0],
            ..ground
        };
        let cruising = EntityView {
            motion: [1.2, 0.0, 0.0],
            ..rising
        };
        let descending = EntityView {
            motion: [0.0, -0.42, 0.0],
            ..rising
        };
        let mut pose = Pose::new(ground);
        assert_eq!(pose.clip(ground, 0, None, None), "idle");
        assert_eq!(pose.clip(rising, 1, Some(false), None), "takeoff");
        assert_eq!(pose.clip(rising, 23, Some(false), None), "takeoff");
        assert_eq!(pose.clip(rising, 24, Some(false), None), "flap");
        assert_eq!(pose.clip(cruising, 37, Some(false), None), "glide");
        assert_eq!(pose.clip(descending, 60, Some(true), None), "landing");
        assert_eq!(pose.clip(ground, 70, None, None), "landed");
        for (attack, clip) in [
            (Attack::Bite, "bite"),
            (Attack::DoubleBite, "double_bite"),
            (Attack::SlashGrab, "cindervane_slash_left"),
            (Attack::MagmaVolley, "magma_volley"),
        ] {
            assert_eq!(pose.clip(ground, 71, None, Some(attack)), clip);
        }
        assert_eq!(pose.clip(ground, 100, None, None), "idle");

        assert_eq!(
            pose.clip(ground, 101, None, Some(Attack::DoubleBite)),
            "double_bite"
        );
        assert_eq!(
            pose.clip(rising, 102, None, Some(Attack::DoubleBite)),
            "double_bite"
        );
        pose.clip(cruising, 103, None, None);
        assert_eq!(
            pose.clip(cruising, 104, None, Some(Attack::DoubleBite)),
            "double_bite_air"
        );
    }

    #[test]
    fn display_stack_keeps_the_body_item_and_companion_clip() {
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&body_stack(
            "cindervane",
            "takeoff".into(),
            &Appearance::default(),
            RigLink {
                owner: 42,
                mount: 42,
                sneak_descends: true,
                dying: false,
                pitch_key: Some(true),
                dive_hold: Some(42),
                bank: Some([10.0, 20.0]),
                beaming: false,
            },
            false,
            3,
        ))
        .unwrap();
        assert_eq!(stack["id"], Value::String(MODELS[0].0.to_owned()));
        let Value::Compound(components) = &stack["components"] else {
            panic!("display stack is missing its components");
        };
        let Value::Compound(custom) = &components["minecraft:custom_data"] else {
            panic!("display stack is missing its custom data");
        };
        assert_eq!(
            custom["moddedmc:rig_clip"],
            Value::String("animation.cindervane.takeoff".to_owned())
        );
        assert!(!custom.contains_key("moddedmc:rig_clips"));
        assert_eq!(custom["moddedmc:rig_mount"], Value::Int(42));
        assert_eq!(
            custom["moddedmc:rig_sneak_action"],
            Value::String("saintsdragons:descend".to_owned())
        );
        assert_eq!(custom["moddedmc:rig_equipment"], Value::Int(3));
        assert_eq!(custom["moddedmc:rig_pitch_key"], Value::Byte(1));
        assert_eq!(custom["moddedmc:rig_dive_hold"], Value::Int(42));
        assert_eq!(custom["moddedmc:rig_bank_previous"], Value::Float(10.0));
        assert_eq!(custom["moddedmc:rig_bank"], Value::Float(20.0));
    }

    #[test]
    fn display_stack_syncs_concurrent_clips_with_the_legacy_fallback() {
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&body_stack(
            "varasuchus",
            RigAnimation {
                clip: "bite2",
                layers: Some(AnimationLayers {
                    movement: Some("run2"),
                    action: Some("bite2"),
                    fast_action: Some("claw_left"),
                    ..Default::default()
                }),
            },
            &Appearance::default(),
            RigLink {
                owner: 42,
                mount: 42,
                sneak_descends: false,
                dying: false,
                pitch_key: None,
                dive_hold: None,
                bank: None,
                beaming: false,
            },
            false,
            0,
        ))
        .unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("display stack is missing its components");
        };
        let Value::Compound(custom) = &components["minecraft:custom_data"] else {
            panic!("display stack is missing its custom data");
        };
        assert_eq!(
            custom["moddedmc:rig_clip"],
            Value::String("animation.varasuchus.bite2".into())
        );
        assert_eq!(
            custom["moddedmc:rig_clips"],
            Value::Compound(HashMap::from([
                (
                    "movement".into(),
                    Value::String("animation.varasuchus.run2".into())
                ),
                (
                    "varasuchusAction".into(),
                    Value::String("animation.varasuchus.bite2".into())
                ),
                (
                    "varasuchusFastAction".into(),
                    Value::String("animation.varasuchus.claw_left".into())
                ),
            ]))
        );
    }

    #[test]
    fn raevyx_beam_metadata_is_independent_of_animation() {
        for (clip, beaming) in [("hurt", true), ("lightning_beaming", false)] {
            let stack: HashMap<String, Value> = fastnbt::from_bytes(&body_stack(
                "raevyx",
                clip.into(),
                &Appearance::default(),
                RigLink {
                    owner: 42,
                    mount: 42,
                    dying: false,
                    pitch_key: None,
                    dive_hold: None,
                    bank: None,
                    beaming,
                    sneak_descends: false,
                },
                false,
                0,
            ))
            .unwrap();
            let Value::Compound(components) = &stack["components"] else {
                panic!()
            };
            let Value::Compound(custom) = &components["minecraft:custom_data"] else {
                panic!()
            };
            assert_eq!(
                custom["moddedmc:rig_beaming"],
                Value::Byte(i8::from(beaming))
            );
        }
    }

    #[test]
    fn flight_moves_wing_rotations_without_moving_their_hinges() {
        let view = EntityView {
            yaw: 90.0,
            ..EntityView::default()
        };
        let first = frames(view, 0, false, 0.0, 0.0);
        let next = frames(view, 5, false, 0.0, 0.0);
        assert_ne!(first[3].rotation, next[3].rotation);
        assert_ne!(first[4].rotation, next[4].rotation);
        for sample in [first, next] {
            assert_eq!(sample[3].position[1], sample[4].position[1]);
            assert!((sample[3].position[2] - sample[4].position[2]).abs() > 0.9);
        }
    }
}
