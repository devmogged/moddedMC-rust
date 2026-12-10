use crate::damage::{Wreck, sail_max_health};
use serde::{Deserialize, Serialize};

pub const WOODS: [&str; 11] = [
    "oak", "spruce", "birch", "jungle", "acacia", "dark_oak", "mangrove", "cherry", "bamboo",
    "warped", "crimson",
];
pub const TYPES: [&str; 7] = [
    "cog", "brigg", "galley", "dhow", "drakkar", "caravel", "galleon",
];

// Fabric ModEntityTypesImpl.java:69-108; the actual entity body is distinct
// from the broad multipart collision envelope.
pub(crate) fn carrier_width(kind: usize) -> Option<f64> {
    match kind {
        0 | 3 => Some(1.),
        1 | 2 | 4 | 5 | 6 => Some(3.5),
        _ => None,
    }
}
pub const SAIL_COLORS: [&str; 16] = [
    "white",
    "orange",
    "magenta",
    "light_blue",
    "yellow",
    "lime",
    "pink",
    "gray",
    "light_gray",
    "cyan",
    "purple",
    "blue",
    "brown",
    "green",
    "red",
    "black",
];

#[derive(Clone, Copy)]
pub struct Profile {
    pub health: f32,
    pub speed: f64,
    pub rotation_attribute: f64,
    pub seats: usize,
    pub width: f32,
    pub length: f32,
    pub cannons: u8,
    pub oars: f64,
}

pub fn profile(kind: usize) -> Option<Profile> {
    let (health, speed, turn, seats, width, length, cannons, oars) = match kind {
        0 => (400., 27., 4., 11, 3., 5., 4, 0.),
        1 => (500., 30., 3., 17, 4., 8., 6, 0.),
        2 => (200., 35., 5., 12, 3., 7., 2, 0.85),
        3 => (200., 32., 4.5, 12, 3., 6., 4, 0.),
        4 => (200., 28., 5., 15, 3., 7., 0, 0.75),
        5 => (250., 32., 4.75, 10, 3., 6., 4, 0.),
        6 => (700., 25., 1.5, 34, 5., 10., 10, 0.),
        _ => return None,
    };
    Some(Profile {
        health,
        speed: speed / 69.,
        rotation_attribute: turn,
        seats,
        width,
        length,
        cannons,
        oars,
    })
}

/// Released gun mount pairs, in slot order (right then left).
pub fn muzzle(
    kind: usize,
    slot: usize,
    position: [f64; 3],
    yaw: f64,
    offset: f64,
    pitch: f64,
) -> Option<([f64; 3], [f64; 3])> {
    let anchor = cannon_anchor(kind, slot)?;
    let side = if slot.is_multiple_of(2) { 1. } else { -1. };
    let hull_yaw = yaw.to_radians();
    let gun_yaw = (yaw + 90. * side + offset).to_radians();
    let pitch = pitch.to_radians();
    let direction = [
        -gun_yaw.sin() * pitch.cos(),
        -pitch.sin(),
        gun_yaw.cos() * pitch.cos(),
    ];
    let pivot = [
        position[0] + anchor[0] * hull_yaw.cos()
            - anchor[2] * hull_yaw.sin()
            - gun_yaw.sin() * 0.195,
        position[1] + anchor[1] - 0.63375,
        position[2]
            + anchor[2] * hull_yaw.cos()
            + anchor[0] * hull_yaw.sin()
            + gun_yaw.cos() * 0.195,
    ];
    Some((
        std::array::from_fn(|i| pivot[i] + direction[i] * 1.0775),
        direction,
    ))
}

