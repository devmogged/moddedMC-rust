//! Item-placed single-bogey vehicles share the normal train graph and save.
use std::sync::OnceLock;

use moddedmc_api::{
    abi,
    content::{CollisionBox, Content, World},
    effects::SOUND_BLOCKS,
    entities::Entity,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult, PreUseRay, UseOnBlock, UseResult},
    player_transactions,
    services::create_tracks::{Gauge, PortableTrain},
    stacks::ItemDisplay,
};

use super::{
    carriage::{Carriage, Train},
    curve_target, driving, graph, railway, runtime, station,
    targeting::{Selection, coords, directed_edge, front_from_yaw, pos, sound, state_at},
    travelling_point::{TravellingPoint, select_edge},
};
use crate::{collider::Collider, contraption::StructureTransform, display_model::ModelDisplay};

pub(super) struct Definition {
    pub(super) item: String,
    models: [String; 3],
    motion_sound: OnceLock<String>,
    pump_models: OnceLock<[String; 4]>,
    spacing: f64,
    radius: f64,
    pub(super) speed_scale: f64,
    pub(super) turn_scale: f64,
    hunger_multiplier: f32,
    gauge: Gauge,
}

static DEFINITION: OnceLock<Definition> = OnceLock::new();
const PUMP_RIDER_OFFSET: f64 = 1.0;

pub(super) unsafe fn declare(train: &PortableTrain) -> bool {
    let read = |raw: abi::Str| {
        if raw.ptr.is_null() || !(3..=256).contains(&raw.len) {
            return None;
        }
        // SAFETY: the service caller lends each ID for the duration of registration.
        let id = unsafe { raw.str() };
        crate::display_link::valid_resource_id(id).then(|| id.to_owned())
    };
    let (Some(item), Some(deck), Some(axle), Some(lever)) = (
        read(train.item),
        read(train.deck_model),
        read(train.axle_model),
        read(train.lever_model),
    ) else {
        return false;
    };
    if !(0.5..=8.0).contains(&train.wheel_spacing)
        || !(0.125..=2.0).contains(&train.wheel_radius)
        || !(0.05..=1.0).contains(&train.speed_scale)
        || !(0.05..=1.0).contains(&train.turn_scale)
        || !(0.0..=1.0).contains(&train.hunger_multiplier)
    {
        return false;
    }
    DEFINITION
        .set(Definition {
            item,
            models: [deck, axle, lever],
            motion_sound: OnceLock::new(),
            pump_models: OnceLock::new(),
            spacing: train.wheel_spacing,
            radius: train.wheel_radius,
            speed_scale: train.speed_scale,
            turn_scale: train.turn_scale,
            hunger_multiplier: train.hunger_multiplier,
            gauge: train.gauge,
        })
        .is_ok()
}

pub(super) fn definition(id: &str) -> Option<&'static Definition> {
    DEFINITION.get().filter(|definition| definition.item == id)
}

pub(super) fn declare_sound(item: &str, sound: &str) -> bool {
    crate::display_link::valid_resource_id(sound)
        && definition(item)
            .is_some_and(|definition| definition.motion_sound.set(sound.to_owned()).is_ok())
}

pub(super) fn declare_pump(item: &str, models: [&str; 4]) -> bool {
    models
        .iter()
        .all(|model| crate::display_link::valid_resource_id(model))
        && definition(item).is_some_and(|definition| {
            definition
                .pump_models
                .set(models.map(str::to_owned))
                .is_ok()
        })
}

impl Definition {
    /// Signed distance along the carriage's forward axis. The released
    /// pump assembly has its seat at local +X, one block from the bogey.
    /// The shortened negative-Z grip maps to +X after the handle rotation.
    pub(super) fn rider_offset(&self) -> f64 {
        if self.pump_models.get().is_some() {
            PUMP_RIDER_OFFSET
        } else {
            -0.5
        }
    }

    pub(super) fn pathfinding_gauges(&self) -> u8 {
        1 << self.gauge as u8
    }

    pub(super) fn wheel_angle(&self, angle: f32, distance: f64) -> f32 {
        (f64::from(angle) + (distance / self.radius).to_degrees()).rem_euclid(360.0) as f32
    }

    pub(super) fn exhaust_driver(&self, player: Entity<'_>, speed: f64) {
        if let Ok(interaction) = moddedmc_api::interaction::require()
            && !player
                .player_selected_slot()
                .and_then(|slot| player.player_inventory_item(slot))
                .is_some_and(|item| item == "create:extendo_grip")
        {
            interaction.add_player_exhaustion(player, speed.abs() as f32 * self.hunger_multiplier);
        }
    }

