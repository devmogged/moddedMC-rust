use std::{sync::Arc, time::Duration};

use pumpkin_data::{
    BlockStateId,
    dimension::Dimension,
    packet::{CURRENT_MC_VERSION, clientbound::play as p},
    tag::Block as BlockTag,
};
use pumpkin_protocol::{
    PositionFlag, RawPacket, ServerPacket as _, VarInt,
    codec::lp_vector_3d::LpVector3d,
    java::{
        client::play::{CMoveVehicle, CPlayerPosition, PlayerSpawnData},
        server::play::{
            Action, FLAG_HORIZONTAL_COLLISION, FLAG_ON_GROUND, SClientTickEnd, SConfirmTeleport,
            SMoveVehicle, SPaddleBoat, SPlayerCommand, SPlayerPosition, SPlayerRotation,
        },
    },
    ser::{NetworkReadExt as _, NetworkReadSliceExt as _, ReadingError},
};
use pumpkin_util::math::{
    boundingbox::{BoundingBox, EntityDimensions},
    position::BlockPos,
    vector3::Vector3,
};
use tokio::sync::Mutex;

use crate::{
    Writer, actions,
    bot::send_framed_packet,
    collision::{back_off_from_edge, collide},
    controls::{Controls, yaw_sin_cos},
    entities::Entities,
    fluids::{self, Contact, Kind},
    particles::Observations,
    terrain::World,
    vehicles::Ride,
};

const GRAVITY: f64 = 0.08;
const AIR_DRAG: f32 = 0.98;
const PLAYER_SIZE: EntityDimensions = EntityDimensions::new(0.6, 1.8, 1.62);
const CROUCHING_SIZE: EntityDimensions = EntityDimensions::new(0.6, 1.5, 1.27);
const SWIMMING_SIZE: EntityDimensions = EntityDimensions::new(0.6, 0.6, 0.4);
const BLOCK_BELOW: f64 = 0.500001f32 as f64;
const EFFECT_BLOCK: f64 = 0.2f32 as f64;
const COLLISION_EPSILON: f64 = 1.0e-5f32 as f64;
pub const MAX_MANUAL_TICKS: u16 = 1200;

#[derive(Default, Eq, PartialEq)]
pub enum Mode {
    #[default]
    Off,
    Realtime,
    Manual,
}

#[derive(Default)]
pub struct Player {
    pub position: Vector3<f64>,
    pub mode: Mode,
    pub controls: Controls,
    pub entities: Entities,
    pub particles: Observations,
    pub world_meshes: crate::world_mesh::Meshes,
    pub vehicle: Option<i32>,
    driving: bool,
    ride: Option<Ride>,
    vehicle_position_unknown: bool,
    velocity: Vector3<f64>,
    id: i32,
    yaw: f32,
    pitch: f32,
    on_ground: bool,
    horizontal_collision: bool,
    support: Option<BlockPos>,
    on_ground_no_support: bool,
    crouching: bool,
    swimming: bool,
    fast_lava: bool,
    fall_distance: f64,
    legacy_heartbeat: Vector3<f64>,
    world: World,
    terrain_error: Option<String>,
}

impl Player {
    pub fn observe(&mut self, packet: &RawPacket) -> Result<(), String> {
        if packet.id == p::LEVEL_PARTICLES.0 {
            self.particles.observe(&packet.payload);
        }
        if let Err(error) = self.world.observe(packet.id, &packet.payload) {
            self.terrain_error = Some(error.clone());
            if self.mode != Mode::Off {
                return Err(error);
            }
        }
        self.controls
            .observe(packet.id, &packet.payload)
            .map_err(|error| error.to_string())?;
        self.entities
            .observe(packet.id, &packet.payload)
            .map_err(|error| error.to_string())?;
        self.observe_motion(packet.id, &packet.payload)
            .map_err(|error| error.to_string())
    }