pub(crate) fn cannon_anchor(kind: usize, slot: usize) -> Option<[f64; 3]> {
    let (mounts, height, height_offset): (&[[f64; 3]], _, _) = match kind {
        0 => (&[[1.4, 0.2, 0.6], [-0.6, 0.2, 0.6]], 3.1, 0.5),
        1 => (
            &[[1.4, -0.1, 0.75], [-0.1, -0.1, 0.85], [-1.5, -0.1, 0.75]],
            2.7,
            -0.25,
        ),
        2 => (&[[-1.2, 0., 0.6]], 3.15, 0.25),
        3 => (&[[1.4, 0.4, 0.6], [-0.6, 0.4, 0.6]], 2.5, 0.25),
        5 => (&[[0.75, 0.46, 0.8], [-1.3, 0.46, 0.8]], 2.15, 0.25),
        6 => (
            &[
                [0.7, 1., 1.5],
                [-1.05, 1., 1.5],
                [1.6, 0.1, 1.2],
                [-0.2, 0.1, 1.5],
                [-1.9, 0.1, 1.2],
            ],
            2.7,
            0.25,
        ),
        _ => return None,
    };
    let [along, vertical, across] = *mounts.get(slot / 2)?;
    let side = if slot.is_multiple_of(2) { 1. } else { -1. };
    Some([
        -1.3 * across * side,
        height + 1.3 * (vertical - height_offset),
        -1.3 * along,
    ])
}

pub fn parse_item(item: &str) -> Option<(usize, usize)> {
    let (wood, kind) = item.strip_prefix("smallships:")?.rsplit_once('_')?;
    Some((
        WOODS.iter().position(|w| *w == wood)?,
        TYPES.iter().position(|k| *k == kind)?,
    ))
}

/// Physical geometry of a dockyard add-on, saved with the job and actor.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct HullGeometry {
    pub carrier_width: f64,
    pub hull_parts: Vec<[f64; 5]>,
    pub mast_parts: Vec<[f64; 5]>,
}

const ADDON_PART_Y_LIMIT: f64 = 8.;
const ADDON_PART_HEIGHT_LIMIT: f64 = 24.;
pub(crate) const ADDON_VERTICAL_SPAN: f64 = 2. * ADDON_PART_Y_LIMIT + ADDON_PART_HEIGHT_LIMIT;

impl HullGeometry {
    pub fn valid(&self) -> bool {
        (0.25..=4.).contains(&self.carrier_width)
            && !self.hull_parts.is_empty()
            && self.hull_parts.len() + self.mast_parts.len() <= 32
            && self.hull_parts.iter().chain(&self.mast_parts).all(
                |&[fore, vertical, lateral, width, height]| {
                    (0.0625..=8.).contains(&width)
                        && (0.0625..=ADDON_PART_HEIGHT_LIMIT).contains(&height)
                        && (-ADDON_PART_Y_LIMIT..=ADDON_PART_Y_LIMIT).contains(&vertical)
                        // Keep this hull inside the dockyard's candidate padding.
                        && fore.hypot(lateral) + width * 0.5 <= 8.5
                },
            )
    }
}

fn is_zero(ticks: &u16) -> bool {
    *ticks == 0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Ship {
    pub wood: usize,
    pub kind: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addon_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) geometry: Option<HullGeometry>,
    pub yaw: f32,
    pub speed: f64,
    pub rudder: f64,
    pub sail: u8,
    pub sail_cooldown: u16,
    // Signed remaining obstacle hold ticks: positive for ahead, negative for astern.
    #[serde(default)]
    obstacle_hold: i8,
    pub health: f32,
    // Snapshot of the maximum used to derive saved remaining health.
    // Pre-override saves use the released hull default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hull_max: Option<f32>,
    // The release accumulates damage rather than repeatedly subtracting HP.
    // Old saves contain only remaining health.
    #[serde(default)]
    pub hull_damage: Option<f32>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub(crate) hull_fire_ticks: u16,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) removal: Option<crate::damage::Removal>,
    #[serde(default)]
    pub upgrades: [bool; 3],
    #[serde(default)]
    pub sail_health: Option<f32>,
    #[serde(default)]
    pub sail_color: u8,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub staff_banner: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sail_banner: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub banner_return: Option<Vec<u8>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub custom_name: Option<String>,
    #[serde(default)]
    pub wreck: Wreck,
}

pub struct ShipMotion {
    pub motion: [f64; 3],
    pub intermediate_sail: Option<u8>,
}