    pub(super) fn can_use(&self, content: Content, edge: &graph::TrackEdge) -> bool {
        edge.from.dimension == edge.to.dimension
            && runtime::material_track(content, &edge.material)
                .is_some_and(|track| runtime::gauge(content, track) == self.gauge)
    }
}

pub(crate) fn use_on_block(context: &mut UseOnBlock<'_>, content: Content) -> Option<UseResult> {
    let definition = definition(context.item)?;
    let world = context.world;
    let player = context.player.filter(|player| player.may_build())?;
    let position = context.position;
    let (shape, _) = runtime::track_state(content, state_at(world, position)?)?;
    // HandcarItem.withGraphLocation rejects direct placement on a junction.
    // Explicit curve targets still resolve their own edge below.
    let [axis] = shape.axes() else {
        context.action_bar("Targeted track cannot be an intersection");
        if let Some(effects) = crate::EFFECTS.get() {
            effects.play_sound(
                world,
                coords(position).map(|axis| f64::from(axis) + 0.5),
                "create:deny",
                SOUND_BLOCKS,
                0.5,
                1.0,
            );
        }
        return Some(UseResult::Fail);
    };
    let yaw = player.view()?.yaw;
    let selection = Selection {
        dimension: world.dimension_id()?.to_owned(),
        target: coords(position),
        front: front_from_yaw(*axis, yaw),
        curve: None,
    };
    if place(world, content, player, definition, selection).is_none() {
        return Some(UseResult::Fail);
    }
    if !context.creative {
        context.stack.shrink(1);
    }
    Some(UseResult::Success)
}

pub(crate) fn use_item(context: &mut ItemUse<'_>, content: Content) -> Option<ItemUseResult> {
    let definition = definition(context.item)?;
    let player = context.player?;
    if context.phase != ItemUsePhase::Start || !context.main_hand {
        return None;
    }
    let selection = curve_target::pick(context.world, player, context.creative)?;
    if place(context.world, content, player, definition, selection).is_some() && !context.creative {
        context.stack.shrink(1);
    }
    Some(ItemUseResult::Handled)
}

fn place(
    world: World<'_>,
    content: Content,
    player: Entity<'_>,
    definition: &Definition,
    selection: Selection,
) -> Option<()> {
    crate::with_world(world, |kinetics| {
        let network = railway::read(&world).ok()?;
        let (edge, offset) = directed_edge(&network, world, content, &selection)?;
        if !definition.can_use(content, edge) {
            return None;
        }
        let graph = &network
            .graphs
            .iter()
            .find(|saved| saved.graph.edge(&edge.from, &edge.to).is_some())?
            .graph;
        let mut wheels = [
            TravellingPoint::new(edge, offset),
            TravellingPoint::new(edge, offset),
        ];
        for (wheel, distance) in wheels
            .iter_mut()
            .zip([definition.spacing / 2.0, -definition.spacing / 2.0])
        {
            let moved = wheel.travel(graph, distance, |edge, forward| {
                select_edge(graph, edge, forward, 0.0, None)
                    .filter(|edge| definition.can_use(content, edge))
            })?;
            if (moved - distance).abs() > 1.0e-5 {
                return None;
            }
        }
        let owner = moddedmc_api::mobs::require()
            .ok()?
            .uuid(player)?
            .map(u8::cast_signed);
        let sound_pos = pos(selection.target);
        let train = Train::portable(selection, &definition.item, owner, graph, wheels)?;
        let mut data = station::read(world)?;
        let center = train.carriages.first()?.center();
        let occupied = data
            .trains
            .iter()
            .filter(|other| other.station.dimension == train.station.dimension)
            .flat_map(|other| &other.carriages)
            .any(|carriage| {
                center
                    .into_iter()
                    .zip(carriage.center())
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    < definition.spacing.powi(2)
            });
        if occupied {
            return None;
        }
        data.append_train(train)?;
        if !station::write(world, &data) {
            return None;
        }
        kinetics.train_runtime.refresh(world);
        sound(world, sound_pos, "minecraft:block.lever.click", 1.0);
        Some(())
    })
}