    fn observe_motion(&mut self, id: i32, mut bytes: &[u8]) -> Result<(), ReadingError> {
        if id == p::LOGIN.0 {
            self.id = bytes.get_i32_be()?;
            bytes.get_bool()?;
            let dimensions = entity_count(&mut bytes)?;
            for _ in 0..dimensions {
                bytes.get_str_borrowed()?;
            }
            for _ in 0..3 {
                bytes.get_var_int()?;
            }
            bytes.read_slice_borrowed(3)?;
            self.read_dimension(&mut bytes)?;
        } else if id == p::SET_ENTITY_MOTION.0 && bytes.get_var_int()?.0 == self.id {
            self.velocity = LpVector3d::read(&mut bytes)?.0;
        } else if id == p::EXPLODE.0 {
            // The remaining explosion fields only control audiovisual effects.
            bytes.read_slice_borrowed(32)?;
            if bytes.get_bool()? {
                self.velocity += Vector3::new(
                    bytes.get_f64_be()?,
                    bytes.get_f64_be()?,
                    bytes.get_f64_be()?,
                );
            }
        } else if id == p::RESPAWN.0 {
            self.read_dimension(&mut bytes)?;
            self.terrain_error = None;
            self.velocity = Vector3::default();
            self.on_ground = false;
            self.support = None;
            self.on_ground_no_support = false;
            self.swimming = false;
            self.vehicle = None;
            self.ride = None;
            self.vehicle_position_unknown = false;
        } else if id == p::SET_PASSENGERS.0 {
            let vehicle = bytes.get_var_int()?.0;
            let count = entity_count(&mut bytes)?;
            let mut seat = None;
            for index in 0..count {
                if bytes.get_var_int()?.0 == self.id {
                    seat = Some(index);
                }
            }
            if let Some(seat) = seat {
                let driving = seat == 0;
                if self.vehicle != Some(vehicle) || driving != self.driving {
                    self.ride = None;
                }
                self.vehicle = Some(vehicle);
                self.driving = driving;
                self.vehicle_position_unknown = true;
            } else if self.vehicle == Some(vehicle) {
                self.vehicle = None;
                self.ride = None;
            }
        } else if id == p::MOVE_VEHICLE.0
            && let Some(ride) = &mut self.ride
        {
            ride.correct(&CMoveVehicle::read(&mut bytes, &CURRENT_MC_VERSION)?);
        } else if id == p::REMOVE_ENTITIES.0
            && let Some(vehicle) = self.vehicle
        {
            let count = entity_count(&mut bytes)?;
            for _ in 0..count {
                if bytes.get_var_int()?.0 == vehicle {
                    self.vehicle = None;
                    self.ride = None;
                }
            }
        }
        Ok(())
    }

    fn read_dimension(&mut self, bytes: &mut &[u8]) -> Result<(), ReadingError> {
        let spawn = PlayerSpawnData::read(bytes, &CURRENT_MC_VERSION)?;
        self.fast_lava = spawn.dimension.minecraft_name == Dimension::THE_NETHER.minecraft_name;
        Ok(())
    }

    pub fn teleport(&mut self, update: &CPlayerPosition) -> SConfirmTeleport {
        use PositionFlag as F;
        let relative = |flag| update.relatives.contains(&flag);
        let before = self.position;
        let previous_yaw = self.yaw;
        let previous_pitch = self.pitch;
        self.position = update.position
            + Vector3::new(
                if relative(F::X) { before.x } else { 0.0 },
                if relative(F::Y) { before.y } else { 0.0 },
                if relative(F::Z) { before.z } else { 0.0 },
            );
        self.yaw = update.yaw + if relative(F::YRot) { previous_yaw } else { 0.0 };
        self.pitch = (update.pitch
            + if relative(F::XRot) {
                previous_pitch
            } else {
                0.0
            })
        .clamp(-90.0, 90.0);
        let mut old = self.velocity;
        if relative(F::RotateDelta) {
            let (sin, cos) = (previous_pitch - self.pitch).to_radians().sin_cos();
            let (sin, cos) = (f64::from(sin), f64::from(cos));
            old = Vector3::new(old.x, old.y * cos + old.z * sin, old.z * cos - old.y * sin);
            let (sin, cos) = (previous_yaw - self.yaw).to_radians().sin_cos();
            let (sin, cos) = (f64::from(sin), f64::from(cos));
            old = Vector3::new(old.x * cos + old.z * sin, old.y, old.z * cos - old.x * sin);
        }
        self.velocity = update.delta
            + Vector3::new(
                if relative(F::DeltaX) { old.x } else { 0.0 },
                if relative(F::DeltaY) { old.y } else { 0.0 },
                if relative(F::DeltaZ) { old.z } else { 0.0 },
            );
        self.legacy_heartbeat = self.position;
        // Legacy scenarios need a changed position to make Pumpkin stream the new chunk.
        self.legacy_heartbeat.y -= 0.1;
        self.fall_distance = 0.0;
        self.support = None;
        self.on_ground_no_support = false;
        self.vehicle_position_unknown = false;
        SConfirmTeleport {
            teleport_id: update.teleport_id,
            position: self.position,
            yaw: self.yaw,
            pitch: self.pitch,
        }
    }

