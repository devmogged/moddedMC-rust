//! Small Ships 2.0.2 ground cannon and its one-slot inventory.

use crate::{API, Interfaces, KIND, SHIP_ACTION_LOCK, ammo::Ammo, audio, cargo, supplies};
use moddedmc_api::{
    abi::{
        BlockDisplay, CollisionBox, ENTITY_ALIVE, ENTITY_PUSH_IGNORED, ENTITY_PUSHABLE,
        EntityChange, MENU_ROUTE_PLAYER_FALLBACK, MountedView, PLAYER_INPUT_BACKWARD,
        PLAYER_INPUT_FORWARD, PLAYER_INPUT_LEFT, PLAYER_INPUT_RIGHT, PLAYER_INPUT_SNEAK, SET_YAW,
        SOUND_NEUTRAL,
    },
    content::World,
    entities::Entity,
    interaction::{UseMob, UseOnBlock, UseResult},
    inventory_menu::{Access, ManagedChange, Validity},
    native_entity::{
        DamageEvent, DataEdit, Event, PayloadEdit, Phase, SeatPolicy, Spawn, seat_rider,
    },
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const ITEM: &str = "smallships:cannon";
pub(crate) const INVENTORY: &str = "smallships:ground_inventory";
const POWDER: &str = "smallships:fine_grain_powder";
const DRIVER_SEAT: [f64; 3] = [0., 0., -1.];
const TRUNNION: f64 = 0.53625;
const PIVOT_FORWARD: f64 = 0.195;
const MUZZLE: f64 = 1.0775;
// The release multiplies the ordinary 2.6 shot speed by three for living riders.
const RIDER_SHOT_SPEED: f64 = (2.6_f32 * 3.) as f64;

#[derive(Clone, Copy, Deserialize, Serialize)]
struct Round {
    owner: [u8; 16],
    due: i64,
    projectile: Projectile,
}

#[derive(Clone, Copy, Deserialize, Serialize)]
enum Projectile {
    Ammo { kind: u8, fine_grain: bool },
    Rider { uuid: [u8; 16] },
}

impl Projectile {
    fn valid(self) -> bool {
        match self {
            Self::Ammo { kind, .. } => Ammo::from_code(kind).is_some(),
            Self::Rider { uuid } => uuid != [0; 16],
        }
    }
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Cannon {
    ground_cannon: u8,
    health: f32,
    yaw: f32,
    pitch: f32,
    dye: Option<u8>,
    next_fire: i64,
    charge: Option<Round>,
    #[serde(default)]
    creative_discard: bool,
}

impl Cannon {
    fn new(yaw: f32) -> Self {
        Self {
            ground_cannon: 1,
            health: 100.,
            yaw,
            pitch: 0.,
            dye: None,
            next_fire: 0,
            charge: None,
            creative_discard: false,
        }
    }

    fn read(bytes: &[u8]) -> Option<Self> {
        let value: Self = serde_json::from_slice(bytes).ok()?;
        (value.ground_cannon == 1
            && (0. ..=100.).contains(&value.health)
            && value.yaw.is_finite()
            && (-30. ..=10.).contains(&value.pitch)
            && value.next_fire >= 0
            && value
                .dye
                .is_none_or(|dye| usize::from(dye) < crate::ship::SAIL_COLORS.len())
            && value.charge.is_none_or(|charge| {
                charge.due >= value.next_fire
                    && charge.owner != [0; 16]
                    && charge.projectile.valid()
            }))
        .then_some(value)
    }

    fn active(&self) -> bool {
        self.health > 0. && !self.creative_discard
    }
}

#[derive(Default)]
struct Live {
    uuid: [u8; 16],
    aim_until: i64,
    pointer_aim: bool,
    driver: Option<i32>,
    carriage_yaw: f32,
    recentering: bool,
    last_aim_press: Option<std::time::Instant>,
    seat_pitch: f32,
    display: Option<i32>,
    shown: Option<(u32, BlockDisplay)>,
    suppress_drop: bool,
    vertical_speed: f64,
}

static GROUND: LazyLock<Mutex<HashMap<i32, Live>>> = LazyLock::new(Mutex::default);

fn uuid(id: i32) -> Option<[u8; 16]> {
    GROUND.lock().unwrap().get(&id).map(|live| live.uuid)
}

pub fn known(id: i32) -> bool {
    uuid(id).is_some()
}

pub fn place(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if place_cannon(ctx).is_some() {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

fn place_cannon(ctx: &mut UseOnBlock<'_>) -> Option<()> {
    let api = API.get()?;
    let player = ctx.player?;
    if ctx.face != 1 || !player.may_build() || ctx.stack.count() == 0 {
        return None;
    }
    let view = player.view()?;
    if !view.yaw.is_finite() {
        return None;
    }
    let mut state = [0];
    if !ctx.world.read(&[ctx.position], &mut state) {
        return None;
    }
    let block = api.content.describe_state(state[0])?;
    let id = block.split('[').next()?;
    let rail = api.tags.contains("block", "minecraft:rails", id);
    let elevation = if rail {
        0.0625
            + if block.contains("shape=ascending_") {
                0.5
            } else {
                0.
            }
    } else if ctx.world.block_solid(ctx.position)? {
        1.
    } else {
        return None;
    };
    let position = [
        f64::from(ctx.position.x) + 0.5,
        f64::from(ctx.position.y) + elevation,
        f64::from(ctx.position.z) + 0.5,
    ];
    // CannonItem checks the clicked top face and supports both solid blocks and rails.
    let data = serde_json::to_vec(&Cannon::new(view.yaw)).ok()?;
    if !api.actors.spawn(
        &ctx.world,
        *KIND.get()?,
        &Spawn {
            uuid: rand::random::<u128>().to_be_bytes(),
            position,
            width: 1.,
            height: 1.,
            physics: true,
            data: &data,
        },
    ) {
        return None;
    }
    if !ctx.creative {
        ctx.stack.shrink(1);
    }
    api.effects.emit_game_event(
        ctx.world,
        "minecraft:entity_place",
        position,
        Some(player.id()),
    );
    Some(())
}

pub fn loaded(api: &Interfaces, event: &Event<'_>) -> Option<bool> {
    let state = Cannon::read(&event.actor.data()?)?;
    let actor = event.actor;
    if !configure_seats(actor, state.pitch) {
        return Some(false);
    }
    GROUND.lock().unwrap().insert(
        actor.entity.id(),
        Live {
            uuid: actor.uuid,
            seat_pitch: state.pitch,
            carriage_yaw: state.yaw,
            ..Live::default()
        },
    );
    actor.entity.set_custom_name(r#""Ground Cannon""#);
    set_yaw(actor.entity, state.yaw);
    draw(api, event.world, actor.entity, &state);
    Some(true)
}

pub fn event(api: &Interfaces, event: Event<'_>) -> bool {
    let actor = event.actor;
    if matches!(event.phase, Phase::Unloaded | Phase::Removed) {
        let live = GROUND.lock().unwrap().remove(&actor.entity.id());
        if let Some(live) = live {
            if let Some(display) = live.display {
                api.displays.remove(event.world, display);
            }
            if event.phase == Phase::Removed
                && !live.suppress_drop
                && api
                    .mobs
                    .boolean_gamerule(event.world, "minecraft:entity_drops")
                    == Some(true)
                && let (Some(slot), Some(view)) =
                    (actor.entity.data(INVENTORY), actor.entity.view())
            {
                api.stacks
                    .spawn(event.world, view.position, [0., 0.1, 0.], &slot);
            }
        }
        return true;
    }
    if event.phase == Phase::Used {
        if !actor
            .data()
            .as_deref()
            .and_then(Cannon::read)
            .is_some_and(|cannon| cannon.active())
        {
            return false;
        }
        let Some(player) = event.player else {
            return false;
        };
        return player
            .with_entity_context(|world, rider| {
                if api
                    .mobs
                    .player_input(rider)
                    .is_some_and(|input| input & PLAYER_INPUT_SNEAK != 0)
                {
                    return cargo::open_ground(&player, world, actor.entity, actor.uuid);
                }
                if rider.vehicle().is_some() || api.mobs.game_mode(rider) == Some(3) {
                    return false;
                }
                let seat = usize::from(passenger(api, actor.entity, 0).is_some());
                if seat == 1
                    && actor
                        .data()
                        .as_deref()
                        .and_then(Cannon::read)
                        .is_none_or(|state| state.charge.is_some())
                {
                    return false;
                }
                actor.mount_seat(rider, seat, false)
            })
            .unwrap_or(false);
    }
    if event.phase == Phase::Tick {
        let _guard = SHIP_ACTION_LOCK.lock().unwrap();
        if let Some(mut cannon) = actor.data().and_then(|bytes| Cannon::read(&bytes)) {
            if !cannon.active() {
                return remove(api, event.world, actor.entity, &cannon);
            }
            let previous_pitch = GROUND
                .lock()
                .unwrap()
                .get(&actor.entity.id())
                .map(|live| live.seat_pitch);
            if previous_pitch != Some(cannon.pitch)
                && configure_seats(actor, cannon.pitch)
                && let Some(live) = GROUND.lock().unwrap().get_mut(&actor.entity.id())
            {
                live.seat_pitch = cannon.pitch;
            }
            if cannon.charge.is_none() && passenger(api, actor.entity, 1).is_none() {
                auto_load_rider(api, event.world, actor);
            }
            if event.world.game_time().is_some_and(|time| time % 4 == 0)
                && let Some(driver) = passenger(api, actor.entity, 0)
            {
                api.entities.with_entity(event.world, driver, |rider| {
                    if rider.as_player().is_some() && rider.vehicle() == Some(actor.entity.id()) {
                        api.effects
                            .offer_mounted_use(rider, crate::cannon_controls::AIM);
                    }
                });
            }
            let grounded = fall(actor.entity);
            drive(api, event.world, actor.entity, &mut cannon, grounded);
            let _ = discharge(api, event.world, actor.entity, &mut cannon);
            draw(api, event.world, actor.entity, &cannon);
        }
    }
    true
}

pub fn use_actor(ctx: &mut UseMob<'_>) -> UseResult {
    let (Some(api), Some(entity), true) = (API.get(), ctx.mob, ctx.main_hand) else {
        return UseResult::Pass;
    };
    if !known(entity.id()) || ctx.stack.count() == 0 {
        return UseResult::Pass;
    }
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let Some(before) = api.actors.data(entity) else {
        return UseResult::Fail;
    };
    let Some(mut state) = Cannon::read(&before) else {
        return UseResult::Fail;
    };
    if !state.active() {
        return UseResult::Fail;
    }
    let Some(hand) = ctx.stack.read() else {
        return UseResult::Fail;
    };
    let Ok(mut stack) = fastnbt::from_bytes::<supplies::Stack>(&hand) else {
        return UseResult::Fail;
    };
    let Some(item) = supplies::id(&stack) else {
        return UseResult::Pass;
    };
    if item == "minecraft:flint_and_steel" {
        if state.dye.take().is_some()
            && !serde_json::to_vec(&state).is_ok_and(|after| api.actors.set_data(entity, &after))
        {
            return UseResult::Fail;
        }
        return UseResult::Consume;
    }
    let Some(dye) = item
        .strip_prefix("minecraft:")
        .and_then(|id| id.strip_suffix("_dye"))
        .and_then(|color| crate::ship::SAIL_COLORS.iter().position(|id| *id == color))
        .map(|dye| dye as u8)
    else {
        return UseResult::Pass;
    };
    if state.dye == Some(dye) {
        return UseResult::Consume;
    }
    state.dye = Some(dye);
    if supplies::take(&mut stack, 1).is_none() {
        return UseResult::Fail;
    }
    let new_hand = if stack.is_empty() {
        Vec::new()
    } else {
        let Ok(bytes) = fastnbt::to_bytes(&stack) else {
            return UseResult::Fail;
        };
        bytes
    };
    if serde_json::to_vec(&state)
        .is_ok_and(|after| crate::compare_actor_hand(ctx, &hand, &new_hand, &before, &after))
    {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub fn hit(api: &Interfaces, event: DamageEvent<'_>) -> bool {
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    let actor = event.actor;
    if !event.amount.is_finite()
        || event.amount <= 0.
        || event
            .cause
            .or(event.source)
            .is_some_and(|source| source.vehicle() == Some(actor.id()))
    {
        return false;
    }
    let Some(mut cannon) = api.actors.data(actor).as_deref().and_then(Cannon::read) else {
        return false;
    };
    if !cannon.active() {
        return false;
    }
    let creative_discard = event.cause.or(event.source).is_some_and(|source| {
        api.mobs.game_mode(source) == Some(1)
            && api
                .mobs
                .player_input(source)
                .is_some_and(|input| input & PLAYER_INPUT_SNEAK != 0)
    });
    cannon.health = (cannon.health - event.amount).max(0.);
    // The release kills a lethal hit before handling a creative discard.
    cannon.creative_discard = creative_discard && cannon.health > 0.;
    if !serde_json::to_vec(&cannon).is_ok_and(|bytes| api.actors.set_data(actor, &bytes)) {
        return false;
    }
    if let Some(view) = actor.view() {
        api.effects.emit_game_event(
            event.world,
            "minecraft:entity_damage",
            view.position,
            event.cause.or(event.source).map(Entity::id),
        );
    }
    if !cannon.active() {
        remove(api, event.world, actor, &cannon);
    }
    true
}

fn remove(api: &Interfaces, world: World<'_>, actor: Entity<'_>, cannon: &Cannon) -> bool {
    let Some(payload) = api.actors.data(actor) else {
        return false;
    };
    for id in api.mobs.passengers(actor) {
        let released = api.entities.with_entity(world, id, |rider| {
            if rider.as_player().is_some() {
                rider.stop_riding()
            } else {
                api.actors.dismount_persistent(world, actor, id, &payload)
            }
        });
        if released != Some(true) {
            return false;
        }
    }
    if let Some(live) = GROUND.lock().unwrap().get_mut(&actor.id()) {
        live.suppress_drop = true;
    }
    let removed =
        crate::dockyard::discard_ground_cannon(world, actor, &payload, !cannon.creative_discard)
            .unwrap_or(false);
    if !removed && let Some(live) = GROUND.lock().unwrap().get_mut(&actor.id()) {
        live.suppress_drop = false;
    }
    removed
}

fn set_yaw(actor: Entity<'_>, yaw: f32) {
    actor.change(&EntityChange {
        mask: SET_YAW,
        yaw,
        ..Default::default()
    });
}

fn configure_seats(actor: moddedmc_api::native_entity::Actor<'_>, pitch: f32) -> bool {
    let (up, flat) = f64::from(-pitch).to_radians().sin_cos();
    let muzzle = [0., TRUNNION + up * MUZZLE, PIVOT_FORWARD + flat * MUZZLE];
    let dismounts = [DRIVER_SEAT, [1., 0., 0.]];
    actor.configure_seats(&[DRIVER_SEAT, muzzle], &dismounts)
        && actor.set_seat_dismounts(&dismounts)
        && actor.set_seat_policies(&[
            SeatPolicy {
                allowed: seat_rider::PLAYER | seat_rider::LIVING,
                rotate: 0,
                floor_search: true,
                yaw_limit: 180.,
            },
            SeatPolicy {
                allowed: seat_rider::ALL,
                rotate: 0,
                floor_search: false,
                yaw_limit: 180.,
            },
        ])
}

fn passenger(api: &Interfaces, actor: Entity<'_>, seat: usize) -> Option<i32> {
    api.mobs
        .passengers(actor)
        .into_iter()
        .find(|&id| api.actors.passenger_seat(actor, id) == Some(seat))
}

fn auto_load_rider(
    api: &Interfaces,
    world: World<'_>,
    actor: moddedmc_api::native_entity::Actor<'_>,
) {
    let Some(body) = actor.entity.body() else {
        return;
    };
    let min = [body.min[0] - 0.2, body.min[1], body.min[2] - 0.2];
    let max = [body.max[0] + 0.2, body.max[1], body.max[2] + 0.2];
    for id in
        api.entities
            .entities_matching(world, min, max, actor.entity.id(), ENTITY_PUSH_IGNORED)
    {
        if api.entities.with_entity(world, id, |entity| {
            entity.vehicle().is_none()
                && entity.flags() & ENTITY_ALIVE != 0
                && entity.flags() & ENTITY_PUSHABLE != 0
                && entity.as_player().is_none()
                && !matches!(entity.type_id(), "minecraft:iron_golem" | "iron_golem")
                && !entity.type_id().ends_with("minecart")
                && !api.mobs.passengers(entity).contains(&actor.entity.id())
                && api.effects.teams_allow_collision(actor.entity, entity) != Some(false)
                && actor.mount_seat(entity, 1, false)
        }) == Some(true)
        {
            break;
        }
    }
}

// GroundCannonEntity.java:90-94,386-397.
fn recenter(yaw: &mut f32, pitch: &mut f32, forward: f32) -> bool {
    let difference = (forward - *yaw + 180.).rem_euclid(360.) - 180.;
    *yaw = (*yaw + difference.clamp(-6., 6.) + 180.).rem_euclid(360.) - 180.;
    *pitch -= pitch.clamp(-1.5, 1.5);
    if difference.abs() <= 6.5 {
        *yaw = forward;
        return true;
    }
    false
}

// GroundCannonEntity.java:241-244, 282-287. The native interaction carrier
// itself has no gravity tick, so resolve the released minecart fall here.
fn fall(actor: Entity<'_>) -> bool {
    let Some(before) = actor.view() else {
        return false;
    };
    let speed = {
        let mut ground = GROUND.lock().unwrap();
        let Some(live) = ground.get_mut(&actor.id()) else {
            return false;
        };
        live.vertical_speed -= 0.04;
        live.vertical_speed
    };
    actor.move_by([0., speed, 0.]);
    let Some(after) = actor.view() else {
        return false;
    };
    let grounded = after.position[1] - before.position[1] > speed + 1e-7;
    if grounded && let Some(live) = GROUND.lock().unwrap().get_mut(&actor.id()) {
        live.vertical_speed = 0.;
    }
    grounded
}

fn roll(api: &Interfaces, world: World<'_>, actor: Entity<'_>, delta: [f64; 3], grounded: bool) {
    if grounded
        && !actor.can_move_by(delta)
        && let Some(body) = actor.body()
    {
        let bounds = CollisionBox {
            min: body.min,
            max: body.max,
        };
        let envelope = CollisionBox {
            min: std::array::from_fn(|i| bounds.min[i] + delta[i].min(0.)),
            max: [
                bounds.max[0] + delta[0].max(0.),
                bounds.max[1] + 1.,
                bounds.max[2] + delta[2].max(0.),
            ],
        };
        if let Some(shapes) = api.movement_shapes.blocks(world, actor, envelope, &[]) {
            let rise = shapes.into_iter().fold(1., |rise, blocker| {
                crate::placement::clamp_against(bounds, blocker, 1, rise)
            });
            let raised = [delta[0], rise, delta[2]];
            // Both endpoints must be collision-free, including native entity
            // and border checks. Native movement resolves the actual sweeps.
            if rise > 1e-7 && actor.can_move_by([0., rise, 0.]) && actor.can_move_by(raised) {
                actor.move_by([0., rise, 0.]);
                actor.move_by(delta);
                actor.move_by([0., -rise, 0.]);
                return;
            }
        }
    }
    actor.move_by(delta);
}

fn drive(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    cannon: &mut Cannon,
    grounded: bool,
) {
    let driver = passenger(api, actor, 0);
    let (aim_until, recenter_target) = {
        let mut ground = GROUND.lock().unwrap();
        let Some(live) = ground.get_mut(&actor.id()) else {
            return;
        };
        if live.driver != driver {
            live.driver = driver;
            live.carriage_yaw = cannon.yaw;
            live.recentering = false;
            live.last_aim_press = None;
            live.aim_until = 0;
            live.pointer_aim = false;
        }
        (
            live.aim_until,
            live.recentering.then_some(live.carriage_yaw),
        )
    };
    let Some(driver) = driver else { return };
    if let Some(target) = recenter_target {
        let done = recenter(&mut cannon.yaw, &mut cannon.pitch, target);
        if serde_json::to_vec(cannon).is_ok_and(|bytes| api.actors.set_data(actor, &bytes)) {
            set_yaw(actor, cannon.yaw);
            if done && let Some(live) = GROUND.lock().unwrap().get_mut(&actor.id()) {
                live.recentering = false;
            }
        }
        return;
    }
    if world.game_time().is_none_or(|now| now < aim_until) {
        return;
    }
    let input = api
        .entities
        .with_entity(world, driver, |rider| {
            (rider.vehicle() == Some(actor.id()))
                .then(|| api.controls.input(actor, rider))
                .flatten()
        })
        .flatten()
        .unwrap_or(0);
    let axis = |positive, negative| {
        f32::from(u8::from(input & positive != 0)) - f32::from(u8::from(input & negative != 0))
    };
    let turning = axis(PLAYER_INPUT_RIGHT, PLAYER_INPUT_LEFT);
    if turning != 0. {
        cannon.yaw = (cannon.yaw + turning - 180.).rem_euclid(360.) - 180.;
        if serde_json::to_vec(cannon).is_ok_and(|bytes| api.actors.set_data(actor, &bytes)) {
            set_yaw(actor, cannon.yaw);
            if let Some(live) = GROUND.lock().unwrap().get_mut(&actor.id()) {
                live.carriage_yaw = cannon.yaw;
            }
        }
    }
    let movement = f64::from(axis(PLAYER_INPUT_FORWARD, PLAYER_INPUT_BACKWARD)) * 0.0225;
    if movement != 0. {
        let (sin, cos) = f64::from(cannon.yaw).to_radians().sin_cos();
        roll(
            api,
            world,
            actor,
            [-sin * movement, 0., cos * movement],
            grounded,
        );
    }
}

pub(crate) fn enter_barrel(api: &Interfaces, world: World<'_>, rider: Entity<'_>) {
    let Some(id) = rider.vehicle() else { return };
    let Some(uuid) = uuid(id) else { return };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    api.entities.with_entity(world, id, |actor| {
        if api.mobs.uuid(actor) == Some(uuid)
            && actor.seat_occupant(0) == Some(rider.id())
            && actor.seat_occupant(1).is_none()
            && api
                .actors
                .data(actor)
                .as_deref()
                .and_then(Cannon::read)
                .is_some_and(|cannon| cannon.active() && cannon.charge.is_none())
        {
            api.actors.switch_seat(actor, rider.id(), 1);
        }
    });
}

pub fn release(api: &Interfaces, world: World<'_>, player: Entity<'_>) {
    let Some(id) = player.vehicle().filter(|id| known(*id)) else {
        return;
    };
    if api.entities.with_entity(world, id, |actor| {
        api.actors.passenger_seat(actor, player.id())
    }) != Some(Some(0))
    {
        return;
    }
    if let Some(live) = GROUND.lock().unwrap().get_mut(&id) {
        live.aim_until = 0;
        live.pointer_aim = false;
    }
    crate::ammo::clear_choices(player, id);
}

pub fn action(
    api: &Interfaces,
    world: World<'_>,
    player: Entity<'_>,
    aim: bool,
    held: bool,
    pointer: Option<crate::cannon_controls::Pointer>,
) -> bool {
    let Some(id) = player.vehicle() else {
        return false;
    };
    let Some(uuid) = uuid(id) else { return false };
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    api.entities.with_entity(world, id, |actor| {
        if api.mobs.uuid(actor) != Some(uuid)
            || api.actors.passenger_seat(actor, player.id()) != Some(0)
        {
            return None;
        }
        let before = api.actors.data(actor)?;
        let mut cannon = Cannon::read(&before)?;
        let now = world.game_time()?;
        if !cannon.active() {
            return None;
        }
        if aim {
            let (pointer_aim, recentering) = {
                let mut ground = GROUND.lock().unwrap();
                let live = ground.get_mut(&id)?;
                if live.driver != Some(player.id()) {
                    live.driver = Some(player.id());
                    live.carriage_yaw = cannon.yaw;
                    live.last_aim_press = None;
                    live.recentering = false;
                    live.aim_until = 0;
                    live.pointer_aim = false;
                }
                if pointer.is_none() && !held {
                    let pressed = std::time::Instant::now();
                    if live.last_aim_press.is_some_and(|last| {
                        pressed.duration_since(last) <= std::time::Duration::from_millis(400)
                    }) {
                        live.recentering = true;
                        live.last_aim_press = None;
                    } else if !live.recentering {
                        live.last_aim_press = Some(pressed);
                    }
                }
                if pointer.is_some() && now > live.aim_until {
                    return None;
                }
                if !held || now > live.aim_until {
                    live.pointer_aim = false;
                }
                if pointer.is_some() {
                    live.pointer_aim = true;
                }
                if pointer.is_none() {
                    live.aim_until = now.saturating_add(11);
                }
                (live.pointer_aim, live.recentering)
            };
            if let Some(pointer) = pointer.filter(|_| !recentering) {
                cannon.yaw =
                    (cannon.yaw + pointer.motion[0] * 0.0525 + 180.).rem_euclid(360.) - 180.;
                cannon.pitch = (cannon.pitch + pointer.motion[1] * 0.0525).clamp(-30., 10.);
                if pointer.wheel != 0 {
                    let own = (0..36)
                        .filter_map(|index| supplies::Slot::read(player, index))
                        .filter_map(|slot| Ammo::from_item(supplies::id(&slot.stack)?));
                    if let Some(selected) = crate::ammo::cycle_ammo(player, own, pointer.wheel) {
                        api.mobs
                            .message(player, crate::ammo::preference_message(selected), true);
                    }
                }
            } else if held && !pointer_aim && !recentering {
                let view = player.view()?;
                cannon.yaw = view.yaw;
                cannon.pitch = view.pitch.clamp(-30., 10.);
            }
            if !recentering && (pointer.is_some() || held && !pointer_aim) {
                if !cannon.yaw.is_finite() || !cannon.pitch.is_finite() {
                    return None;
                }
                let after = serde_json::to_vec(&cannon).ok()?;
                if !api.actors.set_data(actor, &after) {
                    return None;
                }
                set_yaw(actor, cannon.yaw);
            }
            if pointer.is_none() || pointer.is_some_and(|pointer| pointer.wheel != 0) {
                let view = actor.view()?;
                let (position, direction) = muzzle(view.position, cannon.yaw, cannon.pitch);
                let slots: Vec<_> = (0..36)
                    .filter_map(|slot| supplies::Slot::read(player, slot))
                    .collect();
                let selected = player.player_selected_slot()?;
                let preferred = find_ammo(&slots, selected, crate::ammo::preference(player))
                    .map_or(Ammo::Ball, |(ammo, _)| ammo);
                crate::ammo::publish_choices(
                    player,
                    id,
                    preferred,
                    crate::ammo::stock_totals(slots.iter().filter_map(|slot| {
                        crate::ammo::AmmoStock::from_stack(&slot.stack).flatten()
                    })),
                );
                let (ammo, powder) = if passenger(api, actor, 1).is_some() {
                    (Ammo::Ball, false)
                } else {
                    (
                        preferred,
                        api.mobs.game_mode(player) != Some(1) && find_powder(&slots).is_some(),
                    )
                };
                crate::trajectory::show(
                    world,
                    player.id(),
                    10,
                    position,
                    direction,
                    ammo,
                    powder,
                    6,
                );
            }
            api.effects.mounted_view(
                player,
                crate::cannon_controls::AIM,
                MountedView {
                    offset: [0., (TRUNNION + 0.219375) as f32, PIVOT_FORWARD as f32],
                    yaw: 0.,
                    pitch: cannon.pitch,
                    forward: 0.,
                },
            );
        } else {
            ignite(api, world, actor, uuid, player, &before, cannon, now)?;
        }
        Some(())
    });
    true
}

#[allow(clippy::too_many_arguments)]
fn ignite(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    uuid: [u8; 16],
    player: Entity<'_>,
    before: &[u8],
    mut cannon: Cannon,
    now: i64,
) -> Option<()> {
    if cannon.charge.is_some() || now < cannon.next_fire {
        return None;
    }
    if let Some(barrel) = passenger(api, actor, 1) {
        let barrel_uuid = api
            .entities
            .with_entity(world, barrel, |rider| api.mobs.uuid(rider))??;
        cannon.charge = Some(Round {
            owner: api.mobs.uuid(player)?,
            due: now.checked_add(rand::random_range(10..20))?,
            projectile: Projectile::Rider { uuid: barrel_uuid },
        });
        let after = serde_json::to_vec(&cannon).ok()?;
        return api
            .transactions
            .compare(
                world,
                actor,
                uuid,
                None,
                &[],
                Some(PayloadEdit {
                    expected: before,
                    replacement: &after,
                }),
                &[],
            )
            .then(|| {
                if let Some(view) = actor.view() {
                    api.effects.play_sound(
                        world,
                        view.position,
                        "minecraft:item.flintandsteel.use",
                        SOUND_NEUTRAL,
                        1.,
                        1.,
                    );
                }
            });
    }
    let slots: Vec<_> = (0..36)
        .filter_map(|slot| supplies::Slot::read(player, slot))
        .collect();
    let selected = player.player_selected_slot()?;
    let (ammo, shooter) = find_ammo(&slots, selected, crate::ammo::preference(player))?;
    let creative = api.mobs.game_mode(player)? == 1;
    let powder = if creative { None } else { find_powder(&slots) };
    let mut debits = Vec::new();
    if !creative {
        debits.push(shooter.clone().debit(1)?);
        if let Some(powder) = powder {
            debits.push(powder.clone().debit(1)?);
        }
    }
    cannon.charge = Some(Round {
        owner: api.mobs.uuid(player)?,
        due: now.checked_add(rand::random_range(10..20))?,
        projectile: Projectile::Ammo {
            kind: ammo.code(),
            fine_grain: powder.is_some(),
        },
    });
    let after = serde_json::to_vec(&cannon).ok()?;
    let slots: Vec<_> = debits.iter().map(supplies::Debit::edit).collect();
    if !api.transactions.compare(
        world,
        actor,
        uuid,
        (!slots.is_empty()).then_some(player),
        &slots,
        Some(PayloadEdit {
            expected: before,
            replacement: &after,
        }),
        &[],
    ) {
        return None;
    }
    api.effects.play_sound(
        world,
        actor.view()?.position,
        "minecraft:item.flintandsteel.use",
        SOUND_NEUTRAL,
        1.,
        1.,
    );
    Some(())
}

fn find_ammo(
    slots: &[supplies::Slot],
    selected: u32,
    preferred: Option<Ammo>,
) -> Option<(Ammo, &supplies::Slot)> {
    let item = |slot: &supplies::Slot| Ammo::from_item(supplies::id(&slot.stack)?);
    let preferred = preferred
        .or_else(|| {
            slots
                .iter()
                .find(|slot| slot.index == selected)
                .and_then(item)
        })
        .unwrap_or(Ammo::Ball);
    slots
        .iter()
        .find(|slot| item(slot) == Some(preferred))
        .map(|slot| (preferred, slot))
        .or_else(|| slots.iter().find_map(|slot| Some((item(slot)?, slot))))
}

fn find_powder(slots: &[supplies::Slot]) -> Option<&supplies::Slot> {
    slots
        .iter()
        .find(|slot| supplies::id(&slot.stack) == Some(POWDER))
}

fn muzzle(position: [f64; 3], yaw: f32, pitch: f32) -> ([f64; 3], [f64; 3]) {
    let (sin, cos) = f64::from(yaw).to_radians().sin_cos();
    let (up, flat) = f64::from(-pitch).to_radians().sin_cos();
    let direction = [-sin * flat, up, cos * flat];
    let pivot = [
        position[0] - sin * PIVOT_FORWARD,
        position[1] + TRUNNION,
        position[2] + cos * PIVOT_FORWARD,
    ];
    (
        std::array::from_fn(|axis| pivot[axis] + direction[axis] * MUZZLE),
        direction,
    )
}

fn discharge(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    cannon: &mut Cannon,
) -> Option<()> {
    let now = world.game_time()?;
    let view = actor.view()?;
    if cannon.charge.is_none() && now.checked_add(3) == Some(cannon.next_fire) {
        api.effects.play_sound(
            world,
            view.position,
            "minecraft:item.armor.equip_netherite",
            SOUND_NEUTRAL,
            2.,
            1.,
        );
    }
    let round = cannon.charge.filter(|charge| now >= charge.due)?;
    let (pos, direction) = muzzle(view.position, cannon.yaw, cannon.pitch);
    let next_fire = now.checked_add(75)?;
    let (ammo, fine_grain) = match round.projectile {
        Projectile::Ammo { kind, fine_grain } => (Ammo::from_code(kind)?, fine_grain),
        Projectile::Rider { uuid } => {
            cannon.charge = None;
            cannon.next_fire = next_fire;
            let bytes = serde_json::to_vec(cannon).ok()?;
            if !api.actors.set_data(actor, &bytes) {
                return None;
            }
            if let Some(id) = passenger(api, actor, 1) {
                api.entities.with_entity(world, id, |rider| {
                    if api.mobs.uuid(rider) == Some(uuid)
                        && rider.launch_from_vehicle(
                            actor,
                            pos,
                            direction.map(|axis| axis * RIDER_SHOT_SPEED),
                            40,
                        )
                    {
                        api.effects.play_sound(
                            world,
                            view.position,
                            audio::cannon_sound(),
                            SOUND_NEUTRAL,
                            10.,
                            1.,
                        );
                    }
                });
            }
            return Some(());
        }
    };
    let owner = api.mobs.by_uuid(world, &round.owner)?;
    let old_deadline = cannon.next_fire;
    if crate::launch_round(
        api,
        world,
        actor,
        owner,
        round.owner,
        ammo,
        fine_grain,
        pos,
        direction,
        || {
            cannon.charge = None;
            cannon.next_fire = next_fire;
            serde_json::to_vec(&cannon).is_ok_and(|bytes| api.actors.set_data(actor, &bytes))
        },
    ) {
        api.effects.play_sound(
            world,
            view.position,
            audio::cannon_sound(),
            SOUND_NEUTRAL,
            10.,
            1.,
        );
    } else {
        cannon.charge = Some(round);
        cannon.next_fire = old_deadline;
    }
    Some(())
}

fn draw(api: &Interfaces, world: World<'_>, actor: Entity<'_>, cannon: &Cannon) {
    let Some(view) = actor.view() else { return };
    let material = cannon.dye.map_or_else(
        || "minecraft:cauldron".to_owned(),
        |dye| {
            format!(
                "minecraft:{}_concrete",
                crate::ship::SAIL_COLORS[usize::from(dye)]
            )
        },
    );
    let Some(block) = api.content.state(&material) else {
        return;
    };
    let (sy, cy) = (-cannon.yaw.to_radians() * 0.5).sin_cos();
    let (sp, cp) = (cannon.pitch.to_radians() * 0.5).sin_cos();
    let rotation = [cy * sp, sy * cp, -sy * sp, cy * cp];
    let display = BlockDisplay {
        position: view.position,
        translation: crate::display_translation(rotation, [-0.18, TRUNNION as f32 - 0.18, -0.35]),
        rotation,
        scale: [0.36, 0.36, 1.4],
        transform_interpolation: 1,
        position_interpolation: 1,
        brightness: -1,
    };
    let mut ground = GROUND.lock().unwrap();
    let Some(live) = ground.get_mut(&actor.id()) else {
        return;
    };
    if live.shown == Some((block, display)) {
        return;
    }
    if let Some(id) = live.display
        && (live.shown.is_none_or(|(state, _)| state != block)
            || !api.displays.update(world, id, &display))
    {
        api.displays.remove(world, id);
        live.display = None;
    }
    if live.display.is_none() {
        live.display = api.displays.spawn(world, block, &display);
    }
    live.shown = live.display.map(|_| (block, display));
}

pub fn inventory(actor: Entity<'_>) -> Option<Vec<u8>> {
    actor.data(INVENTORY)
}

fn same_target(api: &Interfaces, actor: Entity<'_>, uuid: [u8; 16], rider: Entity<'_>) -> bool {
    self::uuid(actor.id()) == Some(uuid)
        && api.mobs.uuid(actor) == Some(uuid)
        && api
            .actors
            .data(actor)
            .as_deref()
            .and_then(Cannon::read)
            .is_some_and(|cannon| cannon.active())
        && rider
            .view()
            .zip(actor.view())
            .is_some_and(|(rider, actor)| {
                rider
                    .position
                    .iter()
                    .zip(actor.position)
                    .map(|(a, b)| (a - b).powi(2))
                    .sum::<f64>()
                    <= 64.
            })
}

pub fn valid(view: Validity<'_>) -> bool {
    let (Some(api), Ok(uuid), Ok(id)) = (
        API.get(),
        <[u8; 16]>::try_from(view.context),
        i32::try_from(view.inventory),
    ) else {
        return false;
    };
    view.player
        .with_entity_context(|world, rider| {
            world.id() == view.world.id()
                && api
                    .entities
                    .with_entity(world, id, |actor| same_target(api, actor, uuid, rider))
                    == Some(true)
        })
        .unwrap_or(false)
}

pub fn changed(mut event: ManagedChange<'_>) -> Option<()> {
    let api = API.get()?;
    let uuid: [u8; 16] = event.context.try_into().ok()?;
    let id = i32::try_from(event.change.inventory).ok()?;
    if event.change.slots().len() != SLOTS.len()
        || event.change.slots().skip(1).any(|slot| slot.is_some())
        || event.change.overflow().len() != 0
    {
        return None;
    }
    let before = event.change.before_slots()?.next()?.map(<[u8]>::to_vec);
    let after = event.change.slots().next()?.map(<[u8]>::to_vec);
    let world = event.change.world;
    let rider_id = api.mobs.by_uuid(world, &event.change.player_uuid)?;
    let _guard = SHIP_ACTION_LOCK.lock().unwrap();
    api.entities.with_entity(world, id, |actor| {
        if api.entities.with_entity(world, rider_id, |rider| {
            same_target(api, actor, uuid, rider)
        }) != Some(true)
        {
            return None;
        }
        let expected = inventory(actor);
        let decode = |bytes: Option<&[u8]>| {
            bytes
                .map(fastnbt::from_bytes::<supplies::Stack>)
                .transpose()
        };
        if decode(expected.as_deref()).ok()? != decode(before.as_deref()).ok()? {
            return None;
        }
        event
            .commit_external(|| {
                api.transactions.compare(
                    world,
                    actor,
                    uuid,
                    None,
                    &[],
                    None,
                    &[DataEdit {
                        key: INVENTORY,
                        expected: expected.as_deref(),
                        replacement: after.as_deref(),
                    }],
                )
            })
            .then_some(())
    })?
}

pub const SLOTS: [Access; 9] = {
    let mut access = [Access {
        take: false,
        insert: false,
    }; 9];
    access[0] = Access {
        take: true,
        insert: true,
    };
    access
};
pub const ROUTE: u64 = MENU_ROUTE_PLAYER_FALLBACK | 1;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recenter_uses_shortest_arc_and_limited_elevation() {
        let (mut yaw, mut pitch) = (178., -3.);
        assert!(!recenter(&mut yaw, &mut pitch, -173.));
        assert_eq!((yaw, pitch), (-176., -1.5));
        assert!(recenter(&mut yaw, &mut pitch, -173.));
        assert_eq!((yaw, pitch), (-173., 0.));
    }

    #[test]
    fn muzzle_uses_the_released_ground_carriage_pivot_and_pitch() {
        let (at, facing) = muzzle([2., 3., 4.], 0., 0.);
        assert_eq!(at, [2., 3. + TRUNNION, 4. + PIVOT_FORWARD + MUZZLE]);
        assert_eq!(facing, [0., 0., 1.]);
        assert!(muzzle([0.; 3], 90., -30.).1[1] > 0.49);
    }

    #[test]
    fn saved_ground_cannons_keep_their_charge_and_reject_invalid_state() {
        let mut cannon = Cannon::new(20.);
        cannon.charge = Some(Round {
            owner: [1; 16],
            due: 130,
            projectile: Projectile::Ammo {
                kind: Ammo::Chain.code(),
                fine_grain: true,
            },
        });
        let after = Cannon::read(&serde_json::to_vec(&cannon).unwrap()).unwrap();
        assert_eq!(after.charge.unwrap().due, 130);
        cannon.next_fire = 131;
        assert!(Cannon::read(&serde_json::to_vec(&cannon).unwrap()).is_none());
    }
}