pub(crate) fn pre_use_ray(ctx: &PreUseRay<'_>) -> bool {
    let Some(spec) = DEFINITION.get() else {
        return false;
    };
    let held = fastnbt::from_bytes::<fastnbt::Value>(ctx.stack_nbt).ok();
    let item = held.as_ref().and_then(crate::processing_recipes::item_id);
    let wrench = item == Some(crate::WRENCH);
    if !ctx.main_hand || item == Some(spec.item.as_str()) || (ctx.sneaking && !wrench) {
        return false;
    }
    crate::with_world(ctx.world, |kinetics| {
        let runtime = &mut kinetics.train_runtime;
        let Some((id, _)) = runtime
            .loaded_trains()
            .iter()
            .filter(|train| train.portable_definition().is_some())
            .filter_map(|train| {
                let carriage = train.carriages.first()?;
                Some((train.id, hit_carriage(carriage, ctx)?))
            })
            .min_by(|a, b| a.1.total_cmp(&b.1))
        else {
            return false;
        };
        let Some(mut data) = station::read(ctx.world) else {
            return false;
        };
        let Some(index) = data.trains.iter().position(|train| train.id == id) else {
            return false;
        };
        if wrench && ctx.may_build {
            if reclaim(ctx, &mut data, index).is_some() {
                runtime.recovered_portable(ctx.world, id);
            }
        } else if !wrench {
            runtime.operate_portable(ctx.world, &data.trains[index], ctx.player);
        }
        true
    })
}

fn hit_carriage(carriage: &Carriage, ctx: &PreUseRay<'_>) -> Option<f64> {
    let center = carriage.center();
    let (frame, _) = carriage.transform();
    let (sin, cos) = f64::from(frame.angle).to_radians().sin_cos();
    let local = |position: [f64; 3]| {
        let [x, y, z] = std::array::from_fn(|i| position[i] - center[i]);
        [x * cos - z * sin, y, x * sin + z * cos]
    };
    let shape = CollisionBox {
        min: [-1.25, -1.4, -0.8],
        max: [1.25, 0.8, 0.8],
    };
    Collider::from_shape(shape).clip(local(ctx.eye), local(ctx.end))
}

fn reclaim(ctx: &PreUseRay<'_>, data: &mut station::Stations, index: usize) -> Option<()> {
    let train = &data.trains[index];
    let spec = train.portable_definition()?;
    let center = train.carriages.first()?.center();
    let stack = fastnbt::to_bytes(&fastnbt::nbt!({"id": &spec.item, "count": 1i32})).ok()?;
    let (saved, key) = station::schedule_save()?;
    let before = saved.read(&ctx.world, key)?;
    data.trains.remove(index);
    let after = fastnbt::to_bytes(data).ok()?;
    let recovered = match driving::game_mode(ctx.player)? {
        1 => saved.commit(&ctx.world, key, &after) == Some(true),
        0 => {
            // Train ticks update this archive in memory. Persist the exact
            // preimage before exchanging the cart for one item in the host journal.
            let give = player_transactions::require_durable_overflow_give().ok()?;
            saved.commit(&ctx.world, key, &before) == Some(true)
                && give.give_archive(ctx.world, ctx.player, &stack, key, &before, &after)
        }
        _ => false,
    };
    recovered.then_some(())?;
    if let Some(effects) = crate::EFFECTS.get() {
        // The released WRENCH_REMOVE event combines these two vanilla sounds.
        let pitch = 0.5 + 0.5 * ctx.world.random_float().unwrap_or(0.5);
        for id in [
            "minecraft:entity.item.pickup",
            "minecraft:block.netherite_block.hit",
        ] {
            effects.play_sound(ctx.world, center, id, SOUND_BLOCKS, 1.0, pitch);
        }
    }
    Some(())
}