    pub fn set_mode(&mut self, mode: &str) -> Result<(), String> {
        self.mode = match mode {
            "off" => Mode::Off,
            "on" if self.terrain_error.is_none() => Mode::Realtime,
            "manual" if self.terrain_error.is_none() => Mode::Manual,
            "on" | "manual" => {
                return Err(format!(
                    "cannot simulate movement: {}",
                    self.terrain_error.as_deref().unwrap_or_default()
                ));
            }
            _ => return Err("physics requires on, off or manual".into()),
        };
        Ok(())
    }

    pub fn check(&self, args: &str) -> Result<(&'static str, Vector3<f64>), String> {
        if self.vehicle.is_some() || self.vehicle_position_unknown {
            return Err(
                "local pos and vel assertions require an unmounted bot with a known position"
                    .into(),
            );
        }
        let args = args.split_whitespace().collect::<Vec<_>>();
        let [kind, x, y, z, "within", tolerance] = args.as_slice() else {
            return Err("expect requires pos or vel followed by x y z within tolerance".into());
        };
        let (kind, actual) = match *kind {
            "pos" => ("pos", self.position),
            "vel" => ("vel", self.velocity),
            _ => return Err("expect requires pos or vel".into()),
        };
        let [x, y, z, tolerance] =
            [x, y, z, tolerance].map(|value| value.parse::<f64>().unwrap_or(f64::NAN));
        if ![x, y, z, tolerance].into_iter().all(f64::is_finite) || tolerance < 0.0 {
            return Err("expect requires finite coordinates and a nonnegative tolerance".into());
        }
        let target = Vector3::new(x, y, z);
        let distance = (actual - target).length_squared().sqrt();
        if distance <= tolerance {
            Ok((kind, actual))
        } else {
            Err(format!(
                "expected bot {kind} {target:?} within {tolerance}, got {actual:?} (distance {distance})"
            ))
        }
    }

    pub fn check_vehicle(&self, expected: &str) -> Result<(), String> {
        let actual = self.vehicle.and_then(|id| self.entities.kind(id));
        let actual = actual.map_or("none", |kind| kind.resource_name);
        if actual == expected.strip_prefix("minecraft:").unwrap_or(expected)
            && (actual != "none" || self.vehicle.is_none())
        {
            Ok(())
        } else {
            Err(format!(
                "expected riding {expected}, got {actual} (id {:?})",
                self.vehicle
            ))
        }
    }

    pub fn check_block(&self, args: &str) -> Result<String, String> {
        if let Some(error) = &self.terrain_error {
            return Err(format!("cannot read client block state: {error}"));
        }
        self.world.check(args)
    }

    fn steer(&mut self, has_carrot: bool) -> Option<(SMoveVehicle, Option<SPaddleBoat>)> {
        use pumpkin_data::entity::EntityType;
        let id = self.vehicle.filter(|_| self.driving)?;
        let mount = self.entities.get(id)?;
        let controlled = mount.kind.boat.is_some()
            || mount.saddled
                && (mount.kind.id == EntityType::HORSE.id
                    || mount.kind.id == EntityType::PIG.id && has_carrot);
        if !controlled {
            self.ride = None;
            return None;
        }
        let rotation = self.rotation();
        self.ride.get_or_insert_with(|| Ride::new(id, mount)).tick(
            &self.world,
            &self.entities,
            &self.controls,
            rotation,
        )
    }

