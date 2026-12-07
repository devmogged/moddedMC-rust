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

    #[cfg(test)]
    pub fn advance(&mut self, input: Option<i32>, installed_cannons: u8) -> [f64; 3] {
        self.advance_with_cargo(
            input,
            installed_cannons,
            0.,
            crate::wind::Wind::CALM,
            None,
            &crate::config::Config::default(),
        )
        .motion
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

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::abi::{PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD};

    fn assert_cruising(speed: f64, target: f64) {
        assert!(speed <= target + 1e-9 && speed >= target - 0.0056 - 1e-9);
    }

    #[test]
    fn release_mounts_face_opposite_sides_and_follow_hull_heading() {
        for kind in 0..TYPES.len() {
            let capacity = usize::from(profile(kind).unwrap().cannons);
            for slot in (0..capacity).step_by(2) {
                let (right, right_dir) = muzzle(kind, slot, [0.; 3], 0., 0., 0.).unwrap();
                let (left, left_dir) = muzzle(kind, slot + 1, [0.; 3], 0., 0., 0.).unwrap();
                assert!(right[0] < 0. && left[0] > 0.);
                assert!((right[0] + left[0]).abs() < 1e-9);
                assert!((right[1] - left[1]).abs() < 1e-9);
                assert!(right_dir[0] < -0.99 && left_dir[0] > 0.99);
                let (_, turned) = muzzle(kind, slot, [0.; 3], 90., 0., -30.).unwrap();
                assert!(turned[2] < -0.8 && turned[1] > 0.49);
            }
            assert!(muzzle(kind, capacity, [0.; 3], 0., 0., 0.).is_none());
        }
    }

    #[test]
    fn item_ids_cover_the_release_and_reject_unknown_woods() {
        for (w, wood) in WOODS.iter().enumerate() {
            for (k, kind) in TYPES.iter().enumerate() {
                assert_eq!(
                    parse_item(&format!("smallships:{wood}_{kind}")),
                    Some((w, k))
                );
            }
        }
        assert_eq!(parse_item("smallships:pale_oak_cog"), None);
        assert_eq!(parse_item("other:oak_cog"), None);
    }

    #[test]
    fn sails_reef_and_furl_without_a_driver() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.toggle_sail();
        for _ in 0..120 {
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        }
        assert_eq!(ship.sail, 4);
        assert_cruising(ship.speed, profile(0).unwrap().speed);
        ship.advance(None, 0);
        assert_eq!(ship.sail, 0);
        for _ in 0..100 {
            ship.advance(None, 0);
        }
        assert_eq!(ship.speed, 0.);
    }

    #[test]
    fn idle_helm_keeps_canvas_but_stops_using_expired_keys() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.sail = 2;
        let yaw = ship.yaw;
        for _ in 0..40 {
            ship.advance(Some(0), 0);
        }
        assert_eq!(ship.sail, 2);
        assert_eq!(ship.yaw, yaw);
        assert!(ship.speed > 0.);
        ship.advance(None, 0);
        assert_eq!(ship.sail, 0);
    }

    #[test]
    fn suspended_drive_does_not_turn_or_change_canvas_with_a_helm() {
        let mut ship = Ship::new(0, 0, 45.).unwrap();
        ship.sail = 3;
        ship.speed = 0.3;
        ship.rudder = 1.;
        ship.sail_cooldown = 2;
        ship.obstacle_hold = -2;
        ship.suspend_propulsion(true);
        assert_eq!(
            (ship.speed, ship.rudder, ship.yaw, ship.sail),
            (0., 0., 45., 3)
        );
        assert_eq!((ship.sail_cooldown, ship.obstacle_hold), (1, -1));
        ship.suspend_propulsion(false);
        assert_eq!(ship.sail, 0);
    }

    #[test]
    fn sail_controls_preserve_stage_cooldown_and_reverse_priority_on_every_hull() {
        let both = PLAYER_INPUT_FORWARD | PLAYER_INPUT_BACKWARD;
        for kind in 0..TYPES.len() {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            for _ in 0..20 {
                ship.advance(Some(both), 0);
            }
            assert!((ship.speed + 0.03).abs() < 1e-8);
            ship.toggle_sail();
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            assert_eq!(ship.sail, 2);
            for _ in 0..29 {
                ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
                assert_eq!(ship.sail, 2);
            }
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            assert_eq!(ship.sail, 3);
            for _ in 0..30 {
                ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            }
            assert_eq!(ship.sail, 4);
            for _ in 0..30 {
                ship.advance(Some(both), 0);
            }
            assert_eq!(ship.sail, 3);
            for _ in 0..60 {
                ship.advance(Some(PLAYER_INPUT_BACKWARD), 0);
            }
            assert_eq!(ship.sail, 1);
            assert!(ship.speed > 0.);
            ship.advance(None, 0);
            assert_eq!(ship.sail, 0);
        }
    }

    #[test]
    fn obstacle_stop_blocks_only_the_impact_direction_temporarily() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.speed = 0.2;
        ship.rudder = 0.5;
        ship.stop_against_obstacle();
        assert_eq!(ship.speed, 0.);
        assert_eq!(ship.rudder, 0.);
        for _ in 0..9 {
            ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
            assert_eq!(ship.speed, 0.);
        }
        ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        assert!(ship.speed > 0.);

        ship.stop_against_obstacle();
        ship.advance(Some(PLAYER_INPUT_BACKWARD), 0);
        assert!(ship.speed < 0.);
        ship.stop_against_obstacle();
        ship.advance(Some(PLAYER_INPUT_BACKWARD), 0);
        assert_eq!(ship.speed, 0.);
        ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        assert!(ship.speed > 0.);
    }

    #[test]
    fn obstacle_contact_ignores_negligible_speed_in_both_directions() {
        for direction in [-1., 1.] {
            let mut ship = Ship::new(0, 0, 0.).unwrap();
            ship.speed = direction * 0.00005;
            ship.rudder = 0.5;
            assert!(!ship.stop_against_obstacle());
            assert_eq!(ship.obstacle_hold, 0);
            assert!((ship.speed - direction * 0.00005).abs() < 1e-9);
            assert!((ship.rudder - 0.5).abs() < 1e-9);

            ship.speed = direction * 0.0001;
            assert!(ship.stop_against_obstacle());
            assert_eq!(ship.obstacle_hold, direction as i8 * 10);
            assert!(ship.speed.abs() < 1e-9);
            assert!(ship.rudder.abs() < 1e-9);
        }
    }

    #[test]
    fn configured_acceleration_applies_to_each_hull_in_both_directions() {
        use crate::{config::Config, wind::Wind};
        use moddedmc_api::abi::{PLAYER_INPUT_BACKWARD, PLAYER_INPUT_FORWARD};
        let config: Config = serde_json::from_str(
            r#"{"shipAttributeCogAcceleration":0.02,"shipAttributeGalleonAcceleration":0}"#,
        )
        .unwrap();
        for (kind, expected) in [0.02, 0.01, 0.01, 0.01, 0.01, 0.01, 0.]
            .into_iter()
            .enumerate()
        {
            for (input, sign) in [(PLAYER_INPUT_FORWARD, 1.), (PLAYER_INPUT_BACKWARD, -1.)] {
                let mut ship = Ship::new(0, kind, 0.).unwrap();
                ship.advance_with_cargo(Some(input), 0, 0., Wind::CALM, None, &config);
                assert!((ship.speed - sign * expected).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn configured_rotation_acceleration_controls_both_turn_directions() {
        use crate::{config::Config, wind::Wind};
        use moddedmc_api::abi::{PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT};
        let config: Config = serde_json::from_str(
            r#"{"shipAttributeCogRotationAcceleration":100,"shipAttributeGalleonRotationAcceleration":0}"#,
        )
        .unwrap();
        for (kind, attribute) in [100., 0.6, 0.9, 0.75, 0.75, 0.75, 0.]
            .into_iter()
            .enumerate()
        {
            for (input, sign) in [(PLAYER_INPUT_RIGHT, 1.), (PLAYER_INPUT_LEFT, -1.)] {
                let mut ship = Ship::new(0, kind, 0.).unwrap();
                ship.advance_with_cargo(Some(input), 0, 0., Wind::CALM, None, &config);
                let expected = (attribute / 8_f64).min(config.max_rotation_speed(kind));
                assert!((ship.rudder - sign * expected).abs() < 1e-9);
                assert!(ship.valid());
            }
        }
    }

    #[test]
    fn configured_max_rotation_speed_caps_both_directions_and_survives_reload() {
        use crate::{config::Config, wind::Wind};
        use moddedmc_api::abi::{PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT};
        let config: Config = serde_json::from_str(
            r#"{"shipAttributeCogMaxRotationSpeed":100,"shipAttributeGalleonMaxRotationSpeed":0}"#,
        )
        .unwrap();
        for (kind, expected) in [11.8, 2.1, 2.3, 2.25, 2.3, 2.275, 1.8]
            .into_iter()
            .enumerate()
        {
            for (input, sign) in [(PLAYER_INPUT_RIGHT, 1.), (PLAYER_INPUT_LEFT, -1.)] {
                let mut ship = Ship::new(0, kind, 0.).unwrap();
                for _ in 0..250 {
                    ship.advance_with_cargo(Some(input), 0, 0., Wind::CALM, None, &config);
                }
                assert!((ship.rudder - sign * expected).abs() < 1e-9);
                let restored: Ship =
                    fastnbt::from_bytes(&fastnbt::to_bytes(&ship).unwrap()).unwrap();
                assert!(restored.valid());
                assert!((restored.rudder - ship.rudder).abs() < 1e-9);
                ship.rudder = sign * 11.81;
                assert!(!ship.valid());
            }
        }
    }

    #[test]
    fn mounted_guns_reduce_speed_except_on_galleons() {
        for kind in 0..TYPES.len() {
            let p = profile(kind).unwrap();
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            ship.sail = 4;
            for _ in 0..200 {
                ship.advance(Some(0), p.cannons);
            }
            let factor = if kind == 6 {
                1.
            } else {
                1. - f64::from(p.cannons) * 0.025
            };
            assert_cruising(ship.speed, p.speed * factor);
        }
    }

    #[test]
    fn wind_limits_canvas_but_oars_still_propel_the_hull() {
        use crate::{config::Config, wind::Wind};
        let config = Config::default();
        let head = Wind {
            direction: -180.,
            strength: 1.,
        };
        let tail = Wind {
            direction: 0.,
            strength: 1.,
        };
        let mut galleon = Ship::new(0, 6, 0.).unwrap();
        galleon.sail = 4;
        for _ in 0..200 {
            galleon.advance_with_cargo(Some(0), 0, 0., head, None, &config);
        }
        assert_eq!(galleon.speed, 0.);
        for _ in 0..200 {
            galleon.advance_with_cargo(Some(0), 0, 0., tail, None, &config);
        }
        assert_cruising(galleon.speed, profile(6).unwrap().speed);
        let mut galley = Ship::new(0, 2, 0.).unwrap();
        galley.sail = 4;
        for _ in 0..200 {
            galley.advance_with_cargo(Some(PLAYER_INPUT_FORWARD), 0, 0., head, None, &config);
        }
        let p = profile(2).unwrap();
        assert_cruising(galley.speed, p.speed * p.oars);
        let mut cog = Ship::new(0, 0, 0.).unwrap();
        cog.sail = 1;
        let config = Config {
            ship_general_sail_cooldown: 1000,
            ..config
        };
        cog.advance_with_cargo(Some(PLAYER_INPUT_FORWARD), 0, 0., Wind::CALM, None, &config);
        assert_eq!(cog.sail, 2);
        assert_eq!(cog.sail_cooldown, 999);
    }

    #[test]
    fn biome_boost_and_penalty_survive_state_validation() {
        let config = crate::config::Config::default();
        let mut cog = Ship::new(0, 0, 0.).unwrap();
        cog.sail = 4;
        let base = profile(0).unwrap().speed;
        for (color, factor) in [(4_099_999, 1.2), (4_300_001, 0.8)] {
            for _ in 0..400 {
                cog.advance_with_cargo(
                    Some(0),
                    2,
                    0.5,
                    crate::wind::Wind::CALM,
                    Some(color),
                    &config,
                );
                assert!(cog.valid());
            }
            assert_cruising(cog.speed, base * 0.95 * 0.95 * factor);
        }
    }

    #[test]
    fn configured_cannon_modifier_scales_speed_and_preserves_galleon_exemption() {
        for (json, factor) in [
            (r#"{"shipGeneralCannonModifier":10}"#, 0.8),
            (r#"{"shipGeneralCannonModifier":-50}"#, 2.),
        ] {
            let config: crate::config::Config = serde_json::from_str(json).unwrap();
            for kind in [0, 6] {
                let mut ship = Ship::new(0, kind, 0.).unwrap();
                ship.sail = 4;
                let base = profile(kind).unwrap().speed;
                for _ in 0..500 {
                    ship.advance_with_cargo(Some(0), 2, 0., crate::wind::Wind::CALM, None, &config);
                }
                assert_cruising(ship.speed, base * if kind == 6 { 1. } else { factor });
                ship.speed = (100. / 69.) * if kind == 6 { 36. } else { 36. * 21. };
                assert!(ship.valid());
                ship.speed += base;
                assert!(!ship.valid());
            }
        }
    }

    #[test]
    fn configured_max_speed_is_independent_for_each_hull() {
        use crate::{config::Config, wind::Wind};
        let config: Config = serde_json::from_str(
            r#"{"shipAttributeCogMaxSpeed":100,"shipAttributeGalleyMaxSpeed":0}"#,
        )
        .unwrap();
        for kind in 0..7 {
            let mut ship = Ship::new(0, kind, 0.).unwrap();
            ship.sail = 4;
            for _ in 0..300 {
                ship.advance_with_cargo(Some(0), 0, 0., Wind::CALM, None, &config);
            }
            let expected = match kind {
                0 => 100. / 69.,
                2 => 0.,
                _ => profile(kind).unwrap().speed,
            };
            assert_cruising(ship.speed, expected);
            assert!(ship.valid());
        }
    }

    #[test]
    fn configured_cargo_boost_combines_with_biome_and_validates_saved_speed() {
        let config = crate::config::Config {
            ship_general_container_modifier: -500.,
            ship_general_biome_modifier: 500.,
            ..Default::default()
        };
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.sail = 4;
        let target = profile(0).unwrap().speed * 36.;
        for _ in 0..5000 {
            ship.advance_with_cargo(
                Some(0),
                0,
                1.,
                crate::wind::Wind::CALM,
                Some(4_099_999),
                &config,
            );
            assert!(ship.valid());
        }
        assert_cruising(ship.speed, target);
        let restored: Ship = fastnbt::from_bytes(&fastnbt::to_bytes(&ship).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.speed, ship.speed);
    }

    #[test]
    fn signed_propulsion_ceiling_applies_before_manoeuvring_gears() {
        let config = crate::config::Config {
            ship_general_container_modifier: 200.,
            ..Default::default()
        };
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        for (input, expected) in [
            (0, -profile(0).unwrap().speed),
            (PLAYER_INPUT_FORWARD, 0.03),
            (PLAYER_INPUT_BACKWARD, -0.03),
        ] {
            ship.speed = 0.;
            ship.sail = 0;
            for _ in 0..100 {
                ship.advance_with_cargo(Some(input), 0, 1., crate::wind::Wind::CALM, None, &config);
            }
            assert!((ship.speed - expected).abs() < 0.006);
        }
    }

    #[test]
    fn speed_resistance_crosses_setpoint_then_accelerates_back() {
        // Ship.java:1058-1084,2287-2289: resistance is toward zero, not
        // toward the requested speed, including when exactly at cruise.
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.sail = 4;
        let target = profile(0).unwrap().speed;
        ship.speed = target + 0.002;
        ship.advance(Some(0), 0);
        assert!((ship.speed - (target - 0.0036)).abs() < 1e-9);
        ship.advance(Some(0), 0);
        assert_eq!(ship.speed, target);
        ship.advance(Some(0), 0);
        assert!((ship.speed - (target - 0.0056)).abs() < 1e-9);
    }

    #[test]
    fn sail_cooldown_expires_after_the_control_pass() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.sail = 2;
        ship.sail_cooldown = 1;
        ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        assert_eq!(ship.sail, 2);
        assert_eq!(ship.sail_cooldown, 0);
        ship.advance(Some(PLAYER_INPUT_FORWARD), 0);
        assert_eq!(ship.sail, 3);
        assert_eq!(ship.sail_cooldown, 29);
    }

    #[test]
    fn zero_sail_cooldown_allows_both_direction_requests() {
        // Sailable.java:70-99: forward and backward are separate checks.
        let config = crate::config::Config {
            ship_general_sail_cooldown: 0,
            ..Default::default()
        };
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        for (start, expected, intermediate) in [
            (1, 1, Some(2)),
            (2, 2, Some(3)),
            (3, 3, Some(4)),
            (4, 3, None),
        ] {
            ship.sail = start;
            let step = ship.advance_with_cargo(
                Some(PLAYER_INPUT_FORWARD | PLAYER_INPUT_BACKWARD),
                0,
                0.,
                crate::wind::Wind::CALM,
                None,
                &config,
            );
            assert_eq!(ship.sail, expected);
            assert_eq!(step.intermediate_sail, intermediate);
        }
    }

    #[test]
    fn legacy_single_sail_pool_is_restored_only_for_multi_mast_hulls() {
        for kind in 0..TYPES.len() {
            let max = sail_max_health(kind);
            for saved in [None, Some(0.), Some(99.), Some(100.)] {
                let mut ship = Ship::new(0, kind, 0.).unwrap();
                ship.sail_health = saved;
                let mut loaded: Ship =
                    serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
                let migrate = saved == Some(100.) && max > 100.;
                assert_eq!(loaded.migrate_sail_pool(), migrate);
                let expected = if migrate { max } else { saved.unwrap_or(max) };
                assert!((loaded.sail_hp() - expected).abs() < 1e-5);
                assert!(loaded.valid());
                assert!(!loaded.migrate_sail_pool());
            }
        }
    }

    #[test]
    fn sail_cooldown_resets_on_actor_load_but_not_payload_reads() {
        let mut ship = Ship::new(0, 1, 0.).unwrap();
        ship.sail = 2;
        ship.sail_cooldown = 1000;
        ship.sail_health = Some(100.);
        let mut loaded: Ship = serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert_eq!(loaded.sail_cooldown, 1000);
        assert!(loaded.restore_on_load());
        assert_eq!(loaded.sail_cooldown, 0);
        assert_eq!(loaded.sail, 2);
        assert!((loaded.sail_hp() - sail_max_health(loaded.kind)).abs() < 1e-5);
        assert!(!loaded.restore_on_load());

        loaded.sail_cooldown = 1000;
        assert!(loaded.restore_on_load());
        assert_eq!(loaded.sail_cooldown, 0);
    }

    #[test]
    fn obstacle_hold_resets_only_on_actor_load() {
        for (speed, input) in [(0.2, PLAYER_INPUT_FORWARD), (-0.03, PLAYER_INPUT_BACKWARD)] {
            let mut ship = Ship::new(0, 0, 0.).unwrap();
            ship.speed = speed;
            ship.stop_against_obstacle();
            let mut loaded: Ship =
                serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
            assert_ne!(loaded.obstacle_hold, 0);
            loaded.advance(Some(input), 0);
            assert!(loaded.speed.abs() < 1e-9);
            assert!(loaded.restore_on_load());
            assert_eq!(loaded.obstacle_hold, 0);
            assert!(!loaded.restore_on_load());
            loaded.advance(Some(input), 0);
            assert!(loaded.speed * speed > 0.);
        }
    }

    #[test]
    fn propulsion_and_rudder_reset_only_on_actor_load() {
        for (speed, rudder) in [(0.2, 1.5), (-0.03, 0.), (0., -1.5)] {
            let mut ship = Ship::new(0, 0, 42.).unwrap();
            ship.sail = 2;
            ship.speed = speed;
            ship.rudder = rudder;
            let mut loaded: Ship =
                serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
            assert!((loaded.speed - speed).abs() < 1e-9);
            assert!((loaded.rudder - rudder).abs() < 1e-9);
            assert!(loaded.restore_on_load());
            assert!(loaded.speed.abs() < 1e-9);
            assert!(loaded.rudder.abs() < 1e-9);
            assert!((loaded.yaw - 42.).abs() < 1e-5);
            assert_eq!(loaded.sail, 2);
            assert!(loaded.valid());
            assert!(!loaded.restore_on_load());
        }
    }

    #[test]
    fn saved_ship_roundtrips_and_rejects_corrupt_state() {
        let mut ship = Ship::new(3, 6, 42.).unwrap();
        ship.toggle_sail();
        let restored: Ship = serde_json::from_slice(&serde_json::to_vec(&ship).unwrap()).unwrap();
        assert!(restored.valid());
        assert_eq!(restored.sail, 1);
        ship.kind = 99;
        assert!(!ship.valid());
    }

    #[test]
    fn hull_overrides_and_upgrades_preserve_absolute_damage() {
        let mut ship = Ship::new(0, 0, 0.).unwrap();
        ship.health -= 80.;
        ship.hull_damage = Some(80.);
        let mut config = crate::config::Config {
            ship_attribute_cog_max_health: 600.,
            ..Default::default()
        };
        ship.upgrades = [true; 3];
        assert!(ship.refresh_hull(&config));
        assert!((ship.health - 1120.).abs() < 1e-5);
        assert!(ship.valid());
        assert!((ship.upgrade_factor(1, &config) - 1.1).abs() < 1e-9);
        assert!((ship.upgrade_factor(2, &config) - 1.2).abs() < 1e-9);
        config.ship_upgrade_enable = false;
        assert!(ship.refresh_hull(&config));
        assert!((ship.health - 520.).abs() < 1e-5);
        assert_eq!(ship.hull_damage, Some(80.));
        assert!(ship.valid());
    }
}