#[derive(Default)]
pub(super) struct Displays {
    parts: [ModelDisplay; 7],
    audio: Option<(i32, i64, &'static str)>,
    mount: Option<i32>,
}

impl Displays {
    pub(super) fn show(
        &mut self,
        world: World<'_>,
        definition: &Definition,
        frame: StructureTransform,
        shift: [f32; 3],
        wheel_angle: f32,
        mount: Option<i32>,
    ) {
        self.mount = mount;
        if let Some(models) = definition.pump_models.get() {
            let poses = pump_poses(wheel_angle);
            let ids = [
                &definition.models[0],
                &definition.models[1],
                &definition.models[1],
                &definition.models[2],
                &models[1],
                &models[2],
                &models[3],
            ];
            for (index, (shown, (model, pose))) in self
                .parts
                .iter_mut()
                .zip(ids.into_iter().zip(poses))
                .enumerate()
            {
                let pose = frame.item_display(pose, shift);
                if index == 3 {
                    shown.show_mounted_mesh(world, model, &models[0], mount, &pose);
                } else {
                    shown.show_interpolated(world, model, &pose, 1);
                }
            }
            return;
        }
        let half_spacing = definition.spacing / 2.0;
        let sine = wheel_angle.to_radians().sin();
        let parts = [
            (&definition.models[0], [0.5, -0.15, 0.5], 0.0),
            (
                &definition.models[1],
                [0.5 - half_spacing, -0.6, 0.5],
                wheel_angle,
            ),
            (
                &definition.models[1],
                [0.5 + half_spacing, -0.6, 0.5],
                wheel_angle,
            ),
            (&definition.models[2], [0.5, 0.6, 0.5], sine * 25.0),
        ];
        for (shown, (model, position, angle)) in self.parts.iter_mut().zip(parts) {
            let (sin, cos) = (angle.to_radians() * 0.5).sin_cos();
            let pose = ItemDisplay {
                position,
                rotation: [0.0, 0.0, sin, cos],
                scale: 1.0,
                context: 0,
                interpolation: 1,
            };
            shown.show(world, model, &frame.item_display(pose, shift));
        }
    }

    pub(super) fn mount_changed(&self, mount: Option<i32>) -> bool {
        self.mount != mount
    }

    pub(super) fn play_rumble(&mut self, world: World<'_>, definition: &'static Definition) {
        let (Some(sound), Some(deck), Some(time), Some(effects)) = (
            definition.motion_sound.get(),
            self.parts[0].entity_id(),
            world.game_time(),
            crate::EFFECTS.get(),
        ) else {
            return;
        };
        // Refresh before the host's finite loop expires on a long trip.
        const DURATION: u32 = 12_000;
        if self
            .audio
            .is_some_and(|(actor, until, _)| actor == deck && time < until)
        {
            return;
        }
        self.stop_rumble(world);
        if effects.start_entity_audio(
            world,
            deck,
            sound,
            moddedmc_api::effects::SOUND_NEUTRAL,
            0.7,
            1.0,
            DURATION,
            true,
        ) {
            self.audio = Some((deck, time.saturating_add(i64::from(DURATION) - 1), sound));
        }
    }

    pub(super) fn stop_rumble(&mut self, world: World<'_>) {
        if let Some((deck, _, sound)) = self.audio.take()
            && let Some(effects) = crate::EFFECTS.get()
        {
            effects.stop_entity_audio(world, deck, sound);
        }
    }