    fn below(&self) -> BlockStateId {
        self.on_block(BLOCK_BELOW)
    }

    fn on_block(&self, offset: f64) -> BlockStateId {
        let mut below = (self.position - Vector3::new(0.0, offset, 0.0)).floor_to_i32();
        if let Some(BlockPos(support)) = self.support {
            let state = self.world.block(support).unwrap_or(BlockStateId::AIR);
            let block = state.to_block_id();
            if (offset <= 0.5 && block.has_tag(BlockTag::MINECRAFT_FENCES))
                || block.has_tag(BlockTag::MINECRAFT_WALLS)
                || state.to_block().name.ends_with("_fence_gate")
            {
                return state;
            }
            below.x = support.x;
            below.z = support.z;
        }
        self.world.block(below).unwrap_or(BlockStateId::AIR)
    }

    pub const fn look(&mut self, yaw: f32, pitch: f32) -> (bool, bool) {
        self.yaw = yaw;
        self.pitch = pitch;
        (self.on_ground, self.horizontal_collision)
    }

    pub const fn rotation(&self) -> (f32, f32) {
        (self.yaw, self.pitch)
    }

    pub fn reposition(&mut self, position: Vector3<f64>) {
        self.position = position;
        self.legacy_heartbeat = position;
        self.velocity = Vector3::default();
        self.on_ground = false;
        self.support = None;
        self.on_ground_no_support = false;
        self.fall_distance = 0.0;
        self.vehicle_position_unknown = false;
    }

    fn bounds(&mut self) -> BoundingBox {
        let standing = BoundingBox::new_from_pos(
            self.position.x,
            self.position.y,
            self.position.z,
            &PLAYER_SIZE,
        );
        if self.swimming {
            self.crouching = false;
            return BoundingBox::new_from_pos(
                self.position.x,
                self.position.y,
                self.position.z,
                &SWIMMING_SIZE,
            );
        }
        self.crouching = !self.controls.flying()
            && (self.controls.sneaking()
                || self.crouching && !self.world.shapes(standing).is_empty());
        if self.crouching {
            BoundingBox::new_from_pos(
                self.position.x,
                self.position.y,
                self.position.z,
                &CROUCHING_SIZE,
            )
        } else {
            standing
        }
    }

    fn jump(&mut self, speed: &mut Vector3<f64>, liquid: Option<(Kind, f64)>) {
        self.controls.jump_delay = self.controls.jump_delay.saturating_sub(1);
        if !self.controls.jumping() {
            self.controls.jump_delay = 0;
            return;
        }
        if liquid.is_some_and(|(_, depth)| !self.on_ground || depth > fluids::JUMP_THRESHOLD) {
            speed.y += fluids::SWIM_LIFT;
            return;
        }
        if self.on_ground && !self.controls.flying() && self.controls.jump_delay == 0 {
            let here = self
                .world
                .block(self.position.floor_to_i32())
                .unwrap_or(BlockStateId::AIR);
            let factor = here.to_block().jump_velocity_multiplier;
            let factor = if factor == 1.0 {
                self.below().to_block().jump_velocity_multiplier
            } else {
                factor
            };
            let power = 0.42f32 * factor;
            if power > 1.0e-5 {
                speed.y = speed.y.max(f64::from(power));
                if self.controls.sprinting {
                    let (sin, cos) = yaw_sin_cos(self.yaw);
                    speed.x -= sin * 0.2;
                    speed.z += cos * 0.2;
                }
            }
            self.controls.jump_delay = 10;
        }
    }

