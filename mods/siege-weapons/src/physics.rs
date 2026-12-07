//! Clean-room server-side siege state and ballistic simulation.
//!
//! Reference: Siege Weapons 0.2.5, Modrinth version `wtETPu9o` (ARR).
//! No upstream implementation or assets are included in this crate.

use crate::config::{Config, MAX_BLAST_POWER, MAX_RADIUS, MAX_STAT};
use serde::{Deserialize, Serialize};

pub const STATE_VERSION: u32 = 1;
pub const CATAPULT_HEALTH: f32 = 600.0;
pub const BALLISTA_HEALTH: f32 = 200.0;
pub const BALLISTA_DRAW_TICKS: u16 = 100;
const BOLT_MAX_AGE: u16 = 3200;
pub const BALLISTA_SPEED: f64 = 3.5;
pub const CATAPULT_MIN_SPEED: f64 = 1.5;
pub const CATAPULT_MAX_SPEED: f64 = 3.5;
pub const CATAPULT_CLUSTER_COUNT: usize = 12;

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CartKind {
    Transport,
    SmallHorse,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Cart {
    pub version: u32,
    pub kind: CartKind,
    pub owner: [u8; 16],
    pub health: f32,
    pub speed: f32,
    pub yaw: f32,
    pub steering: f32,
    pub horse_attached: bool,
    pub revision: u64,
    #[serde(default)]
    pub custom_name: Option<String>,
    #[serde(default)]
    pub discard_without_drops: bool,
}

impl Cart {
    pub fn new(kind: CartKind, owner: [u8; 16], yaw: f32) -> Option<Self> {
        let cart = Self {
            version: STATE_VERSION,
            kind,
            owner,
            health: match kind {
                CartKind::Transport => 200.0,
                CartKind::SmallHorse => 250.0,
            },
            speed: 0.0,
            yaw: yaw.rem_euclid(360.0),
            steering: 0.0,
            horse_attached: false,
            revision: 0,
            custom_name: None,
            discard_without_drops: false,
        };
        yaw.is_finite().then_some(cart)
    }

    pub fn validate(&self) -> bool {
        self.version == STATE_VERSION
            && self.health.is_finite()
            && (0.0..=self.max_health()).contains(&self.health)
            && self.speed.is_finite()
            && self.speed.abs() <= self.max_speed()
            && self.yaw.is_finite()
            && (0.0..360.0).contains(&self.yaw)
            && self.steering.is_finite()
            && (-30.0..=30.0).contains(&self.steering)
            && (self.kind == CartKind::SmallHorse || !self.horse_attached)
            && (!self.discard_without_drops || self.health == 0.0)
            && valid_custom_name(self.custom_name.as_deref())
    }

    pub const fn max_health(&self) -> f32 {
        match self.kind {
            CartKind::Transport => 200.0,
            CartKind::SmallHorse => 250.0,
        }
    }

    pub fn max_speed(&self) -> f32 {
        match self.kind {
            CartKind::Transport => 15.0 / 69.0,
            CartKind::SmallHorse => 22.0 / 69.0,
        }
    }

    pub fn set_horse_attached(&mut self, attached: bool) -> bool {
        if self.kind != CartKind::SmallHorse || self.horse_attached == attached {
            return false;
        }
        self.horse_attached = attached;
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// Mirrors AbstractVehicleEntity's acceleration, roll resistance and turn rate.
    /// SmallHorseCartEntity applies its own slower steering return and horse gate.
    pub fn tick(&mut self, flags: i32, has_driver: bool) -> [f64; 3] {
        if !self.validate() || self.health <= 0.0 {
            return [0.0; 3];
        }
        let forward = flags & crate::PLAYER_INPUT_FORWARD != 0;
        let backward = flags & crate::PLAYER_INPUT_BACKWARD != 0;
        let left = flags & crate::PLAYER_INPUT_LEFT != 0;
        let right = flags & crate::PLAYER_INPUT_RIGHT != 0;
        let old = (self.speed, self.yaw, self.steering);
        match self.kind {
            CartKind::Transport => {
                self.speed = approach_zero(self.speed, 0.005);
                if has_driver {
                    if forward {
                        self.speed = (self.speed + 0.01).min(self.max_speed());
                    }
                    if backward {
                        self.speed = (self.speed - 0.01).max(-self.max_speed());
                    }
                    self.steering = match (left, right) {
                        (true, false) => -1.0,
                        (false, true) => 1.0,
                        _ => 0.0,
                    };
                    self.yaw = (self.yaw + self.steering * 0.25).rem_euclid(360.0);
                } else {
                    self.steering = 0.0;
                }
            }
            CartKind::SmallHorse => {
                if !has_driver || !self.horse_attached {
                    self.speed = approach_zero(self.speed, 0.002);
                    self.steering = approach_zero(self.steering, 3.0);
                } else {
                    if forward {
                        self.speed = (self.speed + 0.008).min(self.max_speed());
                    }
                    if backward {
                        self.speed = (self.speed - 0.006).max(0.0);
                    }
                    self.steering = if left {
                        (self.steering - 4.0).max(-30.0)
                    } else if right {
                        (self.steering + 4.0).min(30.0)
                    } else {
                        approach_zero(self.steering, 3.0)
                    };
                    self.yaw = (self.yaw + self.steering * 0.1).rem_euclid(360.0);
                }
            }
        }
        if old != (self.speed, self.yaw, self.steering) {
            self.revision = self.revision.saturating_add(1);
        }
        let radians = f64::from(self.yaw).to_radians();
        let distance = f64::from(self.speed);
        [-radians.sin() * distance, 0.0, radians.cos() * distance]
    }

    pub fn repair(&mut self, amount: u32) -> bool {
        if !self.validate() || self.health <= 0.0 || amount == 0 || self.health >= self.max_health()
        {
            return false;
        }
        self.health = (self.health + amount as f32).min(self.max_health());
        self.revision = self.revision.saturating_add(1);
        true
    }

    pub fn damage(&mut self, amount: f32) -> bool {
        if !amount.is_finite() || amount <= 0.0 || self.health <= 0.0 {
            return false;
        }
        self.health = (self.health - amount).max(0.0);
        self.revision = self.revision.saturating_add(1);
        self.health == 0.0
    }

    /// Keep creative removal pending across a rejected archive transaction or
    /// restart, without converting it into a lethal inventory drop.
    pub fn mark_creative_discard(&mut self) {
        if self.health > 0.0 {
            self.health = 0.0;
            self.discard_without_drops = true;
            self.revision = self.revision.saturating_add(1);
        }
    }
}

fn approach_zero(value: f32, step: f32) -> f32 {
    if value > 0.0 {
        (value - step).max(0.0)
    } else {
        (value + step).min(0.0)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum WeaponKind {
    Catapult,
    Ballista,
}

impl WeaponKind {
    pub const fn max_health(self) -> f32 {
        match self {
            Self::Catapult => CATAPULT_HEALTH,
            Self::Ballista => BALLISTA_HEALTH,
        }
    }

    pub const fn dimensions(self) -> (f32, f32) {
        match self {
            Self::Catapult => (4.0, 4.0),
            Self::Ballista => (2.0, 2.0),
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Ammunition {
    Cobble,
    Cluster,
    FirePot,
    ExplosivePot,
    BallistaBolt,
}

impl Ammunition {
    pub const ALL: [Self; 5] = [
        Self::Cobble,
        Self::Cluster,
        Self::FirePot,
        Self::ExplosivePot,
        Self::BallistaBolt,
    ];

    pub const fn projectile_id(self) -> &'static str {
        match self {
            Self::Cobble => "siegeweapons:catapult_projectile",
            Self::Cluster => "siegeweapons:catapult_cluster_projectile",
            Self::FirePot => "siegeweapons:catapult_fire_pot_projectile",
            Self::ExplosivePot => "siegeweapons:catapult_explosion_pot_projectile",
            Self::BallistaBolt => "siegeweapons:ballista_projectile",
        }
    }

    pub const fn projectile_size(self) -> f32 {
        if matches!(self, Self::Cluster) {
            0.5
        } else {
            0.85
        }
    }

    pub const fn valid_for(self, weapon: WeaponKind) -> bool {
        match weapon {
            WeaponKind::Catapult => !matches!(self, Self::BallistaBolt),
            WeaponKind::Ballista => matches!(self, Self::BallistaBolt),
        }
    }

    pub const fn damage(self) -> f32 {
        match self {
            Self::Cobble => 65.0,
            Self::Cluster => 25.0,
            Self::FirePot => 15.0,
            Self::ExplosivePot => 10.0,
            Self::BallistaBolt => 20.0,
        }
    }

    pub const fn blast_power(self) -> f32 {
        match self {
            Self::Cobble => 2.5,
            Self::FirePot => 1.5,
            Self::ExplosivePot => 3.5,
            _ => 0.0,
        }
    }

    pub const fn fire_radius(self) -> u16 {
        if matches!(self, Self::FirePot) { 2 } else { 0 }
    }

    pub const fn pellets(self) -> usize {
        if matches!(self, Self::Cluster) {
            CATAPULT_CLUSTER_COUNT
        } else {
            1
        }
    }

    pub const fn accuracy(self) -> f64 {
        match self {
            Self::Cluster => 7.0,
            Self::FirePot | Self::ExplosivePot => 1.0,
            Self::Cobble | Self::BallistaBolt => 0.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatapultPhase {
    Shot,
    Loading,
    Loaded,
    ProjectileLoaded,
    Shooting,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BallistaPhase {
    Unloaded,
    Loaded,
    ProjectileLoaded,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(tag = "weapon", rename_all = "snake_case")]
pub enum Weapon {
    Catapult {
        phase: CatapultPhase,
        angle: f32,
        range: f32,
        ammunition: Option<Ammunition>,
        loading_ticks: u16,
    },
    Ballista {
        phase: BallistaPhase,
        ammunition: Option<Ammunition>,
        loading_ticks: u16,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Machine {
    pub version: u32,
    #[serde(default)]
    pub revision: u64,
    pub owner: [u8; 16],
    pub health: f32,
    #[serde(default)]
    configured_max_health: Option<f32>,
    pub yaw: f32,
    pub pitch: f32,
    #[serde(default)]
    pub speed: f32,
    pub weapon: Weapon,
    pub cooldown: u16,
    #[serde(default)]
    pub triggering: bool,
    #[serde(default)]
    pub unmanned_ticks: u8,
    #[serde(default)]
    trigger_check_phase: u8,
    #[serde(default)]
    pub last_operator: Option<[u8; 16]>,
    #[serde(default)]
    pub custom_name: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shot {
    pub ammunition: Ammunition,
    pub origin: [f64; 3],
    pub velocity: [f64; 3],
    pub owner: [u8; 16],
    pub team_owner: [u8; 16],
    pub pellet_index: u8,
    pub pellet_count: u8,
}

impl Machine {
    #[cfg(test)]
    pub fn new(kind: WeaponKind, owner: [u8; 16], yaw: f32) -> Option<Self> {
        Self::new_configured(kind, owner, yaw, Config::default())
    }

    pub fn new_configured(
        kind: WeaponKind,
        owner: [u8; 16],
        yaw: f32,
        config: Config,
    ) -> Option<Self> {
        if owner == [0; 16] || !yaw.is_finite() {
            return None;
        }
        let weapon = match kind {
            WeaponKind::Catapult => Weapon::Catapult {
                phase: CatapultPhase::Loaded,
                angle: -0.65,
                range: 100.0,
                ammunition: None,
                loading_ticks: 0,
            },
            WeaponKind::Ballista => Weapon::Ballista {
                phase: BallistaPhase::Loaded,
                ammunition: None,
                loading_ticks: 0,
            },
        };
        Some(Self {
            version: STATE_VERSION,
            revision: 0,
            owner,
            health: config.health(kind),
            configured_max_health: Some(config.health(kind)),
            yaw: yaw.rem_euclid(360.0),
            pitch: 0.0,
            speed: 0.0,
            weapon,
            cooldown: 0,
            triggering: false,
            unmanned_ticks: 0,
            trigger_check_phase: 0,
            last_operator: None,
            custom_name: None,
        })
    }

    pub fn kind(&self) -> WeaponKind {
        match &self.weapon {
            Weapon::Catapult { .. } => WeaponKind::Catapult,
            Weapon::Ballista { .. } => WeaponKind::Ballista,
        }
    }

    pub fn max_health(&self) -> f32 {
        self.configured_max_health
            .unwrap_or_else(|| self.kind().max_health())
    }

    pub fn apply_health_config(&mut self, config: Config) {
        let maximum = config.health(self.kind());
        if self.max_health() != maximum {
            self.configured_max_health = Some(maximum);
            self.health = self.health.min(maximum);
            self.revision = self.revision.saturating_add(1);
        }
    }

    pub fn validate(&self) -> bool {
        if self.version != STATE_VERSION
            || self.owner == [0; 16]
            || !self.health.is_finite()
            || !(0.0..=MAX_STAT).contains(&self.max_health())
            || !(0.0..=self.max_health()).contains(&self.health)
            || !self.yaw.is_finite()
            || !(0.0..360.0).contains(&self.yaw)
            || !self.pitch.is_finite()
            || !(-40.0..=40.0).contains(&self.pitch)
            || !self.speed.is_finite()
            || self.speed.abs() > self.max_speed()
            || self.unmanned_ticks > 20
            || self.trigger_check_phase >= 20
            || !valid_custom_name(self.custom_name.as_deref())
            || self
                .last_operator
                .is_some_and(|operator| operator == [0; 16])
        {
            return false;
        }
        match &self.weapon {
            Weapon::Catapult {
                phase,
                angle,
                range,
                ammunition,
                loading_ticks,
            } => {
                angle.is_finite()
                    && (-0.65..=0.65).contains(angle)
                    && range.is_finite()
                    && (0.0..=100.0).contains(range)
                    && ammunition.is_none_or(|ammo| ammo.valid_for(WeaponKind::Catapult))
                    && self.cooldown <= 30
                    && match phase {
                        CatapultPhase::Shot | CatapultPhase::Loading => {
                            // A full 1.3-radian redraw takes at most 261 ticks
                            // including floating-point rounding at the endpoint.
                            ammunition.is_none() && *loading_ticks <= 261
                        }
                        CatapultPhase::Loaded | CatapultPhase::ProjectileLoaded => {
                            *angle == -0.65
                                && *loading_ticks == 0
                                && self.cooldown == 0
                                && ammunition.is_some()
                                    == (*phase == CatapultPhase::ProjectileLoaded)
                        }
                        CatapultPhase::Shooting => {
                            ammunition.is_some() && *loading_ticks == 0 && self.cooldown == 0
                        }
                    }
            }
            Weapon::Ballista {
                phase,
                ammunition,
                loading_ticks,
            } => {
                ammunition.is_none_or(|ammo| ammo.valid_for(WeaponKind::Ballista))
                    && self.cooldown <= 10
                    && match phase {
                        BallistaPhase::Unloaded => {
                            ammunition.is_none()
                                && *loading_ticks < BALLISTA_DRAW_TICKS
                                && (self.cooldown == 0 || *loading_ticks == 0)
                        }
                        BallistaPhase::Loaded | BallistaPhase::ProjectileLoaded => {
                            *loading_ticks == 0
                                && self.cooldown == 0
                                && ammunition.is_some()
                                    == (*phase == BallistaPhase::ProjectileLoaded)
                        }
                    }
            }
        }
    }

    #[cfg(test)]
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.validate()
            .then(|| serde_json::to_vec(self).ok())
            .flatten()
    }

    #[cfg(test)]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > 4096 {
            return None;
        }
        let state: Self = serde_json::from_slice(bytes).ok()?;
        state.validate().then_some(state)
    }

    /// The draw is complete and the weapon is waiting for its ammunition.
    pub fn ready_for_ammunition(&self) -> bool {
        matches!(
            &self.weapon,
            Weapon::Catapult {
                phase: CatapultPhase::Loaded,
                ammunition: None,
                ..
            } | Weapon::Ballista {
                phase: BallistaPhase::Loaded,
                ammunition: None,
                ..
            }
        )
    }

    pub fn load_ammunition(&mut self, ammunition: Ammunition) -> bool {
        if !self.validate() || !ammunition.valid_for(self.kind()) || self.health <= 0.0 {
            return false;
        }
        match &mut self.weapon {
            Weapon::Catapult {
                phase,
                ammunition: slot,
                ..
            } if *phase == CatapultPhase::Loaded && slot.is_none() => {
                *slot = Some(ammunition);
                *phase = CatapultPhase::ProjectileLoaded;
                self.revision = self.revision.saturating_add(1);
                true
            }
            Weapon::Ballista {
                phase,
                ammunition: slot,
                ..
            } if *phase == BallistaPhase::Loaded && slot.is_none() => {
                *slot = Some(ammunition);
                *phase = BallistaPhase::ProjectileLoaded;
                self.revision = self.revision.saturating_add(1);
                true
            }
            _ => false,
        }
    }

    /// Advances one authoritative server tick. The returned shots are emitted
    /// only after the machine state reaches its firing transition.
    #[cfg(test)]
    pub fn tick(&mut self, trigger: bool, origin: [f64; 3], shooter: [u8; 16]) -> Vec<Shot> {
        self.tick_with_input(Some(trigger), origin, shooter)
    }

    /// Clear an abandoned trigger on the next twenty-tick vehicle check.
    pub fn tick_with_input(
        &mut self,
        trigger: Option<bool>,
        origin: [f64; 3],
        shooter: [u8; 16],
    ) -> Vec<Shot> {
        // Both the carrier and the saved index hold this state. A partial
        // draw or cooldown must have a revision just like a completed shot.
        let before = (
            self.weapon.clone(),
            self.cooldown,
            self.triggering,
            self.unmanned_ticks,
            self.last_operator,
        );
        let revision = self.revision;
        let shots = self.tick_weapon(trigger, origin, shooter);
        if self.revision == revision
            && before
                != (
                    self.weapon.clone(),
                    self.cooldown,
                    self.triggering,
                    self.unmanned_ticks,
                    self.last_operator,
                )
        {
            self.revision = self.revision.saturating_add(1);
        }
        shots
    }

    fn tick_weapon(
        &mut self,
        trigger: Option<bool>,
        origin: [f64; 3],
        shooter: [u8; 16],
    ) -> Vec<Shot> {
        if !self.validate() || self.health <= 0.0 || !origin.iter().all(|v| v.is_finite()) {
            return Vec::new();
        }
        self.trigger_check_phase = (self.trigger_check_phase + 1) % 20;
        if let Some(trigger) = trigger.filter(|_| shooter != [0; 16]) {
            self.triggering = trigger;
            self.unmanned_ticks = 0;
            self.last_operator = Some(shooter);
        } else {
            self.unmanned_ticks = self.unmanned_ticks.saturating_add(1).min(20);
            if self.trigger_check_phase == 0 {
                self.triggering = false;
            }
        }
        let shooter = self.last_operator;
        if shooter.is_none() {
            // Both source weapons require a current or remembered driver.
            // Older saves can contain a latched trigger or a shooting arm
            // without one. Preserve the loaded round for a real operator.
            self.triggering = false;
            if let Weapon::Catapult { phase, angle, .. } = &mut self.weapon
                && *phase == CatapultPhase::Shooting
            {
                *phase = CatapultPhase::ProjectileLoaded;
                *angle = -0.65;
            }
        }
        let trigger = self.triggering;
        let Some(shooter) = shooter else {
            self.cooldown = self.cooldown.saturating_sub(1);
            return Vec::new();
        };
        self.cooldown = self.cooldown.saturating_sub(1);
        // The arm moves independently of the cooldown. Only eligible SHOT
        // ticks advance the draw sound counter; LOADING is the legacy state
        // which moves even without a trigger.
        if let Weapon::Catapult {
            phase,
            angle,
            range,
            ..
        } = &mut self.weapon
        {
            let delta = match *phase {
                CatapultPhase::Shot if trigger => -0.005,
                CatapultPhase::Loading => -0.005,
                CatapultPhase::Shooting => 0.3 + 0.01 * *range,
                _ => 0.0,
            };
            *angle = (*angle + delta).clamp(-0.65, 0.65);
        }
        if self.cooldown > 0 {
            return Vec::new();
        }
        match &mut self.weapon {
            Weapon::Catapult {
                phase,
                angle,
                range,
                ammunition,
                loading_ticks,
            } => {
                if trigger && matches!(*phase, CatapultPhase::Shot | CatapultPhase::Loading) {
                    if *phase == CatapultPhase::Shot {
                        *loading_ticks = loading_ticks.saturating_add(1);
                    }
                    if *angle == -0.65 {
                        *phase = CatapultPhase::Loaded;
                        *loading_ticks = 0;
                    }
                } else if trigger && *phase == CatapultPhase::ProjectileLoaded {
                    *phase = CatapultPhase::Shooting;
                    self.revision = self.revision.saturating_add(1);
                } else if *phase == CatapultPhase::Shooting && *angle >= 0.65 {
                    let ammo = ammunition.take();
                    *phase = CatapultPhase::Shot;
                    *loading_ticks = 0;
                    self.revision = self.revision.saturating_add(1);
                    self.cooldown = 30;
                    return ammo.map_or_else(Vec::new, |ammo| {
                        make_shots(
                            ammo,
                            shooter,
                            self.owner,
                            origin,
                            self.yaw,
                            self.pitch,
                            catapult_speed(*range),
                        )
                    });
                }
            }
            Weapon::Ballista {
                phase,
                ammunition,
                loading_ticks,
            } => {
                if trigger && *phase == BallistaPhase::Unloaded {
                    *loading_ticks = loading_ticks.saturating_add(1);
                    if *loading_ticks >= BALLISTA_DRAW_TICKS {
                        *loading_ticks = 0;
                        *phase = BallistaPhase::Loaded;
                        self.revision = self.revision.saturating_add(1);
                    }
                } else if trigger
                    && *phase == BallistaPhase::ProjectileLoaded
                    && let Some(ammo) = ammunition.take()
                {
                    *phase = BallistaPhase::Unloaded;
                    self.revision = self.revision.saturating_add(1);
                    self.cooldown = 10;
                    return make_shots(
                        ammo,
                        shooter,
                        self.owner,
                        origin,
                        self.yaw,
                        self.pitch,
                        BALLISTA_SPEED,
                    );
                }
            }
        }
        Vec::new()
    }

    pub fn set_aim(&mut self, yaw: f32, pitch: f32) -> bool {
        if !yaw.is_finite() || !pitch.is_finite() {
            return false;
        }
        let aim = (
            yaw.rem_euclid(360.0) % 360.0,
            match self.kind() {
                WeaponKind::Catapult => 0.0,
                WeaponKind::Ballista => pitch.clamp(-40.0, 40.0),
            },
        );
        if (self.yaw, self.pitch) != aim {
            (self.yaw, self.pitch) = aim;
            self.revision = self.revision.saturating_add(1);
        }
        true
    }

    /// BallistaEntity updates its aim after the shared vehicle movement.
    /// Players snap to their look; NPCs use the release's default half-degree
    /// turn rate. The generic NPC input interface supplies a look target in
    /// place of the release's separate NPC pitch/turn setters.
    pub fn update_rider_aim(&mut self, yaw: f32, pitch: f32, player: bool) {
        if self.kind() != WeaponKind::Ballista || !yaw.is_finite() || !pitch.is_finite() {
            return;
        }
        if player {
            self.set_aim(yaw, pitch);
        } else {
            let yaw_delta = (yaw.rem_euclid(360.0) - self.yaw + 180.0).rem_euclid(360.0) - 180.0;
            let pitch_delta = pitch.clamp(-40.0, 40.0) - self.pitch;
            self.set_aim(
                self.yaw + yaw_delta.clamp(-0.5, 0.5),
                self.pitch + pitch_delta.clamp(-0.5, 0.5),
            );
        }
    }

    /// Older saves could contain a catapult pitch from the previous look-based
    /// control. The release's catapult remains level.
    pub fn restore_level_catapult(&mut self) {
        if self.kind() == WeaponKind::Catapult {
            self.set_aim(self.yaw, 0.0);
        }
    }

    fn max_speed(&self) -> f32 {
        match self.kind() {
            WeaponKind::Catapult => 10.0 / 69.0,
            WeaponKind::Ballista => 7.0 / 69.0,
        }
    }

    /// The release's shared vehicle control applies roll resistance before
    /// acceleration, including while dismounted. A/D rotates the vehicle
    /// before movement; the ballista's rider aim is updated separately.
    pub fn movement(&mut self, flags: i32, driven: bool) -> [f64; 3] {
        let old = self.speed;
        let max = self.max_speed();
        self.speed = approach_zero(self.speed, 0.005);
        if driven {
            if flags & crate::PLAYER_INPUT_FORWARD != 0 {
                self.speed = (self.speed + 0.01).min(max);
            }
            if flags & crate::PLAYER_INPUT_BACKWARD != 0 {
                self.speed = (self.speed - 0.01).max(-max);
            }
            let range_modifier = self.kind() == WeaponKind::Catapult
                && flags & moddedmc_api::abi::PLAYER_INPUT_SPRINT != 0;
            if !range_modifier {
                let left = i32::from(flags & crate::PLAYER_INPUT_LEFT != 0);
                let right = i32::from(flags & crate::PLAYER_INPUT_RIGHT != 0);
                self.set_aim(self.yaw + (right - left) as f32 * 0.25, self.pitch);
            }
        }
        if self.speed != old {
            self.revision = self.revision.saturating_add(1);
        }
        let yaw = f64::from(self.yaw).to_radians();
        let speed = f64::from(self.speed);
        [-yaw.sin() * speed, 0.0, yaw.cos() * speed]
    }

    #[cfg(test)]
    pub fn set_range(&mut self, range: f32) -> bool {
        let Weapon::Catapult { range: current, .. } = &mut self.weapon else {
            return false;
        };
        if !range.is_finite() {
            return false;
        }
        *current = range.clamp(0.0, 100.0);
        self.revision = self.revision.saturating_add(1);
        true
    }

    /// The stock client can also adjust range with sprint and lateral input.
    pub fn adjust_range_from_input(&mut self, flags: i32) -> Option<f32> {
        if flags & moddedmc_api::abi::PLAYER_INPUT_SPRINT == 0 {
            return None;
        }
        let delta = match (
            flags & crate::PLAYER_INPUT_LEFT != 0,
            flags & crate::PLAYER_INPUT_RIGHT != 0,
        ) {
            (true, false) => -2.0,
            (false, true) => 2.0,
            _ => return None,
        };
        self.adjust_range(delta)
    }

    pub fn adjust_range(&mut self, delta: f32) -> Option<f32> {
        let Weapon::Catapult { range, .. } = &mut self.weapon else {
            return None;
        };
        let next = (*range + delta).clamp(0.0, 100.0);
        if next == *range {
            return None;
        }
        *range = next;
        self.revision = self.revision.saturating_add(1);
        Some(next)
    }

    pub fn damage(&mut self, amount: f32) -> bool {
        if !amount.is_finite() || amount <= 0.0 || self.health <= 0.0 {
            return false;
        }
        self.health = (self.health - amount).max(0.0);
        self.revision = self.revision.saturating_add(1);
        self.health == 0.0
    }

    /// Apply the amount produced by the upstream iron-nugget/plank repair
    /// interaction. The caller owns item consumption and the 0..4 random bonus.
    pub fn repair(&mut self, amount: u32) -> u32 {
        if self.health <= 0.0 || !self.validate() {
            return 0;
        }
        let missing = (self.max_health() - self.health).max(0.0);
        let repaired = amount.min(missing.ceil() as u32);
        self.health = (self.health + repaired as f32).min(self.max_health());
        if repaired > 0 {
            self.revision = self.revision.saturating_add(1);
        }
        repaired
    }
}

fn valid_custom_name(name: Option<&str>) -> bool {
    name.is_none_or(|name| {
        name.len() <= 4096 && serde_json::from_str::<serde_json::Value>(name).is_ok()
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct EmbeddedBolt {
    pub block: [i32; 3],
    pub impact: [f64; 3],
    pub ticks: u16,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
pub struct PendingBlast {
    pub center: [f64; 3],
    pub power: f32,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct PendingIgnition {
    pub block: [i32; 3],
    pub explosion: [f64; 3],
    pub next_column: u32,
}

impl PendingIgnition {
    pub fn columns(radius: u16) -> u32 {
        let side = 2 * u32::from(radius) + 1;
        side * side
    }
}

/// The release's constructor for a summoned arrow does not apply the
/// ballista's launch enchantments or infer pickup from its owner UUID.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
struct BoltProfile {
    critical: bool,
    piercing: u8,
    pickup: u8,
    punch: bool,
}

impl BoltProfile {
    fn launched() -> Self {
        Self {
            critical: true,
            piercing: 1,
            pickup: 1,
            punch: true,
        }
    }

    fn factory() -> Self {
        Self {
            critical: false,
            piercing: 0,
            pickup: 0,
            punch: false,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct Projectile {
    pub version: u32,
    pub ammunition: Ammunition,
    pub owner: [u8; 16],
    #[serde(default)]
    pub team_owner: Option<[u8; 16]>,
    #[serde(default)]
    pub source_machine: Option<[u8; 16]>,
    #[serde(default)]
    pub left_owner: bool,
    #[serde(default)]
    splashed: bool,
    // The host calls Loaded both for an explicit launch and for a restored
    // carrier. Only the former uses the launch constructor's profile.
    #[serde(default)]
    fresh_launch: bool,
    pub position: [f64; 3],
    pub velocity: [f64; 3],
    pub age: u16,
    pub damage: f32,
    pub blast_power: f32,
    pub fire_radius: u16,
    #[serde(default)]
    configured_damage: Option<f32>,
    #[serde(default)]
    configured_blast: Option<f32>,
    #[serde(default)]
    configured_fire_radius: Option<u16>,
    pub hit_count: u8,
    #[serde(default)]
    pub hit_entities: Vec<[u8; 16]>,
    #[serde(default)]
    pub embedded: Option<EmbeddedBolt>,
    #[serde(default)]
    pub recovered: bool,
    #[serde(default)]
    bolt_spent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bolt_profile: Option<BoltProfile>,
    #[serde(default)]
    pub drop_pending: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignition: Option<PendingIgnition>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pending_blast: Option<PendingBlast>,
}

impl Projectile {
    #[cfg(test)]
    pub fn new(shot: Shot) -> Option<Self> {
        Self::new_configured(shot, Config::default())
    }

    pub fn new_configured(shot: Shot, config: Config) -> Option<Self> {
        if shot.owner == [0; 16] || shot.team_owner == [0; 16] {
            return None;
        }
        Self::build(shot, config, false)
    }

    pub fn new_ownerless(
        ammunition: Ammunition,
        position: [f64; 3],
        config: Config,
    ) -> Option<Self> {
        Self::build(
            Shot {
                ammunition,
                origin: position,
                velocity: [0.; 3],
                owner: [0; 16],
                team_owner: [0; 16],
                pellet_index: 0,
                pellet_count: 1,
            },
            config,
            true,
        )
    }

    fn build(shot: Shot, config: Config, ownerless: bool) -> Option<Self> {
        let blast = if ownerless {
            config.factory_blast(shot.ammunition)
        } else {
            config.blast(shot.ammunition)
        };
        let bolt_profile = (shot.ammunition == Ammunition::BallistaBolt).then(|| {
            if ownerless {
                BoltProfile::factory()
            } else {
                BoltProfile::launched()
            }
        });
        let damage = if ownerless && bolt_profile.is_some() {
            2.0
        } else {
            config.damage(shot.ammunition)
        };
        let projectile = Self {
            version: STATE_VERSION,
            ammunition: shot.ammunition,
            owner: shot.owner,
            team_owner: (!ownerless).then_some(shot.team_owner),
            source_machine: None,
            left_owner: false,
            splashed: false,
            fresh_launch: true,
            position: shot.origin,
            velocity: shot.velocity,
            age: 0,
            damage,
            blast_power: blast,
            fire_radius: config.fire_radius(shot.ammunition),
            configured_damage: Some(damage),
            configured_blast: Some(blast),
            configured_fire_radius: Some(config.fire_radius(shot.ammunition)),
            hit_count: 0,
            hit_entities: Vec::new(),
            embedded: None,
            recovered: false,
            bolt_spent: false,
            bolt_profile,
            drop_pending: false,
            ignition: None,
            pending_blast: None,
        };
        projectile.validate().then_some(projectile)
    }

    pub fn set_summoned_arrow(
        &mut self,
        damage: Option<f64>,
        critical: bool,
        piercing: u8,
        pickup: u8,
    ) {
        if let Some(damage) = damage {
            let damage = damage as f32;
            self.damage = damage;
            self.configured_damage = Some(damage);
        }
        self.bolt_profile = Some(BoltProfile {
            critical,
            piercing,
            pickup,
            punch: false,
        });
    }

    fn bolt_profile(&self) -> BoltProfile {
        // Preserve the launch behavior of saves written before profiles were
        // serialized. New summoned bolts never infer attributes from ownership.
        self.bolt_profile.unwrap_or_else(|| {
            if self.owner == [0; 16] {
                BoltProfile::factory()
            } else {
                BoltProfile::launched()
            }
        })
    }

    /// Catapult projectile classes do not serialize their custom damage
    /// fields: entity-type reconstruction runs their factory constructors
    /// again. Ballista's inherited arrow NBT instead restores its damage.
    pub fn on_actor_loaded(&mut self, config: Config) -> bool {
        if std::mem::take(&mut self.fresh_launch) {
            return true;
        }
        if self.ammunition == Ammunition::BallistaBolt {
            if self.embedded.is_some() && !self.bolt_spent {
                self.clear_bolt_piercing();
                return true;
            }
            return false;
        }
        if self.ignition.is_some() {
            return false;
        }
        self.damage = config.damage(self.ammunition);
        self.blast_power = config.factory_blast(self.ammunition);
        self.fire_radius = config.fire_radius(self.ammunition);
        self.configured_damage = Some(self.damage);
        self.configured_blast = Some(self.blast_power);
        self.configured_fire_radius = Some(self.fire_radius);
        true
    }

    pub fn validate(&self) -> bool {
        let base_damage = self
            .configured_damage
            .unwrap_or_else(|| self.ammunition.damage());
        let base_blast = self
            .configured_blast
            .unwrap_or_else(|| self.ammunition.blast_power());
        let base_fire = self
            .configured_fire_radius
            .unwrap_or_else(|| self.ammunition.fire_radius());
        let damage_limit = match self.ammunition {
            Ammunition::Cobble | Ammunition::Cluster | Ammunition::BallistaBolt => MAX_STAT,
            _ => self.ammunition.damage(),
        };
        let blast_limit = match self.ammunition {
            Ammunition::Cobble | Ammunition::ExplosivePot => MAX_BLAST_POWER,
            _ => self.ammunition.blast_power(),
        };
        self.version == STATE_VERSION
            && (self.owner != [0; 16]
                || (self.team_owner.is_none() && self.source_machine.is_none()))
            && self.team_owner.is_none_or(|owner| owner != [0; 16])
            && self.source_machine.is_none_or(|source| source != [0; 16])
            && self.position.iter().all(|v| v.is_finite())
            && self
                .velocity
                .iter()
                .all(|v| v.is_finite() && v.abs() <= 8.0)
            && self.damage.is_finite()
            && (0.0..=damage_limit).contains(&base_damage)
            && (0.0..=base_damage).contains(&self.damage)
            && self.blast_power.is_finite()
            && (0.0..=blast_limit).contains(&base_blast)
            && (0.0..=base_blast).contains(&self.blast_power)
            && base_fire
                <= if self.ammunition == Ammunition::FirePot {
                    MAX_RADIUS
                } else {
                    0
                }
            && self.fire_radius == base_fire
            && (self.ammunition != Ammunition::BallistaBolt || self.age <= BOLT_MAX_AGE)
            && self.hit_count
                <= if self.ammunition == Ammunition::BallistaBolt {
                    self.entity_hit_limit()
                } else {
                    64
                }
            && self.hit_entities.len()
                <= if self.ammunition == Ammunition::BallistaBolt {
                    128
                } else {
                    64
                }
            && self.bolt_profile.is_none_or(|profile| {
                self.ammunition == Ammunition::BallistaBolt
                    && profile.piercing <= 127
                    && profile.pickup <= 2
            })
            && (!self.recovered || self.embedded.is_some())
            && (!self.bolt_spent || self.ammunition == Ammunition::BallistaBolt)
            && (!self.drop_pending
                || (self.allows_pickup()
                    && self.embedded.is_none()
                    && !self.fresh_launch
                    && self.velocity.iter().map(|v| v * v).sum::<f64>() < 1e-7))
            && self.pending_blast.is_none_or(|blast| {
                matches!(
                    self.ammunition,
                    Ammunition::Cobble | Ammunition::ExplosivePot
                ) && blast.power > 64.0
                    && blast.power <= MAX_BLAST_POWER
                    && blast.center.iter().all(|axis| axis.abs() <= 30_000_000.0)
            })
            && self.ignition.as_ref().is_none_or(|ignition| {
                self.ammunition == Ammunition::FirePot
                    && self.fire_radius > 8
                    && ignition.next_column < PendingIgnition::columns(self.fire_radius)
                    && ignition
                        .block
                        .iter()
                        .all(|axis| axis.unsigned_abs() <= 30_000_000)
                    && ignition
                        .explosion
                        .iter()
                        .all(|axis| axis.abs() <= 30_000_000.0)
            })
            && (self.ammunition != Ammunition::BallistaBolt || self.damage == base_damage)
            && self.embedded.as_ref().is_none_or(|bolt| {
                self.ammunition == Ammunition::BallistaBolt
                    && bolt.ticks <= 1200
                    && bolt.ticks <= self.age
                    && bolt.impact.iter().all(|v| v.is_finite())
            })
    }

    #[cfg(test)]
    pub fn encode(&self) -> Option<Vec<u8>> {
        self.validate()
            .then(|| serde_json::to_vec(self).ok())
            .flatten()
    }

    #[cfg(test)]
    pub fn decode(bytes: &[u8]) -> Option<Self> {
        if bytes.is_empty() || bytes.len() > 16 * 1024 {
            return None;
        }
        let state: Self = serde_json::from_slice(bytes).ok()?;
        state.validate().then_some(state)
    }

    pub fn flight_expired(&self) -> bool {
        self.ammunition == Ammunition::BallistaBolt && self.age >= BOLT_MAX_AGE
    }

    /// Integrate one tick. The caller must resolve the sweep before applying
    /// the release's underwater expiry; otherwise the final hit is lost.
    pub fn advance(&mut self, in_water: bool) -> bool {
        if !self.validate() || self.embedded.is_some() || self.flight_expired() {
            return false;
        }
        self.fresh_launch = false;
        self.age = self.age.saturating_add(1);
        for axis in 0..3 {
            self.position[axis] += self.velocity[axis];
        }
        let ballista_arrow = self.ammunition == Ammunition::BallistaBolt;
        let drag = if ballista_arrow && in_water {
            0.6
        } else {
            0.99
        };
        for component in &mut self.velocity {
            *component *= drag;
        }
        if ballista_arrow {
            self.velocity[1] -= 0.05;
        } else {
            self.velocity[1] -= 0.06;
            if in_water {
                self.velocity[1] += 0.05;
            }
        }
        self.position.iter().all(|v| v.is_finite()) && self.velocity.iter().all(|v| v.is_finite())
    }

    /// AbstractCatapultProjectile checks the shot's total age (not time spent
    /// underwater) after the entity/block hit and movement for that tick.
    pub fn expires_after_sweep(&self, in_water: bool) -> bool {
        self.ammunition != Ammunition::BallistaBolt && in_water && self.age > 400
    }

    /// Catapult rounds play their splash only on the first water contact.
    pub fn first_splash(&mut self, in_water: bool) -> bool {
        if self.ammunition == Ammunition::BallistaBolt || !in_water || self.splashed {
            return false;
        }
        self.splashed = true;
        true
    }

    /// Retry a step into an unavailable chunk without losing its trajectory.
    /// Retain age and successful hits, so repeated deferrals remain bounded
    /// and cannot damage the same entity again.
    pub fn defer_step(&mut self, position: [f64; 3], velocity: [f64; 3]) {
        self.position = position;
        self.velocity = velocity;
    }

    /// A rejected arrow hit reverses motion at one tenth of incoming speed.
    /// Stop on the near side of the contact so the next sweep travels away
    /// from the rejecting entity rather than through it.
    pub fn bounce(&mut self, from: [f64; 3], incoming: [f64; 3], fraction: f64) -> bool {
        let speed = incoming.iter().map(|v| v * v).sum::<f64>().sqrt();
        let fraction = if speed > 0.0 {
            (fraction - 0.001 / speed).max(0.0)
        } else {
            0.0
        };
        self.position = std::array::from_fn(|i| from[i] + incoming[i] * fraction);
        self.velocity = incoming.map(|v| -0.1 * v);
        self.velocity.iter().map(|v| v * v).sum::<f64>() >= 1.0e-7
    }

    pub fn embed(&mut self, block: [i32; 3], impact: [f64; 3], direction: [f64; 3]) {
        self.clear_bolt_piercing();
        self.position = impact;
        let speed = direction.iter().map(|v| v * v).sum::<f64>().sqrt();
        if speed > 0.0 {
            self.position = std::array::from_fn(|i| impact[i] - 0.05 * direction[i] / speed);
        }
        self.velocity = direction;
        self.embedded = Some(EmbeddedBolt {
            block,
            impact,
            ticks: 0,
        });
    }

    fn clear_bolt_piercing(&mut self) {
        self.bolt_spent = true;
        self.hit_count = 0;
        self.hit_entities.clear();
    }

    /// An embedded arrow expires after 1,200 ticks; the release also has a
    /// 3,200-tick total lifetime. Removing its supporting shape frees it.
    pub fn tick_embedded(&mut self, supported: bool) -> bool {
        if self.recovered {
            return false;
        }
        let Some(embedded) = self.embedded.as_mut() else {
            return false;
        };
        self.age = self.age.saturating_add(1);
        if !supported {
            self.embedded = None;
            self.velocity = self.velocity.map(|v| v * rand::random_range(0.0..0.2));
            return !self.flight_expired();
        }
        embedded.ticks = embedded.ticks.saturating_add(1);
        embedded.ticks < 1200 && self.age < BOLT_MAX_AGE
    }

    /// Ballista bolts inherit vanilla critical arrow damage: speed times base
    /// damage, rounded up, plus a random critical bonus.
    pub fn impact_damage(&self, speed: f64) -> f32 {
        if self.ammunition != Ammunition::BallistaBolt {
            return self.damage;
        }
        let base = (speed * f64::from(self.damage))
            .ceil()
            .clamp(0.0, f64::from(i32::MAX)) as i32;
        if self.bolt_spent || !self.bolt_profile().critical {
            return base as f32;
        }
        let bonus = rand::random_range(0..base / 2 + 2);
        base.saturating_add(bonus) as f32
    }

    pub fn allows_pickup(&self) -> bool {
        self.ammunition == Ammunition::BallistaBolt && self.bolt_profile().pickup == 1
    }

    pub fn creative_pickup(&self) -> bool {
        self.ammunition == Ammunition::BallistaBolt && self.bolt_profile().pickup == 2
    }

    pub fn bolt_has_punch(&self) -> bool {
        self.ammunition == Ammunition::BallistaBolt && self.bolt_profile().punch
    }

    pub fn bolt_pierces(&self) -> bool {
        self.ammunition == Ammunition::BallistaBolt
            && !self.bolt_spent
            && self.bolt_profile().piercing > 0
    }

    pub fn entity_hit_limit(&self) -> u8 {
        if self.ammunition == Ammunition::BallistaBolt {
            if self.bolt_pierces() {
                self.bolt_profile().piercing.saturating_add(1)
            } else {
                1
            }
        } else {
            64
        }
    }

    pub fn damage_for_next_hit(&mut self) -> f32 {
        let damage = self.damage;
        self.damage *= 0.5;
        self.blast_power *= 0.5;
        self.hit_count = self.hit_count.saturating_add(1);
        damage
    }

    /// Catapult hits halve damage and explosion power even when hurt returns
    /// false. A missing target/owner call is not a contact; rejected bolts
    /// instead bounce without spending their pierce budget.
    pub fn record_entity_contact(&mut self, uuid: [u8; 16], hurt: Option<bool>) -> bool {
        if hurt.is_none()
            || (self.ammunition == Ammunition::BallistaBolt && hurt != Some(true))
            || !self.mark_hit(uuid)
        {
            return false;
        }
        if self.ammunition == Ammunition::BallistaBolt {
            self.hit_count = self.hit_count.saturating_add(1);
        } else {
            let _ = self.damage_for_next_hit();
        }
        true
    }

    pub fn mark_hit(&mut self, uuid: [u8; 16]) -> bool {
        let limit = if self.ammunition == Ammunition::BallistaBolt {
            128
        } else {
            64
        };
        if uuid == [0; 16] || self.hit_entities.len() >= limit || self.hit_entities.contains(&uuid)
        {
            return false;
        }
        self.hit_entities.push(uuid);
        true
    }

    /// The release assigns ordinary cobble to the catapult itself, but
    /// constructs other ammunition with the operator as the causing entity.
    /// Older saved shots without a launcher UUID retain their old attribution.
    pub fn causing_owner(&self) -> [u8; 16] {
        if self.ammunition == Ammunition::Cobble {
            self.source_machine.unwrap_or(self.owner)
        } else {
            self.owner
        }
    }

    /// Preserve clearance across saves; the launcher and operator only
    /// receive collision immunity until the projectile leaves their group.
    pub fn is_launch_crew(&self, uuid: [u8; 16]) -> bool {
        !self.left_owner && (uuid == self.owner || self.source_machine == Some(uuid))
    }

    /// Release-sized projectile bounds swept by the incoming velocity and
    /// inflated by one block, as in vanilla Projectile's owner-clearance test.
    pub fn owner_clearance_bounds(&self) -> ([f64; 3], [f64; 3]) {
        let size = f64::from(self.ammunition.projectile_size());
        let lower = [size / 2.0, 0.0, size / 2.0];
        let upper = [size / 2.0, size, size / 2.0];
        (
            std::array::from_fn(|i| self.position[i] - lower[i] + self.velocity[i].min(0.0) - 1.0),
            std::array::from_fn(|i| self.position[i] + upper[i] + self.velocity[i].max(0.0) + 1.0),
        )
    }
}

#[test]
fn pending_ignition_keeps_its_radius_and_cursor_across_restore() {
    let config = serde_json::from_str(r#"{"firePotRange":1453}"#).unwrap();
    let mut projectile = Projectile::new_ownerless(Ammunition::FirePot, [0.0; 3], config).unwrap();
    assert!(projectile.on_actor_loaded(config));
    projectile.ignition = Some(PendingIgnition {
        block: [10, 70, -17],
        explosion: [9.75, 70.0, -16.5],
        next_column: 4_000_000,
    });
    let mut restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
    assert!(!restored.on_actor_loaded(Config::default()));
    assert_eq!(restored.fire_radius, 1453);
    assert_eq!(restored.ignition.as_ref().unwrap().next_column, 4_000_000);
    restored.ignition.as_mut().unwrap().next_column = PendingIgnition::columns(1453);
    assert!(!restored.validate());
}

fn aim_vector(ammunition: Ammunition, yaw: f32, pitch: f32) -> [f64; 3] {
    let yaw = f64::from(yaw).to_radians();
    let pitch = f64::from(pitch).to_radians();
    let vertical_offset = if ammunition == Ammunition::BallistaBolt {
        0.0
    } else {
        0.875
    };
    // The release adds catapult elevation to the unit look vector before
    // vanilla Projectile.shoot normalizes, applies spread and scales by speed.
    let horizontal = pitch.cos();
    let mut base = [
        -yaw.sin() * horizontal,
        -pitch.sin() + vertical_offset,
        yaw.cos() * horizontal,
    ];
    let magnitude = (base[0] * base[0] + base[1] * base[1] + base[2] * base[2]).sqrt();
    if magnitude > f64::EPSILON {
        for component in &mut base {
            *component /= magnitude;
        }
    }
    base
}

fn catapult_speed(range: f32) -> f64 {
    f64::from(
        CATAPULT_MIN_SPEED as f32 + (CATAPULT_MAX_SPEED - CATAPULT_MIN_SPEED) as f32 * range * 0.01,
    )
}

impl Machine {
    pub fn launch_height(&self) -> f64 {
        match self.weapon {
            Weapon::Catapult { .. } => 3.75,
            Weapon::Ballista { .. } => 1.3,
        }
    }

    pub fn aim_preview(&self) -> ([f64; 3], f64) {
        let (ammo, speed, gravity) = match self.weapon {
            Weapon::Catapult { range, .. } => (Ammunition::Cobble, catapult_speed(range), 0.06),
            Weapon::Ballista { .. } => (Ammunition::BallistaBolt, BALLISTA_SPEED, 0.05),
        };
        (
            aim_vector(ammo, self.yaw, self.pitch).map(|axis| axis * speed),
            gravity,
        )
    }
}

fn make_shots(
    ammunition: Ammunition,
    owner: [u8; 16],
    team_owner: [u8; 16],
    origin: [f64; 3],
    yaw: f32,
    pitch: f32,
    speed: f64,
) -> Vec<Shot> {
    let base = aim_vector(ammunition, yaw, pitch);
    let count = ammunition.pellets();
    (0..count)
        .map(|index| {
            let mut velocity = base;
            let deviation = ammunition.accuracy() * 0.017_227_5;
            if deviation > 0.0 {
                for component in &mut velocity {
                    *component += deviation * (rand::random::<f64>() - rand::random::<f64>());
                }
            }
            for component in &mut velocity {
                *component *= speed;
            }
            Shot {
                ammunition,
                origin,
                velocity,
                owner,
                team_owner,
                pellet_index: index as u8,
                pellet_count: count as u8,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const OWNER: [u8; 16] = [7; 16];

    #[test]
    fn summon_bolt_attributes_are_independent_of_owner_and_survive_reload() {
        let mut bolt =
            Projectile::new_ownerless(Ammunition::BallistaBolt, [0.0; 3], Config::default())
                .unwrap();
        bolt.owner = OWNER;
        assert_eq!(bolt.impact_damage(3.0), 6.0);
        assert!(!bolt.bolt_pierces());
        assert!(!bolt.allows_pickup());
        assert!(!bolt.bolt_has_punch());
        bolt.set_summoned_arrow(Some(4.0), false, 3, 1);
        for i in 1..=4 {
            assert!(bolt.record_entity_contact([i; 16], Some(true)));
        }
        let mut bolt = Projectile::decode(&bolt.encode().unwrap()).unwrap();
        assert_eq!(bolt.entity_hit_limit(), 4);
        assert_eq!(bolt.hit_count, 4);
        assert_eq!(bolt.impact_damage(2.0), 8.0);
        assert!(bolt.allows_pickup());
        bolt.embed([2, 0, 0], [2.0, 0.5, 0.5], [1.0, 0.0, 0.0]);
        assert_eq!(bolt.entity_hit_limit(), 1);
        assert_eq!(bolt.hit_count, 0);
        assert!(bolt.allows_pickup());
    }

    #[test]
    fn summoned_critical_bolt_can_be_nonpiercing_and_creative_pickup_only() {
        let mut bolt =
            Projectile::new_ownerless(Ammunition::BallistaBolt, [0.0; 3], Config::default())
                .unwrap();
        bolt.set_summoned_arrow(Some(4.0), true, 0, 2);
        let bolt = Projectile::decode(&bolt.encode().unwrap()).unwrap();
        assert!(bolt.creative_pickup());
        assert!(!bolt.allows_pickup());
        assert!(!bolt.bolt_pierces());
        assert!(bolt.bolt_profile().critical);
        assert!((8.0..=13.0).contains(&bolt.impact_damage(2.0)));
        assert!(!bolt.bolt_has_punch());
    }

    #[test]
    fn ballista_critical_damage_scales_with_impact_speed() {
        let shot = Shot {
            ammunition: Ammunition::BallistaBolt,
            origin: [0.0; 3],
            velocity: [3.5, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        };
        let bolt = Projectile::new(shot).unwrap();
        for _ in 0..64 {
            assert!((70.0..=106.0).contains(&bolt.impact_damage(3.5)));
            assert!((10.0..=16.0).contains(&bolt.impact_damage(0.5)));
        }
        let stone = Projectile::new(Shot {
            ammunition: Ammunition::Cobble,
            ..shot
        })
        .unwrap();
        assert_eq!(stone.impact_damage(3.5), 65.0);
    }

    #[test]
    fn rejected_bolt_reverses_and_retains_piercing_history_across_save() {
        let mut bolt = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            origin: [0.0; 3],
            velocity: [3.5, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        })
        .unwrap();
        assert!(bolt.mark_hit([8; 16]));
        bolt.hit_count = 1;
        assert!(bolt.advance(false));
        assert!(bolt.bounce([0.0; 3], [3.5, 0.0, 0.0], 0.5));
        assert!((bolt.position[0] - 1.749).abs() < 1.0e-9);
        assert!((bolt.velocity[0] + 0.35).abs() < 1.0e-9);
        let mut restored = Projectile::decode(&bolt.encode().unwrap()).unwrap();
        assert_eq!(restored.hit_count, 1);
        assert_eq!(restored.hit_entities, vec![[8; 16]]);
        assert!(restored.advance(false));
        assert!(restored.position[0] < bolt.position[0]);
        assert!(!restored.bounce([0.0; 3], [0.0001, 0.0, 0.0], 0.0));
        restored.drop_pending = true;
        let pending = Projectile::decode(&restored.encode().unwrap()).unwrap();
        assert!(pending.drop_pending);
    }

    #[test]
    fn embedded_bolt_survives_restart_and_dislodges_or_expires() {
        let mut bolt = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            origin: [0.0; 3],
            velocity: [3.5, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        })
        .unwrap();
        assert!(bolt.bolt_pierces());
        assert!(bolt.record_entity_contact([8; 16], Some(true)));
        bolt.embed([2, 0, 0], [2.0, 0.5, 0.5], [3.5, 0.0, 0.0]);
        assert_eq!(bolt.position, [1.95, 0.5, 0.5]);
        let mut restored = Projectile::decode(&bolt.encode().unwrap()).unwrap();
        assert_eq!(restored.hit_count, 0);
        assert!(restored.hit_entities.is_empty());
        assert!(restored.tick_embedded(true));
        assert_eq!(restored.position, bolt.position);
        let mut recovered = restored.clone();
        recovered.recovered = true;
        let mut recovered = Projectile::decode(&recovered.encode().unwrap()).unwrap();
        assert!(recovered.recovered);
        assert!(!recovered.tick_embedded(true));
        assert!(restored.tick_embedded(false));
        assert!(restored.embedded.is_none());
        assert!(!restored.bolt_pierces());
        assert_eq!(restored.entity_hit_limit(), 1);
        assert!((0.0..0.7).contains(&restored.velocity[0]));
        bolt.embedded.as_mut().unwrap().ticks = 1199;
        assert!(!bolt.tick_embedded(true));
    }

    #[test]
    fn upstream_weapon_defaults_and_damage_profiles_are_preserved() {
        let catapult = Machine::new(WeaponKind::Catapult, OWNER, 90.0).unwrap();
        let ballista = Machine::new(WeaponKind::Ballista, OWNER, 90.0).unwrap();
        assert_eq!(catapult.health, 600.0);
        assert_eq!(ballista.health, 200.0);
        assert_eq!(Ammunition::Cobble.damage(), 65.0);
        assert_eq!(Ammunition::Cluster.pellets(), 12);
        assert_eq!(Ammunition::Cluster.damage(), 25.0);
        assert_eq!(Ammunition::FirePot.blast_power(), 1.5);
        assert_eq!(Ammunition::FirePot.fire_radius(), 2);
        assert_eq!(Ammunition::ExplosivePot.blast_power(), 3.5);
        assert_eq!(Ammunition::BallistaBolt.damage(), 20.0);
    }

    #[test]
    fn configured_health_and_projectile_profiles_survive_save_and_reload() {
        let config: Config = serde_json::from_str(r#"{"catapultHealth":900,"catapultCobbleDamage":100,"catapultCobbleDestruction":6,"ballistaHealth":300,"ballistaProjectileDamage":42,"firePotRange":5}"#).unwrap();
        let mut machine =
            Machine::new_configured(WeaponKind::Catapult, OWNER, 0.0, config).unwrap();
        assert_eq!(machine.health, 900.0);
        assert!(!machine.damage(50.0));
        let mut restored = Machine::decode(&machine.encode().unwrap()).unwrap();
        assert_eq!(restored.max_health(), 900.0);
        assert_eq!(restored.repair(100), 50);
        restored.apply_health_config(Config::default());
        assert_eq!(restored.health, 600.0);
        assert_eq!(restored.max_health(), 600.0);
        assert!(restored.validate());

        for (ammunition, damage, blast, fire) in [
            (Ammunition::Cobble, 100.0, 6.0, 0),
            (Ammunition::BallistaBolt, 42.0, 0.0, 0),
            (Ammunition::FirePot, 15.0, 1.5, 5),
        ] {
            let mut shot = Projectile::new_configured(
                Shot {
                    ammunition,
                    origin: [0.0; 3],
                    velocity: [1.0, 0.0, 0.0],
                    owner: OWNER,
                    team_owner: OWNER,
                    pellet_index: 0,
                    pellet_count: 1,
                },
                config,
            )
            .unwrap();
            assert_eq!(
                (shot.damage, shot.blast_power, shot.fire_radius),
                (damage, blast, fire)
            );
            assert!(shot.record_entity_contact([8; 16], Some(true)));
            let restored = Projectile::decode(&shot.encode().unwrap()).unwrap();
            assert_eq!(
                restored.damage,
                if ammunition == Ammunition::BallistaBolt {
                    damage
                } else {
                    damage * 0.5
                }
            );
            assert_eq!(restored.fire_radius, fire);
        }
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn launched_explosive_pot_uses_fixed_release_power_despite_config() {
        for configured in [0.0, 7.0, 64.0] {
            let config: Config = serde_json::from_value(serde_json::json!({
                "explosionPotDestruction": configured
            }))
            .unwrap();
            let mut pot = Projectile::new_configured(
                Shot {
                    ammunition: Ammunition::ExplosivePot,
                    origin: [0.0; 3],
                    velocity: [1.0, 0.0, 0.0],
                    owner: OWNER,
                    team_owner: OWNER,
                    pellet_index: 0,
                    pellet_count: 1,
                },
                config,
            )
            .unwrap();
            assert!(pot.on_actor_loaded(config));
            assert_eq!(pot.blast_power, 3.5);
            assert!(pot.record_entity_contact([8; 16], Some(true)));
            let mut restored = Projectile::decode(&pot.encode().unwrap()).unwrap();
            assert_eq!(restored.blast_power, 1.75);
            assert!(restored.on_actor_loaded(config));
            assert_eq!(restored.blast_power, configured as f32);
            assert!(restored.validate());
        }
    }

    #[test]
    fn catapult_progression_requires_loaded_ammo_and_emits_twelve_cluster_shots() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        let operator = [8; 16];
        assert!(machine.ready_for_ammunition());
        assert!(machine.load_ammunition(Ammunition::Cluster));
        assert!(machine.tick(true, [0.0, 3.75, 0.0], operator).is_empty());
        let shots = machine.tick(true, [0.0, 3.75, 0.0], operator);
        assert_eq!(shots.len(), 12);
        assert!(shots.iter().all(|shot| shot.owner == operator));
        assert_ne!(shots[0].owner, machine.owner);
        assert!(shots.iter().all(|shot| shot.pellet_count == 12));
        assert!(
            shots
                .iter()
                .all(|shot| shot.velocity.iter().all(|v| v.is_finite()))
        );
    }

    #[test]
    fn all_catapult_ammunition_uses_unit_aim_spread_and_preserves_impact_state() {
        let normalizer = (1.0_f64 + 0.875_f64.powi(2)).sqrt();
        let direction = [0.0, 0.875 / normalizer, 1.0 / normalizer];
        for (range, speed) in [(0.0, CATAPULT_MIN_SPEED), (100.0, CATAPULT_MAX_SPEED)] {
            for ammunition in [
                Ammunition::Cobble,
                Ammunition::Cluster,
                Ammunition::FirePot,
                Ammunition::ExplosivePot,
            ] {
                let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
                let _ = machine.set_range(range);
                assert!(machine.load_ammunition(ammunition));
                let shots = (0..7)
                    .map(|_| machine.tick(true, [0.0, 3.75, 0.0], OWNER))
                    .find(|shots| !shots.is_empty())
                    .expect("catapult fires");
                assert_eq!(shots.len(), ammunition.pellets());
                for (index, shot) in shots.into_iter().enumerate() {
                    assert_eq!(usize::from(shot.pellet_index), index);
                    let bound = 0.017_227_5 * ammunition.accuracy() + 1e-12;
                    for (actual, nominal) in shot.velocity.into_iter().zip(direction) {
                        assert!((actual / speed - nominal).abs() <= bound);
                    }
                    let mut projectile = Projectile::new(shot).unwrap();
                    assert_eq!(projectile.impact_damage(speed), ammunition.damage());
                    assert!(projectile.advance(false));
                    assert_eq!(projectile.damage_for_next_hit(), ammunition.damage());
                    let restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
                    for (actual, expected) in restored.position.into_iter().zip(projectile.position)
                    {
                        assert!((actual - expected).abs() < 1e-12);
                    }
                    for (actual, expected) in restored.velocity.into_iter().zip(projectile.velocity)
                    {
                        assert!((actual - expected).abs() < 1e-12);
                    }
                    assert_eq!(restored.hit_count, 1);
                    assert_eq!(restored.damage, ammunition.damage() * 0.5);
                    assert_eq!(restored.blast_power, ammunition.blast_power() * 0.5);
                    assert_eq!(restored.fire_radius, ammunition.fire_radius());
                }
            }
        }
    }

    #[test]
    fn ballista_places_drawn_then_requires_full_redraw_and_obeys_pitch_yaw() {
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 90.0).unwrap();
        assert!(machine.ready_for_ammunition());
        assert!(machine.load_ammunition(Ammunition::BallistaBolt));
        assert_eq!(machine.tick(true, [0.0; 3], OWNER).len(), 1);
        assert!(!machine.ready_for_ammunition());
        assert!(!machine.load_ammunition(Ammunition::BallistaBolt));
        // The release decrements the ten-tick cooldown before advancing the draw.
        for _ in 0..9 {
            assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        }
        for _ in 0..(BALLISTA_DRAW_TICKS - 1) {
            assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        }
        assert!(!machine.ready_for_ammunition());
        assert!(!machine.load_ammunition(Ammunition::BallistaBolt));
        assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        assert!(machine.ready_for_ammunition());
        assert!(machine.load_ammunition(Ammunition::BallistaBolt));
        assert!(!machine.ready_for_ammunition());
        assert!(machine.set_aim(90.0, -20.0));
        let shots = machine.tick(true, [0.0, 1.3, 0.0], OWNER);
        assert_eq!(shots.len(), 1);
        assert!(shots[0].velocity[0] < 0.0);
        assert!(shots[0].velocity[1] > 0.0);
        assert!(
            (shots[0].velocity.iter().map(|v| v * v).sum::<f64>().sqrt() - BALLISTA_SPEED).abs()
                < 1e-9
        );
    }

    #[test]
    fn emplacement_acceleration_limits_and_coasting_survive_restart() {
        for (kind, limit) in [
            (WeaponKind::Catapult, 10.0 / 69.0),
            (WeaponKind::Ballista, 7.0 / 69.0),
        ] {
            let mut machine = Machine::new(kind, OWNER, 90.0).unwrap();
            let first = machine.movement(crate::PLAYER_INPUT_FORWARD, true);
            assert!((first[0] + 0.01).abs() < 1e-8);
            for _ in 0..100 {
                machine.movement(crate::PLAYER_INPUT_FORWARD, true);
            }
            assert_eq!(machine.speed, limit);
            let mut machine = Machine::decode(&machine.encode().unwrap()).unwrap();
            let motion = machine.movement(0, false);
            assert_eq!(machine.speed, limit - 0.005);
            assert!(motion[0] < 0.0);
            for _ in 0..100 {
                machine.movement(0, false);
            }
            assert_eq!(machine.speed, 0.0);
            for _ in 0..100 {
                machine.movement(crate::PLAYER_INPUT_BACKWARD, true);
            }
            assert_eq!(machine.speed, -limit);
        }
    }

    #[test]
    fn partial_ballista_draw_and_aim_advance_persistent_revision() {
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 0.0).unwrap();
        assert!(machine.set_aim(90.0, -15.0));
        let aim_revision = machine.revision;
        assert!(aim_revision > 0);
        assert!(machine.set_aim(90.0, -15.0));
        assert_eq!(machine.revision, aim_revision);
        assert!(machine.load_ammunition(Ammunition::BallistaBolt));
        assert_eq!(machine.tick(true, [0.0; 3], OWNER).len(), 1);
        let fired_revision = machine.revision;
        machine.tick(true, [0.0; 3], OWNER);
        assert!(machine.revision > fired_revision);
        for _ in 0..8 {
            machine.tick(true, [0.0; 3], OWNER);
        }
        let cooldown_revision = machine.revision;
        for _ in 0..99 {
            machine.tick(true, [0.0; 3], OWNER);
        }
        assert!(machine.revision > cooldown_revision);
        let mut restored = Machine::decode(&machine.encode().unwrap()).unwrap();
        assert_eq!((restored.yaw, restored.pitch), (90.0, -15.0));
        assert!(!restored.ready_for_ammunition());
        assert!(restored.tick(true, [0.0; 3], OWNER).is_empty());
        assert!(restored.ready_for_ammunition());
        let revision = restored.revision;
        restored.tick(true, [0.0; 3], OWNER);
        assert_eq!(restored.revision, revision);
    }

    #[test]
    fn ballista_clamps_pitch_without_discarding_yaw() {
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 0.0).unwrap();
        machine.update_rider_aim(90.0, 75.0, true);
        assert_eq!((machine.yaw, machine.pitch), (90.0, 40.0));
        machine.update_rider_aim(-90.0, -75.0, true);
        assert_eq!((machine.yaw, machine.pitch), (270.0, -40.0));
        machine.update_rider_aim(0.0, f32::NAN, true);
        assert_eq!((machine.yaw, machine.pitch), (270.0, -40.0));
    }

    #[test]
    fn catapult_steers_by_quarter_degree_and_ignores_rider_look() {
        use crate::{PLAYER_INPUT_FORWARD, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT};
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        let motion = machine.movement(PLAYER_INPUT_FORWARD | PLAYER_INPUT_LEFT, true);
        assert_eq!(machine.yaw, 359.75);
        assert!(motion[0] > 0.0 && motion[2] > 0.0);
        machine.update_rider_aim(180.0, -40.0, true);
        assert_eq!((machine.yaw, machine.pitch), (359.75, 0.0));
        machine.update_rider_aim(180.0, 40.0, false);
        assert_eq!((machine.yaw, machine.pitch), (359.75, 0.0));
        machine.movement(PLAYER_INPUT_RIGHT, true);
        assert_eq!(machine.yaw, 0.0);
        let revision = machine.revision;
        machine.speed = 0.0;
        machine.movement(PLAYER_INPUT_LEFT | PLAYER_INPUT_RIGHT, true);
        machine.movement(PLAYER_INPUT_LEFT, false);
        assert_eq!(machine.revision, revision);
        let mut restored = Machine::decode(&machine.encode().unwrap()).unwrap();
        restored.movement(PLAYER_INPUT_RIGHT, true);
        assert_eq!(restored.yaw, 0.25);
        assert_eq!(restored.pitch, 0.0);
    }

    #[test]
    fn legacy_catapult_pitch_is_levelled_once() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 135.0).unwrap();
        machine.pitch = -25.0;
        let mut restored = Machine::decode(&machine.encode().unwrap()).unwrap();
        restored.restore_level_catapult();
        assert_eq!(
            (restored.yaw, restored.pitch, restored.revision),
            (135.0, 0.0, 1)
        );
        restored.restore_level_catapult();
        assert_eq!(restored.revision, 1);
    }

    #[test]
    fn ballista_moves_before_aim_and_npc_aim_steps_across_wrap() {
        use crate::{PLAYER_INPUT_FORWARD, PLAYER_INPUT_RIGHT};
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 359.75).unwrap();
        let motion = machine.movement(PLAYER_INPUT_FORWARD | PLAYER_INPUT_RIGHT, true);
        assert_eq!(machine.yaw, 0.0);
        assert_eq!(motion[0], 0.0);
        assert!(motion[2] > 0.0);
        machine.update_rider_aim(180.0, 70.0, true);
        assert_eq!((machine.yaw, machine.pitch), (180.0, 40.0));
        machine.update_rider_aim(359.75, 39.75, true);
        machine.update_rider_aim(1.0, 90.0, false);
        assert_eq!((machine.yaw, machine.pitch), (0.25, 40.0));
        machine.update_rider_aim(359.75, -90.0, false);
        assert_eq!((machine.yaw, machine.pitch), (359.75, 39.5));
        for _ in 0..160 {
            machine.update_rider_aim(359.75, -90.0, false);
        }
        assert_eq!((machine.yaw, machine.pitch), (359.75, -40.0));
        let revision = machine.revision;
        machine.update_rider_aim(359.75, -90.0, false);
        assert_eq!(machine.revision, revision);
    }

    #[test]
    fn mounted_catapult_range_input_is_bounded_and_persistent() {
        use crate::{PLAYER_INPUT_FORWARD, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT};
        use moddedmc_api::abi::PLAYER_INPUT_SPRINT as RANGE;
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        let revision = machine.revision;
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_RIGHT),
            None
        );
        assert_eq!(machine.adjust_range_from_input(PLAYER_INPUT_LEFT), None);
        assert_eq!(machine.adjust_range_from_input(PLAYER_INPUT_FORWARD), None);
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_LEFT | PLAYER_INPUT_RIGHT),
            None
        );
        assert_eq!(machine.revision, revision);
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_LEFT | PLAYER_INPUT_FORWARD),
            Some(98.0)
        );
        machine.movement(RANGE | PLAYER_INPUT_LEFT, true);
        assert_eq!(machine.yaw, 0.0);
        let mut machine = Machine::decode(&machine.encode().unwrap()).unwrap();
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_RIGHT),
            Some(100.0)
        );
        assert!(machine.set_range(0.5));
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_LEFT),
            Some(0.0)
        );
        assert_eq!(
            machine.adjust_range_from_input(RANGE | PLAYER_INPUT_LEFT),
            None
        );
        let mut ballista = Machine::new(WeaponKind::Ballista, OWNER, 0.0).unwrap();
        assert_eq!(
            ballista.adjust_range_from_input(RANGE | PLAYER_INPUT_LEFT),
            None
        );
    }

    #[test]
    fn trigger_clears_on_next_periodic_vehicle_check_and_keeps_last_operator() {
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 0.0).unwrap();
        let operator = [5; 16];
        machine.tick_with_input(Some(true), [0.0; 3], operator);
        for _ in 0..18 {
            machine.tick_with_input(None, [0.0; 3], [0; 16]);
        }
        assert!(machine.triggering);
        assert_eq!(machine.unmanned_ticks, 18);
        // A trigger sample with a missing identity cannot renew the latch.
        machine.tick_with_input(Some(true), [0.0; 3], [0; 16]);
        assert!(!machine.triggering);
        assert_eq!(machine.last_operator, Some(operator));
        assert!(machine.validate());
    }

    #[test]
    fn catapult_draw_counter_excludes_cooldown_and_legacy_loading_moves_untriggered() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        assert!(machine.load_ammunition(Ammunition::Cobble));
        assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        assert_eq!(machine.tick(false, [0.0; 3], OWNER).len(), 1);
        for _ in 0..29 {
            machine.tick(true, [0.0; 3], OWNER);
        }
        assert!(matches!(
            machine.weapon,
            Weapon::Catapult {
                phase: CatapultPhase::Shot,
                loading_ticks: 0,
                ..
            }
        ));
        machine.tick(true, [0.0; 3], OWNER);
        assert!(matches!(
            machine.weapon,
            Weapon::Catapult {
                phase: CatapultPhase::Shot,
                loading_ticks: 1,
                ..
            }
        ));
        if let Weapon::Catapult { phase, .. } = &mut machine.weapon {
            *phase = CatapultPhase::Loading;
        }
        let Weapon::Catapult { angle: before, .. } = machine.weapon else {
            unreachable!()
        };
        machine.tick(false, [0.0; 3], OWNER);
        assert!(matches!(machine.weapon, Weapon::Catapult {
            phase: CatapultPhase::Loading, angle, loading_ticks: 1, ..
        } if angle < before));
    }

    #[test]
    fn missing_operator_cannot_fire_or_spend_a_loaded_round() {
        for (kind, ammo) in [
            (WeaponKind::Catapult, Ammunition::Cobble),
            (WeaponKind::Ballista, Ammunition::BallistaBolt),
        ] {
            let mut machine = Machine::new(kind, OWNER, 0.0).unwrap();
            assert!(machine.load_ammunition(ammo));
            // Simulate invalid rider input and an older latched save.
            machine.triggering = true;
            assert!(machine.tick(true, [0.0; 3], [0; 16]).is_empty());
            assert!(!machine.triggering);
            assert_eq!(machine.last_operator, None);
            if let Weapon::Catapult { phase, angle, .. } = &mut machine.weapon {
                *phase = CatapultPhase::Shooting;
                *angle = 0.3;
            }
            let mut machine: Machine =
                serde_json::from_slice(&serde_json::to_vec(&machine).unwrap()).unwrap();
            let revision = machine.revision;
            assert!(machine.tick_with_input(None, [0.0; 3], [0; 16]).is_empty());
            assert!(machine.validate());
            assert!(machine.revision > revision);
            let operator = [5; 16];
            let mut shots = machine.tick(true, [0.0; 3], operator);
            if kind == WeaponKind::Catapult {
                shots.extend(machine.tick_with_input(None, [0.0; 3], [0; 16]));
            }
            assert_eq!(shots.len(), 1);
            assert_eq!(shots[0].ammunition, ammo);
            assert_eq!(shots[0].owner, operator);
            assert_eq!(machine.last_operator, Some(operator));
        }
    }

    #[test]
    fn catapult_redraw_advances_during_cooldown_and_survives_restart() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        assert!(machine.load_ammunition(Ammunition::Cobble));
        assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        assert_eq!(machine.tick(true, [0.0; 3], OWNER).len(), 1);
        assert_eq!(machine.cooldown, 30);
        let revision = machine.revision;
        for _ in 0..10 {
            assert!(machine.tick(true, [0.0; 3], OWNER).is_empty());
        }
        assert!(machine.revision > revision);
        assert_eq!(machine.cooldown, 20);
        let mut restored = Machine::decode(&machine.encode().unwrap()).unwrap();
        assert_eq!(restored.weapon, machine.weapon);
        let Weapon::Catapult { angle, .. } = restored.weapon else {
            panic!("expected catapult state");
        };
        assert!((angle - 0.60).abs() < 1e-6);
        assert!(restored.tick(false, [0.0; 3], OWNER).is_empty());
        let Weapon::Catapult { angle: paused, .. } = restored.weapon else {
            panic!("expected catapult state");
        };
        assert_eq!(paused, angle);
        for _ in 0..18 {
            assert!(restored.tick(true, [0.0; 3], OWNER).is_empty());
        }
        assert_eq!(restored.cooldown, 1);
        assert!(!restored.load_ammunition(Ammunition::Cobble));
        assert!(restored.tick(true, [0.0; 3], OWNER).is_empty());
        assert_eq!(restored.cooldown, 0);
        let Weapon::Catapult { angle, .. } = restored.weapon else {
            panic!("expected catapult state");
        };
        assert!((angle - (0.65 - 29.0 * 0.005)).abs() < 1e-6);
        for _ in 0..240 {
            if restored.ready_for_ammunition() {
                break;
            }
            assert!(restored.tick(true, [0.0; 3], OWNER).is_empty());
        }
        assert!(restored.load_ammunition(Ammunition::Cobble));
    }

    #[test]
    fn catapult_draw_pauses_when_trigger_releases_and_resumes_on_repress() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        assert!(machine.load_ammunition(Ammunition::Cobble));
        machine.tick(true, [0.0; 3], OWNER);
        let shots = machine.tick(true, [0.0; 3], OWNER);
        assert_eq!(shots.len(), 1);
        for _ in 0..30 {
            machine.tick(false, [0.0; 3], OWNER);
        }
        machine.tick(true, [0.0; 3], OWNER);
        let Weapon::Catapult {
            angle: drawing_angle,
            ..
        } = machine.weapon
        else {
            panic!("expected catapult state");
        };
        machine.tick(false, [0.0; 3], OWNER);
        let Weapon::Catapult {
            angle: paused_angle,
            ..
        } = machine.weapon
        else {
            panic!("expected catapult state");
        };
        assert_eq!(paused_angle, drawing_angle);
        machine.tick(true, [0.0; 3], OWNER);
        let Weapon::Catapult {
            angle: resumed_angle,
            ..
        } = machine.weapon
        else {
            panic!("expected catapult state");
        };
        assert!(resumed_angle < paused_angle);
    }

    #[test]
    fn projectile_flight_drag_gravity_piercing_and_restart_state_are_bounded() {
        let shot = Shot {
            ammunition: Ammunition::Cobble,
            origin: [1.0, 5.0, -2.0],
            velocity: [1.0, 2.0, 0.0],
            owner: OWNER,
            team_owner: [6; 16],
            pellet_index: 0,
            pellet_count: 1,
        };
        let mut projectile = Projectile::new(shot).unwrap();
        assert!(projectile.is_launch_crew(OWNER));
        assert!(!projectile.is_launch_crew([6; 16]));
        assert!(!projectile.is_launch_crew([4; 16]));
        let (min, max) = projectile.owner_clearance_bounds();
        assert!((min[0] - (1.0 - 0.425 - 1.0)).abs() < 1e-6);
        assert_eq!(min[1], 4.0);
        assert!((max[1] - 8.85).abs() < 1e-6);
        projectile.left_owner = true;
        let bytes = projectile.encode().unwrap();
        projectile = Projectile::decode(&bytes).unwrap();
        assert!(projectile.left_owner);
        assert!(!projectile.is_launch_crew(OWNER));
        assert!(projectile.advance(false));
        assert_eq!(projectile.position, [2.0, 7.0, -2.0]);
        assert!((projectile.velocity[0] - 0.99).abs() < 1e-9);
        assert!((projectile.velocity[1] - 1.92).abs() < 1e-9);
        assert_eq!(projectile.damage_for_next_hit(), 65.0);
        assert_eq!(projectile.damage_for_next_hit(), 32.5);
        assert_eq!(projectile.hit_count, 2);
    }

    #[test]
    fn catapult_splash_is_once_per_projectile_and_survives_save() {
        let shot = Shot {
            ammunition: Ammunition::Cluster,
            origin: [0.0; 3],
            velocity: [1.0, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 12,
        };
        let mut projectile = Projectile::new(shot).unwrap();
        assert!(!projectile.first_splash(false));
        assert!(projectile.first_splash(true));
        let mut restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
        assert!(!restored.first_splash(false));
        assert!(!restored.first_splash(true));
        let mut bolt = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            pellet_count: 1,
            ..shot
        })
        .unwrap();
        assert!(!bolt.first_splash(true));
    }

    #[test]
    fn cobble_uses_launcher_as_causing_entity_without_granting_builder_immunity() {
        let shot = Shot {
            ammunition: Ammunition::Cobble,
            origin: [0.0; 3],
            velocity: [0.0, 0.0, 1.0],
            owner: OWNER,
            team_owner: [6; 16],
            pellet_index: 0,
            pellet_count: 1,
        };
        for ammunition in [
            Ammunition::Cobble,
            Ammunition::Cluster,
            Ammunition::FirePot,
            Ammunition::ExplosivePot,
            Ammunition::BallistaBolt,
        ] {
            let mut projectile = Projectile::new(Shot { ammunition, ..shot }).unwrap();
            assert_eq!(projectile.causing_owner(), OWNER);
            projectile.source_machine = Some([8; 16]);
            let restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
            assert_eq!(
                restored.causing_owner(),
                if ammunition == Ammunition::Cobble {
                    [8; 16]
                } else {
                    OWNER
                }
            );
            assert!(restored.is_launch_crew(OWNER));
            assert!(restored.is_launch_crew([8; 16]));
            assert!(!restored.is_launch_crew([6; 16]));
        }
    }

    #[test]
    fn deferred_projectile_step_preserves_trajectory_and_prior_hits_across_restart() {
        let mut projectile = Projectile::new(Shot {
            ammunition: Ammunition::Cobble,
            origin: [15.5, 5.0, 0.0],
            velocity: [3.0, 1.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        })
        .unwrap();
        let position = projectile.position;
        let velocity = projectile.velocity;
        assert!(projectile.advance(false));
        assert!(projectile.mark_hit([9; 16]));
        assert_eq!(projectile.damage_for_next_hit(), 65.0);
        projectile.defer_step(position, velocity);
        projectile = Projectile::decode(&projectile.encode().unwrap()).unwrap();
        assert_eq!(projectile.position, position);
        assert_eq!(projectile.velocity, velocity);
        assert_eq!(projectile.age, 1);
        assert_eq!(projectile.damage, 32.5);
        assert!(!projectile.mark_hit([9; 16]));
        assert!(projectile.advance(false));
        assert_eq!(projectile.position, [18.5, 6.0, 0.0]);
        assert_eq!(projectile.age, 2);
    }

    #[test]
    fn rejected_catapult_contact_decays_damage_once_even_after_restart() {
        let shot = Shot {
            ammunition: Ammunition::Cobble,
            origin: [0.0; 3],
            velocity: [3.0, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        };
        for ammunition in [
            Ammunition::Cobble,
            Ammunition::Cluster,
            Ammunition::FirePot,
            Ammunition::ExplosivePot,
        ] {
            let mut projectile = Projectile::new(Shot { ammunition, ..shot }).unwrap();
            assert!(!projectile.record_entity_contact([8; 16], None));
            assert_eq!(projectile.damage, ammunition.damage());
            assert!(projectile.record_entity_contact([8; 16], Some(false)));
            let mut restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
            assert_eq!(restored.damage, ammunition.damage() * 0.5);
            assert_eq!(restored.blast_power, ammunition.blast_power() * 0.5);
            assert_eq!(restored.hit_count, 1);
            assert!(!restored.record_entity_contact([8; 16], Some(false)));
            assert!(restored.record_entity_contact([9; 16], Some(true)));
            assert_eq!(restored.damage, ammunition.damage() * 0.25);
            assert_eq!(restored.blast_power, ammunition.blast_power() * 0.25);
            assert_eq!(restored.hit_count, 2);
        }
        let mut bolt = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            ..shot
        })
        .unwrap();
        assert!(!bolt.record_entity_contact([8; 16], Some(false)));
        assert!(bolt.hit_entities.is_empty());
        assert_eq!(bolt.hit_count, 0);
        assert!(bolt.record_entity_contact([9; 16], Some(true)));
        assert_eq!(bolt.hit_count, 1);
    }

    #[test]
    fn underwater_expiry_allows_final_sweep_and_preserves_total_age() {
        let shot = Shot {
            ammunition: Ammunition::Cobble,
            origin: [0.0; 3],
            velocity: [1.0, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        };
        for ammunition in [
            Ammunition::Cobble,
            Ammunition::Cluster,
            Ammunition::FirePot,
            Ammunition::ExplosivePot,
        ] {
            let mut projectile = Projectile::new(Shot { ammunition, ..shot }).unwrap();
            projectile.age = 399;
            assert!(projectile.advance(true));
            assert!(!projectile.expires_after_sweep(true));
            let mut restored = Projectile::decode(&projectile.encode().unwrap()).unwrap();
            let before = restored.position;
            assert!(restored.advance(true));
            assert_eq!(restored.age, 401);
            assert_ne!(restored.position, before);
            assert!(restored.record_entity_contact([8; 16], Some(true)));
            assert_eq!(restored.damage, ammunition.damage() * 0.5);
            assert!(restored.expires_after_sweep(true));
            assert!(!restored.expires_after_sweep(false));

            // Entering water late in the flight uses total flight age.
            projectile.age = 500;
            assert!(projectile.advance(false));
            assert!(!projectile.expires_after_sweep(false));
            assert!(projectile.advance(true));
            assert!(projectile.expires_after_sweep(true));
        }
        let mut arrow = Projectile::new(Shot {
            ammunition: Ammunition::BallistaBolt,
            ..shot
        })
        .unwrap();
        arrow.age = 400;
        assert!(arrow.advance(true));
        assert!(!arrow.expires_after_sweep(true));
        arrow.age = 3199;
        assert!(arrow.advance(true));
        assert_eq!(arrow.age, 3200);
        assert!(!arrow.advance(true));
    }

    #[test]
    fn water_physics_distinguish_catapult_shots_from_ballista_arrows() {
        let catapult = Shot {
            ammunition: Ammunition::Cobble,
            origin: [0.0; 3],
            velocity: [0.0, 0.0, 1.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        };
        let arrow = Shot {
            ammunition: Ammunition::BallistaBolt,
            ..catapult
        };
        let mut catapult = Projectile::new(catapult).unwrap();
        let mut arrow = Projectile::new(arrow).unwrap();
        assert!(catapult.advance(true));
        assert!(arrow.advance(true));
        assert!((catapult.velocity[1] + 0.01).abs() < 1e-9);
        assert!((catapult.velocity[2] - 0.99).abs() < 1e-9);
        assert!((arrow.velocity[2] - 0.6).abs() < 1e-9);
        assert!((arrow.velocity[1] + 0.05).abs() < 1e-9);
    }

    #[test]
    fn machine_damage_repair_and_corrupt_persistence_fail_closed() {
        let mut machine = Machine::new(WeaponKind::Catapult, OWNER, 0.0).unwrap();
        assert!(!machine.damage(f32::NAN));
        assert!(!machine.damage(-1.0));
        assert!(!machine.damage(50.0));
        assert_eq!(machine.repair(30), 30);
        assert_eq!(machine.health, 580.0);
        assert!(machine.damage(600.0));
        assert_eq!(machine.repair(30), 0);
        let mut machine = Machine::new(WeaponKind::Ballista, OWNER, 0.0).unwrap();
        assert!(!machine.damage(50.0));
        assert_eq!(machine.repair(12), 12);
        assert_eq!(machine.health, 162.0);
        assert!(Machine::decode(&[0xff]).is_none());
        assert!(Machine::new(WeaponKind::Ballista, [0; 16], 0.0).is_none());
    }

    #[test]
    fn cart_damage_rejects_invalid_input_and_advances_revision() {
        let mut cart = Cart::new(CartKind::Transport, OWNER, 0.0).unwrap();
        let revision = cart.revision;
        assert!(!cart.damage(f32::NAN));
        assert!(!cart.damage(-1.0));
        assert_eq!(cart.revision, revision);
        assert!(!cart.damage(50.0));
        assert_eq!(cart.health, 150.0);
        assert_eq!(cart.revision, revision + 1);
        assert!(cart.damage(150.0));
        assert_eq!(cart.health, 0.0);
        assert!(!cart.damage(1.0));
        assert_eq!(cart.revision, revision + 2);
    }

    #[test]
    fn cart_creative_discard_preserves_no_drop_disposition_after_reload() {
        let mut cart = Cart::new(CartKind::SmallHorse, OWNER, 0.0).unwrap();
        assert!(!cart.damage(1.0));
        cart.mark_creative_discard();
        let restored: Cart = serde_json::from_slice(&serde_json::to_vec(&cart).unwrap()).unwrap();
        assert!(restored.validate());
        assert_eq!(restored.health, 0.0);
        assert!(restored.discard_without_drops);
        assert!(!cart.repair(1));

        let mut lethal = Cart::new(CartKind::SmallHorse, OWNER, 0.0).unwrap();
        assert!(lethal.damage(250.0));
        lethal.mark_creative_discard();
        assert!(!lethal.discard_without_drops);
        let mut legacy = serde_json::to_value(&lethal).unwrap();
        legacy
            .as_object_mut()
            .unwrap()
            .remove("discard_without_drops");
        let legacy: Cart = serde_json::from_value(legacy).unwrap();
        assert!(legacy.validate());
        assert!(!legacy.discard_without_drops);
    }

    #[test]
    fn saved_machine_phases_reject_impossible_ammunition_and_draw_state() {
        for kind in [WeaponKind::Catapult, WeaponKind::Ballista] {
            let ammo = match kind {
                WeaponKind::Catapult => Ammunition::Cobble,
                WeaponKind::Ballista => Ammunition::BallistaBolt,
            };
            let mut machine = Machine::new(kind, OWNER, 0.0).unwrap();
            let drawn = serde_json::to_value(&machine).unwrap();
            for (field, value) in [
                ("ammunition", serde_json::json!(ammo)),
                ("loading_ticks", serde_json::json!(1)),
            ] {
                let mut invalid = drawn.clone();
                invalid["weapon"][field] = value;
                assert!(Machine::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());
            }
            let mut invalid = drawn.clone();
            invalid["cooldown"] = serde_json::json!(31);
            assert!(Machine::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());

            // Older placements started undrawn, including the catapult at
            // its already lowered angle. Optional fields were absent.
            let mut legacy = drawn;
            legacy["weapon"]["phase"] = serde_json::json!(match kind {
                WeaponKind::Catapult => "shot",
                WeaponKind::Ballista => "unloaded",
            });
            for field in [
                "revision",
                "speed",
                "triggering",
                "unmanned_ticks",
                "last_operator",
                "configured_max_health",
            ] {
                legacy.as_object_mut().unwrap().remove(field);
            }
            assert!(Machine::decode(&serde_json::to_vec(&legacy).unwrap()).is_some());

            assert!(machine.load_ammunition(ammo));
            let mut invalid = serde_json::to_value(&machine).unwrap();
            invalid["weapon"]["ammunition"] = serde_json::Value::Null;
            assert!(Machine::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());

            // Persist every firing, cooldown and redraw transition, not
            // just the initial and final phases.
            machine.set_range(0.0);
            let mut fired = 0;
            for tick in 0..350 {
                fired += machine.tick(tick != 35, [0.0; 3], OWNER).len();
                machine = Machine::decode(&machine.encode().unwrap()).unwrap();
            }
            assert_eq!(fired, 1);
            assert!(machine.ready_for_ammunition());

            let mut invalid = serde_json::to_value(&machine).unwrap();
            invalid["weapon"]["phase"] = serde_json::json!(match kind {
                WeaponKind::Catapult => "shot",
                WeaponKind::Ballista => "unloaded",
            });
            invalid["weapon"]["loading_ticks"] = serde_json::json!(match kind {
                WeaponKind::Catapult => 262,
                WeaponKind::Ballista => 100,
            });
            assert!(Machine::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());
        }
    }

    #[test]
    #[expect(clippy::unwrap_used, reason = "fixture assertions")]
    fn factory_load_restores_catapult_profile_but_keeps_arrow_nbt_damage() {
        let launch_config: Config = serde_json::from_str(
            r#"{"catapultCobbleDamage":80,"catapultCobbleDestruction":4,"ballistaProjectileDamage":30}"#,
        ).unwrap();
        let reload_config: Config = serde_json::from_str(
            r#"{"catapultCobbleDamage":100,"catapultCobbleDestruction":5,"ballistaProjectileDamage":40}"#,
        ).unwrap();
        let shot = Shot {
            ammunition: Ammunition::Cobble,
            origin: [0.0; 3],
            velocity: [1.0, 0.0, 0.0],
            owner: OWNER,
            team_owner: OWNER,
            pellet_index: 0,
            pellet_count: 1,
        };
        let mut cobble = Projectile::new_configured(shot, launch_config).unwrap();
        assert!(cobble.on_actor_loaded(reload_config));
        assert_eq!((cobble.damage, cobble.blast_power), (80.0, 4.0));
        assert!(cobble.record_entity_contact([8; 16], Some(true)));
        assert_eq!((cobble.damage, cobble.blast_power), (40.0, 2.0));
        let mut restored = Projectile::decode(&cobble.encode().unwrap()).unwrap();
        assert!(restored.on_actor_loaded(reload_config));
        assert_eq!((restored.damage, restored.blast_power), (100.0, 5.0));
        assert!(restored.validate());
        assert_eq!(restored.hit_entities, vec![[8; 16]]);

        let mut bolt = Projectile::new_configured(
            Shot {
                ammunition: Ammunition::BallistaBolt,
                ..shot
            },
            launch_config,
        )
        .unwrap();
        assert!(bolt.on_actor_loaded(reload_config));
        let mut bolt = Projectile::decode(&bolt.encode().unwrap()).unwrap();
        assert!(!bolt.on_actor_loaded(reload_config));
        assert_eq!(bolt.damage, 30.0);
    }

    #[test]
    fn saved_projectile_profiles_reject_corruption_without_losing_valid_decay() {
        for ammunition in [
            Ammunition::Cobble,
            Ammunition::Cluster,
            Ammunition::FirePot,
            Ammunition::ExplosivePot,
            Ammunition::BallistaBolt,
        ] {
            let mut projectile = Projectile::new(Shot {
                ammunition,
                origin: [0.0; 3],
                velocity: [1.0, 0.0, 0.0],
                owner: OWNER,
                team_owner: OWNER,
                pellet_index: 0,
                pellet_count: 1,
            })
            .unwrap();
            assert!(projectile.advance(false));
            assert!(projectile.record_entity_contact([8; 16], Some(true)));
            let saved = serde_json::to_value(&projectile).unwrap();
            for (field, value) in [
                ("damage", serde_json::json!(ammunition.damage() + 1.0)),
                (
                    "blast_power",
                    serde_json::json!(ammunition.blast_power() + 0.25),
                ),
                (
                    "fire_radius",
                    serde_json::json!(ammunition.fire_radius() + 1),
                ),
            ] {
                let mut invalid = saved.clone();
                invalid[field] = value;
                assert!(Projectile::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());
            }
            // Legacy payloads may omit launcher and contact metadata.
            let mut legacy = saved;
            for field in [
                "source_machine",
                "team_owner",
                "hit_entities",
                "configured_damage",
                "configured_blast",
                "configured_fire_radius",
            ] {
                legacy.as_object_mut().unwrap().remove(field);
            }
            assert!(Projectile::decode(&serde_json::to_vec(&legacy).unwrap()).is_some());
            if ammunition == Ammunition::BallistaBolt {
                projectile.embed([1, 0, 0], [1.0, 0.5, 0.5], [1.0, 0.0, 0.0]);
                assert!(projectile.tick_embedded(true));
                assert!(Projectile::decode(&projectile.encode().unwrap()).is_some());
                let mut invalid = serde_json::to_value(&projectile).unwrap();
                invalid["embedded"]["ticks"] = serde_json::json!(projectile.age + 1);
                assert!(Projectile::decode(&serde_json::to_vec(&invalid).unwrap()).is_none());
            }
        }
    }

    #[test]
    fn transport_cart_matches_source_health_speed_and_vehicle_controls() {
        let mut cart = Cart::new(CartKind::Transport, OWNER, 0.0).unwrap();
        assert_eq!(cart.health, 200.0);
        assert!((cart.max_speed() - 15.0 / 69.0).abs() < 1e-6);
        for _ in 0..45 {
            cart.tick(crate::PLAYER_INPUT_FORWARD, true);
        }
        assert!((cart.speed - cart.max_speed()).abs() < 1e-6);
        let yaw = cart.yaw;
        cart.tick(crate::PLAYER_INPUT_RIGHT, true);
        assert!(cart.yaw > yaw);
        for _ in 0..80 {
            cart.tick(0, false);
        }
        assert!(cart.speed.abs() < 1e-6);
    }

    #[test]
    fn small_horse_cart_requires_horse_and_matches_steering_limits() {
        let mut cart = Cart::new(CartKind::SmallHorse, OWNER, 0.0).unwrap();
        assert_eq!(cart.health, 250.0);
        assert!((cart.max_speed() - 22.0 / 69.0).abs() < 1e-6);
        for _ in 0..40 {
            cart.tick(crate::PLAYER_INPUT_FORWARD, true);
        }
        assert_eq!(cart.speed, 0.0);
        assert!(cart.set_horse_attached(true));
        for _ in 0..40 {
            cart.tick(crate::PLAYER_INPUT_FORWARD | crate::PLAYER_INPUT_LEFT, true);
        }
        assert!((cart.speed - cart.max_speed()).abs() < 1e-6);
        assert_eq!(cart.steering, -30.0);
        assert!(!cart.set_horse_attached(true));
        assert!(cart.set_horse_attached(false));
        let speed = cart.speed;
        let yaw = cart.yaw;
        cart.tick(crate::PLAYER_INPUT_FORWARD, true);
        assert!((cart.speed - (speed - 0.002)).abs() < 1e-6);
        assert_eq!(cart.steering, -27.0);
        assert_eq!(cart.yaw, yaw);
        assert!(cart.validate());
    }

    #[test]
    fn cart_actor_state_survives_save_and_restore() {
        let mut cart = Cart::new(CartKind::SmallHorse, OWNER, 45.0).unwrap();
        assert!(cart.set_horse_attached(true));
        for _ in 0..12 {
            cart.tick(
                crate::PLAYER_INPUT_FORWARD | crate::PLAYER_INPUT_RIGHT,
                true,
            );
        }
        let bytes = serde_json::to_vec(&cart).unwrap();
        let restored: Cart = serde_json::from_slice(&bytes).unwrap();
        assert!(restored.validate());
        assert_eq!(restored.kind, CartKind::SmallHorse);
        assert_eq!(restored.owner, OWNER);
        assert!(restored.horse_attached);
        assert_eq!(restored.speed, cart.speed);
        assert_eq!(restored.yaw, cart.yaw);
        assert_eq!(restored.steering, cart.steering);
    }
}
