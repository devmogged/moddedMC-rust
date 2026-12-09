//! Item-placed single-bogey vehicles share the normal train graph and save.
use std::sync::OnceLock;

use moddedmc_api::{
    abi,
    content::{CollisionBox, Content, World},
    entities::Entity,
    interaction::{ItemUse, ItemUsePhase, ItemUseResult, PreUseRay, UseOnBlock, UseResult},
    services::create_tracks::{Gauge, PortableTrain},
    stacks::ItemDisplay,
};

use super::{
    carriage::{Carriage, Train},
    curve_target, driving, graph, railway, runtime, station,
    targeting::{Selection, coords, directed_edge, front_from_yaw, locate, pos, sound, state_at},
    travelling_point::{TravellingPoint, select_edge},
};
use crate::{collider::Collider, contraption::StructureTransform, display_model::ModelDisplay};

pub(super) struct Definition {
    pub(super) item: String,
    models: [String; 3],
    motion_sound: OnceLock<String>,
    spacing: f64,
    radius: f64,
    pub(super) speed_scale: f64,
    pub(super) turn_scale: f64,
    hunger_multiplier: f32,
    gauge: Gauge,
}

static DEFINITION: OnceLock<Definition> = OnceLock::new();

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

impl Definition {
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
    let yaw = player.view()?.yaw;
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let axis = shape.axes().iter().max_by(|a, b| {
        let alignment = |axis: &super::math::Vec3| (-sin * axis.x + cos * axis.z).abs();
        alignment(a).total_cmp(&alignment(b))
    })?;
    let selection = Selection {
        dimension: world.dimension_id()?.to_owned(),
        target: coords(position),
        front: front_from_yaw(*axis, yaw),
        curve: None,
    };
    if place(world, content, player, definition, selection, Some(*axis)).is_none() {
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
    if place(context.world, content, player, definition, selection, None).is_some()
        && !context.creative
    {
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
    axis: Option<super::math::Vec3>,
) -> Option<()> {
    crate::with_world(world, |kinetics| {
        let network = railway::read(&world).ok()?;
        let (edge, offset) = if let Some(axis) = axis {
            locate(&network, &selection, axis)?
        } else {
            directed_edge(&network, world, content, &selection)?
        };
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
        let train = &data.trains[index];
        if wrench && ctx.may_build {
            if !runtime.has_driver(ctx.world, train.id) {
                reclaim(ctx, &mut data, index);
                runtime.refresh(ctx.world);
            }
        } else if runtime.board(ctx.world, train, ctx.player) {
            driving::message(ctx.player, "Drive with W/S and steer with A/D");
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

fn reclaim(ctx: &PreUseRay<'_>, data: &mut station::Stations, index: usize) {
    let Some(spec) = data.trains[index].portable_definition() else {
        return;
    };
    let Ok(stack) = fastnbt::to_bytes(&fastnbt::nbt!({"id": &spec.item, "count": 1i32})) else {
        return;
    };
    let train = data.trains.remove(index);
    if !station::write(ctx.world, data) {
        return;
    }
    let creative = driving::game_mode(ctx.player) == Some(1);
    let given = creative
        || moddedmc_api::interaction::require()
            .is_ok_and(|interaction| interaction.give(ctx.player, &stack));
    if !given {
        data.trains.insert(index, train);
        if !station::write(ctx.world, data) {
            moddedmc_api::warn("Could not restore portable train after item recovery failed");
        }
    }
}

#[derive(Default)]
pub(super) struct Displays {
    parts: [ModelDisplay; 4],
    audio: Option<(i32, i64, &'static str)>,
}

impl Displays {
    pub(super) fn show(
        &mut self,
        world: World<'_>,
        definition: &Definition,
        frame: StructureTransform,
        shift: [f32; 3],
        wheel_angle: f32,
    ) {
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
        for display in &mut self.parts {
            display.clear(world);
        }
    }
}