    fn fluid_input(&mut self, speed: &mut Vector3<f64>, contact: &Contact) -> Option<(Kind, f64)> {
        let water = contact.depth(Kind::Water) > 0.0;
        let feet = self.position.floor_to_i32();
        self.swimming = !self.controls.flying()
            && self.controls.sprinting
            && if self.swimming {
                water
            } else {
                contact.eyes_in_water && fluids::water_at(&self.world, feet)
            };
        if self.controls.flying() {
            return None;
        }
        contact.apply_current(speed, self.fast_lava);
        let kind = contact.kind()?;
        if water && self.controls.shift_pressed() {
            speed.y -= fluids::SWIM_LIFT;
        }
        Some((kind, contact.depth(kind)))
    }

    fn apply_swim_pitch(&self, speed: &mut Vector3<f64>) {
        if !self.swimming {
            return;
        }
        let look_y = -yaw_sin_cos(self.pitch).0;
        if look_y <= 0.0
            || self.controls.jumping()
            || fluids::water_at(
                &self.world,
                (self.position + Vector3::new(0.0, 1.0 - 0.1, 0.0)).floor_to_i32(),
            )
        {
            speed.y += (look_y - speed.y) * if look_y < -0.2 { 0.085 } else { 0.06 };
        }
    }

    fn update_support(&mut self, feet: BoundingBox, moved: Vector3<f64>) {
        if self.on_ground {
            let primary = self.world.supporting_block(feet, self.position);
            self.support = if primary.is_some() || self.on_ground_no_support {
                primary
            } else {
                let before = feet.shift(Vector3::new(-moved.x, 0.0, -moved.z));
                self.world.supporting_block(before, self.position)
            };
            self.on_ground_no_support = primary.is_none();
        } else {
            self.support = None;
            self.on_ground_no_support = false;
        }
    }

    // LivingEntity.aiStep trims velocity, applies jump, then dispatches the travel mode.
    fn travel(&mut self) -> Result<Option<SPlayerPosition>, String> {
        let mut speed = self.velocity;
        if ![self.position.x, self.position.y, self.position.z]
            .into_iter()
            .all(|value| value.abs() < 32_000_000.0)
            || ![speed.x, speed.y, speed.z]
                .into_iter()
                .all(|value| value.abs() <= 32.0)
        {
            return Err("position or impulse exceeds the bot's collision search bounds".into());
        }
        if self.world.block(self.position.floor_to_i32()).is_none() {
            return Ok(None);
        }
        self.entities.tick();
        let before = self.bounds();
        let eye_height = if self.swimming {
            SWIMMING_SIZE.eye_height
        } else if self.crouching {
            CROUCHING_SIZE.eye_height
        } else {
            PLAYER_SIZE.eye_height
        };
        let contact = Contact::sample(
            &self.world,
            before,
            self.position + Vector3::new(0.0, f64::from(eye_height), 0.0),
        );
        let liquid = self.fluid_input(&mut speed, &contact);
        self.controls.update_sprint(
            self.horizontal_collision,
            contact.depth(Kind::Water) > 0.0 && !contact.eyes_in_water,
        );
        let bounds = self.bounds();
        let friction = if self.on_ground {
            self.below().to_block().slipperiness
        } else {
            1.0
        };
        let acceleration = if liquid.is_some() {
            self.controls
                .relative_input(self.yaw, self.crouching, fluids::SWIM_SPEED)
        } else {
            self.controls
                .acceleration(self.yaw, friction, self.on_ground, self.crouching)
        };
        speed.y += acceleration.y;
        if speed.horizontal_length_squared() < 9.0e-6 {
            speed.x = 0.0;
            speed.z = 0.0;
        }
        if speed.y.abs() < 0.003 {
            speed.y = 0.0;
        }
        self.jump(&mut speed, liquid);
        self.apply_swim_pitch(&mut speed);
        speed.x += acceleration.x;
        speed.z += acceleration.z;
        let delta = if self.controls.sneaking() {
            back_off_from_edge(
                &self.world,
                &self.entities,
                bounds,
                speed,
                self.on_ground,
                self.fall_distance,
            )
        } else {
            speed
        };
        let previous = self.position;
        let retained = self.move_body(bounds, speed, delta);
        self.velocity = if let Some((kind, depth)) = liquid {
            let after_drag = fluids::adjust(
                kind,
                depth,
                retained,
                GRAVITY,
                speed.y <= 0.0,
                self.controls.sprinting,
            );
            self.try_exit_fluid(bounds, previous, after_drag)
        } else {
            let drag = f64::from(friction * 0.91f32);
            Vector3::new(
                retained.x * drag,
                if self.controls.flying() {
                    speed.y * 0.6
                } else {
                    (retained.y - GRAVITY) * f64::from(AIR_DRAG)
                },
                retained.z * drag,
            )
        };
        let current = bounds.shift(self.position - previous);
        self.velocity += self.entities.push_at(self.position, current);
        Ok(Some(SPlayerPosition {
            position: self.position,
            collision: (u8::from(self.on_ground) * FLAG_ON_GROUND)
                | (u8::from(self.horizontal_collision) * FLAG_HORIZONTAL_COLLISION),
        }))
    }