impl Ship {
    pub fn new(wood: usize, kind: usize, yaw: f32) -> Option<Self> {
        WOODS.get(wood)?;
        profile(kind)?;
        let max = crate::config::get().max_health(kind);
        Some(Self {
            wood,
            kind,
            addon_id: None,
            geometry: None,
            yaw,
            speed: 0.,
            rudder: 0.,
            sail: 0,
            sail_cooldown: 0,
            obstacle_hold: 0,
            health: max,
            hull_max: Some(max),
            hull_damage: Some(0.),
            hull_fire_ticks: 0,
            removal: None,
            upgrades: [false; 3],
            sail_health: Some(sail_max_health(kind)),
            sail_color: 0,
            staff_banner: None,
            sail_banner: None,
            banner_return: None,
            custom_name: None,
            wreck: Wreck::Afloat,
        })
    }

    pub(crate) fn hull_parts(&self) -> &[[f64; 5]] {
        self.geometry.as_ref().map_or_else(
            || crate::dockyard::hull_parts(self.kind),
            |geometry| geometry.hull_parts.as_slice(),
        )
    }

    pub(crate) fn mast_parts(&self) -> &[[f64; 5]] {
        self.geometry.as_ref().map_or_else(
            || crate::damage::mast_parts(self.kind),
            |geometry| geometry.mast_parts.as_slice(),
        )
    }

    pub(crate) fn physical_carrier_width(&self) -> f64 {
        self.geometry.as_ref().map_or_else(
            || carrier_width(self.kind).expect("validated ship"),
            |geometry| geometry.carrier_width,
        )
    }

    pub(crate) fn max_sail_hp(&self) -> f32 {
        100. * self.mast_parts().len().max(1) as f32
    }

    pub fn valid(&self) -> bool {
        self.wood < WOODS.len()
            && self.addon_id.as_deref().is_none_or(crate::construction::addon_id_valid)
            && self.geometry.as_ref().is_none_or(|geometry| self.addon_id.is_some() && geometry.valid())
            && profile(self.kind).is_some_and(|p| {
                let max_cannon_factor = if self.kind == 6 {
                    1.
                } else {
                    1. + 5. * f64::from(p.cannons)
                };
                let max = self.saved_hull_max();
                let upgrade_speed = if self.upgrades[1] { 15.53 } else { 1. };
                let upgrade_rotation = if self.upgrades[2] { 15.53 } else { 1. };
                (1. ..=155300.).contains(&max)
                    && self.health.is_finite()
                    && self.health <= max
                    && self.hull_damage.is_none_or(|damage| {
                        damage.is_finite() && damage >= 0. && self.health == max - damage
                    })
                    && (!self.wreck.afloat() || self.health >= 0.)
                    && self.wreck.valid()
                    && (0. ..=self.max_sail_hp()).contains(&self.sail_hp())
                    // The configured maximum is 100 km/h. Maximum biome and cargo
                    // factors are each six; the cannon bonus can add five times the mount count.
                    && self.speed.abs() <= (100. / 69.) * 36. * max_cannon_factor * upgrade_speed + 0.1
                    // SmallShipsConfig.java:106 and Ship.java:365-367 allow 100 * 0.1 + 1.8.
                    && self.rudder.abs() <= 1.8 + 10. * upgrade_rotation
            })
            && self.yaw.is_finite()
            && self.sail <= 4
            && self.hull_fire_ticks <= 300
            && (-10..=10).contains(&self.obstacle_hold)
            && usize::from(self.sail_color) < SAIL_COLORS.len()
            && self
                .staff_banner
                .as_deref()
                .is_none_or(crate::banner::valid_bytes)
            && self.sail_banner.as_deref().is_none_or(crate::banner::valid_bytes)
            && self
                .banner_return
                .as_deref()
                .is_none_or(crate::banner::valid_bytes)
    }