    pub(super) fn clear(&mut self, world: World<'_>) {
        self.stop_rumble(world);
        self.mount = None;
        for display in &mut self.parts {
            display.clear(world);
        }
    }
}

// The released pump linkage has two fixed pivots and a crank. All positions
// below use the source model's +Z travel axis and its bogey origin. The train
// frame uses +X travel and sits 1.5 blocks above the travelling points.
fn pump_poses(wheel_angle: f32) -> [ItemDisplay; 7] {
    let wheel = f64::from(wheel_angle).to_radians() * 2.0;
    let crank = -wheel / 2.0 - 22.5_f64.to_radians();
    let radius = 3.0 / 16.0 * std::f64::consts::SQRT_2;
    let coupling = [
        1.75 / 16.0,
        12.0 / 16.0 + radius * crank.cos(),
        -3.5 / 16.0 + radius * crank.sin(),
    ];
    let top = 39.0 / 16.0;
    let hinge = pump_hinge(coupling[2], coupling[1]);
    let coupling_angle = (hinge[1] - coupling[1]).atan2(hinge[0] - coupling[2]);
    let handle_angle = (hinge[1] - top).atan2(hinge[0]);

    let axis = |axis: usize, angle: f64| {
        let (sin, cos) = (angle * 0.5).sin_cos();
        let mut q = [0.0, 0.0, 0.0, cos as f32];
        q[axis] = sin as f32;
        q
    };
    let compose = crate::steam_engine::compose;
    let quarter = std::f64::consts::FRAC_PI_2;
    let base = axis(1, quarter);
    let spin = axis(0, wheel);
    let handle = compose(
        axis(2, std::f64::consts::PI),
        axis(0, handle_angle - 57.5_f64.to_radians()),
    );
    let large = compose(
        axis(0, -wheel / 2.0 + 22.5_f64.to_radians()),
        axis(2, quarter),
    );
    let small = compose(spin, axis(2, quarter));

    let pose = |origin: [f64; 3], rotation: [f32; 4], offset: [f64; 3]| {
        let offset = rotate_pump_vector(rotation, offset);
        let [x, y, z] = std::array::from_fn(|i| origin[i] + offset[i]);
        ItemDisplay {
            position: [0.5 + z, -1.0 + y, 0.5 - x],
            rotation: compose(base, rotation),
            scale: 1.0,
            context: 0,
            interpolation: 1,
        }
    };
    // Native item models are centered on (8,8,8); the source partials are
    // authored about (0,0,0). Mesh partials retain their raw OBJ origin.
    let centered = [0.5; 3];
    let mut poses = [
        pose([0.0, 5.0 / 16.0, 0.0], [0.0, 0.0, 0.0, 1.0], [0.0; 3]),
        pose([0.0, 12.0 / 16.0, -1.0], spin, [0.0, -12.0 / 16.0, 0.0]),
        pose([0.0, 12.0 / 16.0, 1.0], spin, [0.0, -12.0 / 16.0, 0.0]),
        pose([0.0, top, 0.0], handle, [0.0, -34.0 / 16.0, 0.0]),
        pose(coupling, axis(0, quarter - coupling_angle), centered),
        pose(
            [-0.5, 12.0 / 16.0, -3.5 / 16.0],
            large,
            [0.5, 0.5 - 7.0 / 16.0, 0.5],
        ),
        pose(
            [-0.5, 12.0 / 16.0, -1.0],
            small,
            [0.5, 0.5 - 7.0 / 16.0, 0.5],
        ),
    ];
    // Native item displays additionally rotate their baked model by 180°
    // about Y. Companion OBJ meshes are submitted before that vanilla step.
    for pose in &mut poses[4..] {
        pose.rotation = compose(pose.rotation, axis(1, std::f64::consts::PI));
    }
    poses
}

/// Intersection of the lower and upper link circles; choose the released
/// negative-X elbow in the frame whose Y axis points toward the upper pivot.
fn pump_hinge(z: f64, y: f64) -> [f64; 2] {
    let dz = -z;
    let dy = 39.0 / 16.0 - y;
    let distance = dz.hypot(dy);
    let lower = 18.0 / 16.0;
    let upper = 14.0 / 16.0;
    let along = (lower * lower + distance * distance - upper * upper) / (2.0 * distance);
    let across = (lower * lower - along * along).max(0.0).sqrt();
    [
        z + (along * dz - across * dy) / distance,
        y + (along * dy + across * dz) / distance,
    ]
}

fn rotate_pump_vector(q: [f32; 4], [x, y, z]: [f64; 3]) -> [f64; 3] {
    let [a, b, c, w] = q.map(f64::from);
    let [u, v, t] = [
        2.0 * (b * z - c * y),
        2.0 * (c * x - a * z),
        2.0 * (a * y - b * x),
    ];
    [
        x + w * u + b * t - c * v,
        y + w * v + c * u - a * t,
        z + w * t + a * v - b * u,
    ]
}

#[test]
fn pump_links_keep_released_lengths_through_the_crank_cycle() {
    for degree in 0..360 {
        let crank = -f64::from(degree).to_radians() - 22.5_f64.to_radians();
        let radius = 3.0 / 16.0 * std::f64::consts::SQRT_2;
        let z = -3.5 / 16.0 + radius * crank.sin();
        let y = 12.0 / 16.0 + radius * crank.cos();
        let hinge = pump_hinge(z, y);
        assert!(((hinge[0] - z).hypot(hinge[1] - y) - 18.0 / 16.0).abs() < 1e-9);
        assert!((hinge[0].hypot(hinge[1] - 39.0 / 16.0) - 14.0 / 16.0).abs() < 1e-9);
    }
}

#[test]
fn shortened_grip_stays_on_the_released_rider_side() {
    // Bounds of the shortened grip in the release's first-person OBJ.
    // Its negative model Z becomes positive carriage X after rotation.
    for degree in 0..360 {
        let handle = pump_poses(degree as f32)[3];
        for y in [2.03125, 2.21875] {
            for z in [-0.78125, -0.65625] {
                let vertex = rotate_pump_vector(handle.rotation, [0.0, y, z]);
                let x = handle.position[0] - 0.5 + vertex[0];
                assert!(x > 0.0 && x < PUMP_RIDER_OFFSET - 0.125);
            }
        }
    }
}