    fn try_exit_fluid(
        &self,
        bounds: BoundingBox,
        previous: Vector3<f64>,
        mut velocity: Vector3<f64>,
    ) -> Vector3<f64> {
        if self.horizontal_collision {
            let out =
                velocity + Vector3::new(0.0, f64::from(0.6f32) - self.position.y + previous.y, 0.0);
            let target = bounds.shift(self.position - previous + out);
            if self.world.shapes(target).is_empty()
                && self.entities.solid_shapes(target).is_empty()
                && Contact::sample(&self.world, target, target.min)
                    .kind()
                    .is_none()
            {
                velocity.y = f64::from(0.3f32);
            }
        }
        velocity
    }

    fn move_body(
        &mut self,
        bounds: BoundingBox,
        speed: Vector3<f64>,
        delta: Vector3<f64>,
    ) -> Vector3<f64> {
        let previous = self.position;
        let moved = collide(&self.world, &self.entities, bounds, delta, self.on_ground);
        let distance = moved.length_squared();
        if distance > 1.0e-7 || delta.length_squared() - distance < 1.0e-7 {
            self.position += moved;
        }
        let x_collision = (delta.x - moved.x).abs() >= COLLISION_EPSILON;
        let z_collision = (delta.z - moved.z).abs() >= COLLISION_EPSILON;
        self.horizontal_collision = x_collision || z_collision;
        self.on_ground = delta.y < 0.0 && delta.y != moved.y;
        self.update_support(bounds.shift(self.position - previous), moved);
        if self.on_ground || self.controls.flying() {
            self.fall_distance = 0.0;
        } else if moved.y < 0.0 {
            self.fall_distance -= moved.y;
        }
        let speed_here = self
            .world
            .block(self.position.floor_to_i32())
            .unwrap_or(BlockStateId::AIR)
            .to_block()
            .velocity_multiplier;
        let block_speed = if self.controls.flying() {
            1.0
        } else if speed_here == 1.0 {
            self.below().to_block().velocity_multiplier
        } else {
            speed_here
        };
        Vector3::new(
            if x_collision {
                0.0
            } else {
                speed.x * f64::from(block_speed)
            },
            self.bounce_y(speed.y, moved.y),
            if z_collision {
                0.0
            } else {
                speed.z * f64::from(block_speed)
            },
        )
    }

    fn bounce_y(&self, speed: f64, moved: f64) -> f64 {
        if speed == moved {
            return speed;
        }
        if !self.on_ground || -speed <= GRAVITY || self.controls.shift_pressed() {
            return 0.0;
        }
        let support = self.on_block(EFFECT_BLOCK).to_block();
        let restitution = f64::from(support.bounce_restitution);
        if restitution <= 0.0 || support.id.has_tag(BlockTag::MINECRAFT_SUPPRESSES_BOUNCE) {
            return 0.0;
        }
        let fraction = moved / speed;
        let drag_until_collision = 1.0 + fraction * (f64::from(AIR_DRAG) - 1.0);
        (fraction * GRAVITY - speed) * drag_until_collision * restitution
    }
}