    pub fn sail_color_name(&self) -> &'static str {
        SAIL_COLORS[usize::from(self.sail_color)]
    }

    pub fn saved_hull_max(&self) -> f32 {
        self.hull_max
            .unwrap_or_else(|| profile(self.kind).expect("validated hull").health)
    }

    pub fn upgrade_factor(&self, index: usize, config: &crate::config::Config) -> f64 {
        if !config.ship_upgrade_enable || !self.upgrades[index] {
            return 1.;
        }
        let percent = [
            config.ship_upgrade_iron_scantlings_health,
            config.ship_upgrade_cotton_sails_speed,
            config.ship_upgrade_copper_plating_rotation,
        ][index];
        1. + percent / 100.
    }

    // Hull damage is absolute in the release. Recompute remaining health
    // without healing damage when the base attributes or upgrades change.
    pub fn refresh_hull(&mut self, config: &crate::config::Config) -> bool {
        let old = self.saved_hull_max();
        let max = config.max_health(self.kind) * self.upgrade_factor(0, config) as f32;
        if old == max {
            return false;
        }
        let damage = self.hull_damage.unwrap_or(old - self.health);
        self.hull_max = Some(max);
        self.hull_damage = Some(damage);
        self.health = max - damage;
        if self.health < 0. && self.wreck.afloat() {
            self.wreck = Wreck::Sinking {
                animation: 0,
                ticks: 0,
            };
            self.speed = 0.;
            self.rudder = 0.;
            self.sail = 0;
        }
        true
    }

    pub fn toggle_sail(&mut self) {
        self.sail = if self.sail == 0 { 1 } else { 0 };
    }

    pub fn sail_hp(&self) -> f32 {
        self.sail_health.unwrap_or_else(|| self.max_sail_hp())
    }

    // Sailable.java:50-58 restores the old single-sail pool on load.
    pub fn migrate_sail_pool(&mut self) -> bool {
        let max = self.max_sail_hp();
        if self.geometry.is_none() && self.sail_health == Some(100.) && max > 100. {
            self.sail_health = Some(max);
            true
        } else {
            false
        }
    }

    // Ship.java:342 initializes the cooldown to zero; Sailable.java:46-68
    // saves canvas state, color and health, but not this transient timer.
    pub fn restore_on_load(&mut self) -> bool {
        let had_cooldown = self.sail_cooldown != 0;
        self.sail_cooldown = 0;
        // Ship.java:324-327,639-679: the directional impact hold is transient too.
        let had_obstacle_hold = self.obstacle_hold != 0;
        self.obstacle_hold = 0;
        // Ship.java:583-584,639-679: propulsion and rotation speed are transient.
        let had_motion = self.speed != 0. || self.rudder != 0.;
        self.speed = 0.;
        self.rudder = 0.;
        self.migrate_sail_pool() || had_cooldown || had_obstacle_hold || had_motion
    }

    pub fn tick_obstacle_hold(&mut self) {
        self.obstacle_hold -= self.obstacle_hold.signum();
    }

    /// No self-propelled motion or rudder/canvas input while grounded, towed
    /// or locked for dockyard service. Keep transient timers running.
    pub fn suspend_propulsion(&mut self, has_helm: bool) {
        self.speed = 0.;
        self.rudder = 0.;
        self.sail_cooldown = self.sail_cooldown.saturating_sub(1);
        self.tick_obstacle_hold();
        if !has_helm {
            self.sail = 0;
        }
    }

    // Ship.java:2193-2194 ignores contacts below this speed in either direction.
    pub fn stop_against_obstacle(&mut self) -> bool {
        if self.speed.abs() < 0.0001 {
            return false;
        }
        if self.speed > 0. {
            self.obstacle_hold = 10;
        } else if self.speed < 0. {
            self.obstacle_hold = -10;
        }
        self.speed = 0.;
        self.rudder = 0.;
        true
    }

    pub fn advance_with_cargo(
        &mut self,
        input: Option<i32>,
        installed_cannons: u8,
        cargo_fill: f64,
        wind: crate::wind::Wind,
        water_color: Option<u32>,
        config: &crate::config::Config,
    ) -> ShipMotion {
        let p = profile(self.kind).expect("validated ship");
        use moddedmc_api::abi::{
            PLAYER_INPUT_BACKWARD as BACK, PLAYER_INPUT_FORWARD as FORWARD,
            PLAYER_INPUT_LEFT as LEFT, PLAYER_INPUT_RIGHT as RIGHT,
        };
        self.tick_obstacle_hold();
        let keys = input.unwrap_or_default();
        if input.is_none() {
            self.sail = 0;
        }
        // Ship.java:356-358,843-848 converts the configured attribute before penalties.
        let base_speed = config.max_speed_kmh(self.kind) / 69. * self.upgrade_factor(1, config);
        // Each mounted gun costs the configured percentage; galleons are exempt.
        let max_speed = if self.kind == 6 {
            base_speed
        } else {
            base_speed
                * (1.
                    - f64::from(installed_cannons.min(p.cannons))
                        * config.ship_general_cannon_modifier
                        / 100.)
        };
        // Ship.java:843-848 multiplies the cargo factor with the other modifiers.
        let max_speed = max_speed * config.cargo_speed_factor(self.kind, cargo_fill);
        let max_speed = max_speed * config.biome_speed_factor(self.kind, water_color);
        let sail_drive = if self.sail > 0 {
            max_speed * f64::from(self.sail) / 4.
                * crate::damage::sail_speed_factor(self, config.sail_damage_enable)
                * wind.sail_factor(self.kind, f64::from(self.yaw), self.sail)
        } else {
            0.
        };
        let oar_drive = if keys & FORWARD != 0 {
            max_speed * p.oars
        } else {
            0.
        };
        // Ship.java:843-848,863-888 applies the signed ceiling even with
        // furled sails, then applies the manual manoeuvring gears.
        let target = sail_drive.max(oar_drive).min(max_speed);
        let target = if self.sail == 0 && keys & BACK != 0 {
            -0.03
        } else if self.sail == 0 && keys & FORWARD != 0 {
            target.max(0.03)
        } else {
            target
        };
        // Ship.java:2190-2213: only suppress drive in the blocked direction.
        let target =
            if (target > 0. && self.obstacle_hold > 0) || (target < 0. && self.obstacle_hold < 0) {
                0.
            } else {
                target
            };
        // Ship.java:1058-1084: accelerate toward a higher setpoint, ramp
        // into reverse, otherwise apply resistance toward zero (even at the
        // setpoint). Do not clamp the resistance step to the setpoint.
        let acceleration = config.acceleration(self.kind);
        self.speed = if self.speed < target {
            (self.speed + acceleration).min(target)
        } else if target < 0. {
            (self.speed - acceleration).max(target)
        } else {
            (self.speed - 0.007 * 0.8).max(0.)
        };
        // The release applies the turning penalty to the previous rudder,
        // then changes the rudder, then changes the sail for the next tick.
        if keys & (LEFT | RIGHT) != 0 {
            self.speed *= 1. - self.rudder.abs() * 0.02;
        }
        self.rudder -= self.rudder.clamp(-0.0175, 0.0175);
        // Ship.java:370-371,849-851,893-907 converts the attribute to a per-tick step.
        let rotation_factor = self.upgrade_factor(2, config);
        let rotation_step = config.rotation_acceleration(self.kind) / 8. * rotation_factor;
        let max_rotation = 1.8 + (config.max_rotation_speed(self.kind) - 1.8) * rotation_factor;
        // Ship.java:896-905 only accelerates while below the directional cap.
        if keys & RIGHT != 0 && self.rudder < max_rotation {
            self.rudder = (self.rudder + rotation_step).min(max_rotation);
        }
        if keys & LEFT != 0 && self.rudder > -max_rotation {
            self.rudder = (self.rudder - rotation_step).max(-max_rotation);
        }
        self.yaw = (self.yaw + self.rudder as f32).rem_euclid(360.);
        let mut intermediate_sail = None;
        if self.sail > 0 {
            // Sailable.java:70-99 checks each direction independently.
            // A configured zero cooldown allows both changes in one tick.
            let initial_sail = self.sail;
            if keys & FORWARD != 0 && self.sail < 4 && self.sail_cooldown == 0 {
                self.sail += 1;
                self.sail_cooldown = config.ship_general_sail_cooldown;
            }
            if keys & BACK != 0 && self.sail > 1 && self.sail_cooldown == 0 {
                if self.sail != initial_sail {
                    intermediate_sail = Some(self.sail);
                }
                self.sail -= 1;
                self.sail_cooldown = config.ship_general_sail_cooldown;
            }
        }
        // Ship.java:400,436 and Sailable.java:33-34: tick the cooldown
        // after the boat control pass, including a newly set cooldown.
        self.sail_cooldown = self.sail_cooldown.saturating_sub(1);
        let yaw = f64::from(self.yaw).to_radians();
        ShipMotion {
            motion: [-yaw.sin() * self.speed, 0., yaw.cos() * self.speed],
            intermediate_sail,
        }
    }
}