fn entity_count(bytes: &mut &[u8]) -> Result<usize, ReadingError> {
    let count = bytes.get_var_int()?.0 as usize;
    if count > bytes.len() {
        Err(ReadingError::Message("invalid entity list length".into()))
    } else {
        Ok(count)
    }
}

pub async fn control(
    player: &Mutex<Player>,
    writer: &Writer,
    verb: &str,
    args: &str,
) -> Result<(), String> {
    let mut writer = writer.lock().await;
    if verb == "input" {
        let packet = player.lock().await.controls.keys(args)?;
        send_framed_packet(&mut *writer, &packet).await
    } else {
        let packet = player.lock().await.controls.fly(args)?;
        send_framed_packet(&mut *writer, &packet).await
    }
}

#[expect(
    clippy::print_stdout,
    reason = "reports tick failure to the scenario runner"
)]
pub async fn realtime(
    player: Arc<Mutex<Player>>,
    writer: Writer,
    actions: Arc<Mutex<actions::State>>,
) {
    let mut clock = tokio::time::interval(Duration::from_millis(50));
    clock.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    clock.tick().await;
    let mut heartbeat = 0;
    loop {
        clock.tick().await;
        heartbeat = (heartbeat + 1) % 20;
        let has_carrot = actions.lock().await.steering_item();
        if let Err(error) = tick(&player, &writer, Mode::Realtime, false, has_carrot).await {
            println!("[bot] error: {error}");
            std::process::exit(2);
        }
        if heartbeat == 0 {
            let _ = tick(&player, &writer, Mode::Off, true, false).await;
        }
    }
}

pub async fn tick(
    player: &Mutex<Player>,
    writer: &Writer,
    mode: Mode,
    heartbeat: bool,
    has_carrot: bool,
) -> Result<(), String> {
    let mut writer = writer.lock().await;
    let (report, sprint, landed, look, ride) = {
        let mut player = player.lock().await;
        if player.mode != mode {
            return Ok(());
        }
        if player.vehicle.is_some() {
            let look = (mode != Mode::Off).then(|| SPlayerRotation {
                yaw: player.yaw,
                pitch: player.pitch,
                ground: player.on_ground,
                horizontal_collision: player.horizontal_collision,
            });
            let ride = look.as_ref().and_then(|_| player.steer(has_carrot));
            (None, None, None, look, ride)
        } else if player.vehicle_position_unknown {
            if mode == Mode::Manual {
                return Err("local physics needs a position update after dismounting".into());
            }
            return Ok(());
        } else if mode == Mode::Off {
            if !heartbeat {
                return Ok(());
            }
            (
                Some(SPlayerPosition {
                    position: player.legacy_heartbeat,
                    collision: 0,
                }),
                None,
                None,
                None,
                None,
            )
        } else {
            let was_sprinting = player.controls.sprinting;
            let report = player.travel()?;
            let sprint = (player.controls.sprinting != was_sprinting).then(|| SPlayerCommand {
                entity_id: VarInt(player.id),
                action: if player.controls.sprinting {
                    Action::StartSprinting
                } else {
                    Action::StopSprinting
                },
                jump_boost: VarInt(0),
            });
            let landed = if player.on_ground && player.controls.flying() {
                Some(player.controls.fly("off")?)
            } else {
                None
            };
            (report, sprint, landed, None, None)
        }
    };
    if let Some(sprint) = sprint {
        send_framed_packet(&mut *writer, &sprint).await?;
    }
    if let Some(landed) = landed {
        send_framed_packet(&mut *writer, &landed).await?;
    }
    if let Some(look) = look {
        if let Some((_, Some(paddles))) = &ride {
            send_framed_packet(&mut *writer, paddles).await?;
        }
        send_framed_packet(&mut *writer, &look).await?;
        if let Some((movement, _)) = ride {
            send_framed_packet(&mut *writer, &movement).await?;
        }
    } else if let Some(report) = report {
        send_framed_packet(&mut *writer, &report).await?;
    } else if mode == Mode::Manual {
        return Err("cannot tick physics before the bot receives its current chunk".into());
    }
    send_framed_packet(&mut *writer, &SClientTickEnd).await
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::Block;
    use pumpkin_protocol::ser::NetworkWriteExt as _;

    #[test]
    fn friction_uses_the_actual_support_block_at_an_edge() -> Result<(), String> {
        let mut player = Player {
            position: Vector3::new(1.05, 2.0, 0.5),
            world: World::test_column(&[(Vector3::new(0, 0, 0), Block::ICE.default_state.id)]),
            ..Player::default()
        };
        for _ in 0..10 {
            player.travel()?;
        }
        player.velocity.z = 0.4;
        player.travel()?;
        player.check("pos 1.05 1 0.9 within 0.000001")?;
        player.check("vel 0 -0.0784000015 0.35672 within 0.000001")?;
        Ok(())
    }

    #[test]
    fn slime_rebounds_with_remaining_tick_drag() -> Result<(), String> {
        let mut player = Player {
            position: Vector3::new(0.5, 2.0, 0.5),
            world: World::test_column(&[(
                Vector3::new(0, 0, 0),
                Block::SLIME_BLOCK.default_state.id,
            )]),
            ..Player::default()
        };
        for _ in 0..6 {
            player.travel()?;
        }
        player.check("pos 0.5 1 0.5 within 0.000001")?;
        player.check("vel 0 0.3337618684 0 within 0.000001")?;
        Ok(())
    }

    #[test]
    fn tracks_own_mount_and_ignores_other_passengers() -> Result<(), ReadingError> {
        let mut player = Player {
            id: 5,
            ..Player::default()
        };
        player.observe_motion(p::SET_PASSENGERS.0, &[9, 2, 2, 5])?;
        assert_eq!(player.vehicle, Some(9));
        assert!(!player.driving);
        player.observe_motion(p::SET_PASSENGERS.0, &[9, 2, 5, 2])?;
        assert!(player.driving);
        player.observe_motion(p::SET_PASSENGERS.0, &[10, 1, 2])?;
        assert_eq!(player.vehicle, Some(9));
        player.observe_motion(p::SET_PASSENGERS.0, &[9, 1, 2])?;
        assert_eq!(player.vehicle, None);
        Ok(())
    }

    #[test]
    fn owns_motion_and_adds_explosion_knockback() -> Result<(), Box<dyn std::error::Error>> {
        let mut player = Player {
            id: 2,
            ..Player::default()
        };
        let mut motion = vec![2];
        LpVector3d(Vector3::new(0.0, 0.0, 0.5)).write(&mut motion)?;
        player.observe_motion(p::SET_ENTITY_MOTION.0, &motion)?;
        player.check("vel 0 0 0.5 within 0.0001")?;
        player.observe_motion(p::SET_ENTITY_MOTION.0, &[3, 0])?;
        player.check("vel 0 0 0.5 within 0.0001")?;
        let mut explosion = vec![0; 32];
        explosion.write_bool(true)?;
        for component in [0.25, -0.125, -0.125] {
            explosion.write_f64_be(component)?;
        }
        player.observe_motion(p::EXPLODE.0, &explosion)?;
        player.check("vel 0.25 -0.125 0.375 within 0.0001")?;
        Ok(())
    }

    #[test]
    fn lands_and_steps_onto_a_slab() -> Result<(), String> {
        let mut player = Player {
            position: Vector3::new(0.5, 2.0, 0.5),
            world: World::test_column(&[
                (Vector3::new(0, 0, 0), Block::STONE.default_state.id),
                (Vector3::new(1, 0, 0), Block::STONE.default_state.id),
                (Vector3::new(1, 1, 0), Block::STONE_SLAB.default_state.id),
            ]),
            ..Player::default()
        };
        for _ in 0..10 {
            player.travel()?;
        }
        assert!(player.on_ground);
        player.check("pos 0.5 1 0.5 within 0.000001")?;
        player.velocity.x = 0.75;
        player.travel()?;
        player.check("pos 1.25 1.5 0.5 within 0.000001")?;
        player.check("vel 0.40950003 -0.0784000015 0 within 0.000001")?;
        Ok(())
    }
}
