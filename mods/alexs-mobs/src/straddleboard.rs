//! Straddleboard item and native vehicle from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::World,
    entities::{self, Entity, EntityChange},
    interaction::{ItemUse, ItemUseResult, ItemUseStagePhase, UseOnBlock, UseResult},
    items::{self, Item},
    mob_ai::{self, target_reason},
    mobs,
    native_entity::{self, DamageEvent, Event, Phase},
    player_transactions, resources, stacks,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex},
};

pub const ITEM: &str = "alexsmobs:straddleboard";
const WIDTH: f32 = 1.5;
const HEIGHT: f32 = 0.35;
type Nbt = HashMap<String, Value>;
static DISPLAYS: LazyLock<Mutex<HashMap<[u8; 16], i32>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static ACTION: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Board {
    board_stack: Vec<u8>,
    yaw: f32,
    pitch: f32,
    roll: f32,
    motion: [f64; 3],
    forwards: f32,
    jump: i32,
    held_jump: bool,
    age: u32,
    remove_in: Option<u8>,
    rider: Option<[u8; 16]>,
}

impl Board {
    fn new(stack: Vec<u8>, yaw: f32) -> Self {
        Self {
            board_stack: stack,
            yaw,
            pitch: 0.,
            roll: 0.,
            motion: [0.; 3],
            forwards: 0.,
            jump: 0,
            held_jump: false,
            age: 0,
            remove_in: None,
            rider: None,
        }
    }
    fn enchant(&self, id: &str) -> i32 {
        let Ok(nbt) = fastnbt::from_bytes::<Nbt>(&self.board_stack) else {
            return 0;
        };
        let Some(Value::Compound(components)) = nbt.get("components") else {
            return 0;
        };
        let Some(Value::Compound(enchants)) = components.get("minecraft:enchantments") else {
            return 0;
        };
        let enchants = match enchants.get("levels") {
            Some(Value::Compound(levels)) => levels,
            _ => enchants,
        };
        match enchants.get(id) {
            Some(Value::Int(level)) => (*level).clamp(0, 255),
            _ => 0,
        }
    }
    fn motion(&mut self, surface: bool, submerged: bool) -> [f64; 3] {
        self.jump = (self.jump - 1).max(0);
        let gravity = if surface {
            0.
        } else if submerged {
            0.1_f32
        } else {
            -1.
        };
        let boost = 2. * (self.jump as f32 / 5.).min(1.);
        let yaw = self.yaw.to_radians();
        let forward = self.forwards.min(1.);
        [
            self.motion[0] * f64::from(0.975_f32) - f64::from(yaw.sin() * forward),
            f64::from(gravity + boost),
            self.motion[2] * f64::from(0.975_f32) + f64::from(yaw.cos() * forward),
        ]
    }
    fn steer(&mut self, yaw: f32, keys: i32, surface: bool) {
        let delta = (yaw - self.yaw + 180.).rem_euclid(360.) - 180.;
        let turn = delta.clamp(-6., 6.);
        self.yaw += turn;
        let goal = if turn > 3. {
            self.roll - 10.
        } else if turn < -3. {
            self.roll + 10.
        } else {
            self.roll - self.roll.clamp(-5., 5.)
        };
        self.roll += (goal.clamp(-25., 25.) - self.roll).clamp(-5., 5.);
        self.forwards =
            if keys & mobs::PLAYER_INPUT_FORWARD != 0 && keys & mobs::PLAYER_INPUT_BACKWARD == 0 {
                0.115
            } else {
                0.
            };
        // shortcut: the mounted input ABI exposes a held key, not the charged horse-jump packet.
        let jumping = keys & mobs::PLAYER_INPUT_JUMP != 0;
        if jumping && !self.held_jump && surface {
            self.jump = jump_ticks(100, self.enchant("alexsmobs:straddle_jump"));
        }
        self.held_jump = jumping;
    }
}

fn jump_ticks(charge: i32, level: i32) -> i32 {
    5 + (charge as f32 * (0.075 + level as f32 * 0.05)) as i32
}

fn block(p: [f64; 3]) -> Pos {
    Pos {
        x: p[0].floor() as i32,
        y: p[1].floor() as i32,
        z: p[2].floor() as i32,
    }
}
fn fluid(world: World<'_>, p: [f64; 3]) -> Option<String> {
    world.fluid_id(block(p))
}
fn lava(world: World<'_>, p: [f64; 3]) -> bool {
    matches!(
        fluid(world, p).as_deref(),
        Some("minecraft:lava" | "minecraft:flowing_lava")
    )
}
fn surface(world: World<'_>, [x, y, z]: [f64; 3]) -> bool {
    lava(world, [x, y - 0.2, z]) && !lava(world, [x, y + 0.4, z])
}
fn aim(world: World<'_>, player: Entity<'_>) -> Option<[f64; 3]> {
    let view = player.view()?;
    let eye = [
        view.position[0],
        view.position[1] + player.eye_height()?,
        view.position[2],
    ];
    let (yaw, pitch) = (
        f64::from(view.yaw).to_radians(),
        f64::from(view.pitch).to_radians(),
    );
    let dir = [
        -yaw.sin() * pitch.cos(),
        -pitch.sin(),
        yaw.cos() * pitch.cos(),
    ];
    // shortcut: the ray API returns a block coordinate rather than a fluid/outline hit point.
    // Walk the ray in small increments and intersect collision boxes at the first solid cell.
    let delta = dir.map(|v| v * 5.);
    let end = std::array::from_fn(|i| eye[i] + delta[i]);
    let (solid, _) = world.raycast(eye, end, Some(player.id()))?;
    let mut best: Option<(f64, [f64; 3])> = None;
    if let Some(pos) = solid {
        let base = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
        for shape in world.collision_shape(pos)? {
            let min = std::array::from_fn(|i| base[i] + shape.min[i]);
            let max = std::array::from_fn(|i| base[i] + shape.max[i]);
            if let Some(t) = super::gust::entry(eye, delta, min, max)
                && best.is_none_or(|(old, _)| t < old)
            {
                best = Some((t, std::array::from_fn(|i| eye[i] + delta[i] * t)));
            }
        }
    }
    for step in 0..=100 {
        let t = f64::from(step) / 100.;
        if best.is_some_and(|(old, _)| t >= old) {
            break;
        }
        let p = std::array::from_fn(|i| eye[i] + delta[i] * t);
        match fluid(world, p)?.as_str() {
            "minecraft:lava"
            | "minecraft:flowing_lava"
            | "minecraft:water"
            | "minecraft:flowing_water" => {
                // The ABI exposes fluid IDs but not their surface height.
                best = Some((t, [p[0], p[1].floor() + 1., p[2]]));
                break;
            }
            _ => {}
        }
    }
    let (_, point) = best?;
    let (_, entity) = world.raycast(eye, point, Some(player.id()))?;
    entity.is_none().then_some(point)
}

fn one_stack(bytes: &[u8]) -> Option<Vec<u8>> {
    let mut nbt: Nbt = fastnbt::from_bytes(bytes).ok()?;
    nbt.insert("count".into(), Value::Int(1));
    fastnbt::to_bytes(&nbt).ok()
}

fn place(world: World<'_>, player: Entity<'_>, bytes: &[u8]) -> bool {
    let Some(point) = aim(world, player) else {
        return false;
    };
    let Some(view) = player.view() else {
        return false;
    };
    let min = [point[0] - 0.65, point[1] + 0.1, point[2] - 0.65];
    let max = [point[0] + 0.65, point[1] + 0.25, point[2] + 0.65];
    if player.collision_box_clear(point, min, max) != Some(true) {
        return false;
    }
    let Some(stack) = one_stack(bytes) else {
        return false;
    };
    let board = Board::new(stack, view.yaw);
    serde_json::to_vec(&board)
        .is_ok_and(|data| super::gust::spawn_sized_actor(world, point, WIDTH, HEIGHT, true, &data))
}

pub fn item_use(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    if ctx.phase == ItemUseStagePhase::Start
        && ctx.stack.count() > 0
        && let (Some(player), Some(bytes)) = (ctx.player, ctx.stack.read())
        && place(ctx.world, player, &bytes)
        && !ctx.creative
    {
        ctx.stack.shrink(1);
    }
    ItemUseResult::Handled
}
pub fn use_on_block(ctx: &mut UseOnBlock<'_>) -> UseResult {
    if ctx.stack.count() == 0 {
        return UseResult::Fail;
    }
    if let (Some(player), Some(bytes)) = (ctx.player, ctx.stack.read())
        && place(ctx.world, player, &bytes)
    {
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

fn defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&Nbt::from([
        ("id".into(), Value::String("minecraft:paper".into())),
        (
            "components".into(),
            Value::Compound(Nbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                ("minecraft:max_damage".into(), Value::Int(220)),
                ("minecraft:damage".into(), Value::Int(0)),
                (
                    "minecraft:enchantable".into(),
                    Value::Compound(Nbt::from([("value".into(), Value::Int(1))])),
                ),
                (
                    "minecraft:damage_resistant".into(),
                    Value::Compound(Nbt::from([(
                        "types".into(),
                        Value::String("#minecraft:is_fire".into()),
                    )])),
                ),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}
pub fn require() -> Result<(), InterfaceUnavailable> {
    native_entity::require()?.require_seats()?;
    native_entity::require()?.require_combat()?;
    entities::require()?.require_extension(entities::EntitiesExtension::CollisionBox)?;
    stacks::require()?;
    stacks::require_displays()?;
    player_transactions::require_atomic_give()?;
    mob_ai::require_target_veto()?.require_active_filter()?;
    resources::require()?.require_pack_resource_filter()?;
    Ok(())
}
pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !super::config::straddleboard_enchants() {
        let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
        for tag in ["in_enchanting_table", "non_treasure", "tradeable"] {
            resources
                .disable_pack_resource(reg, &format!("minecraft:tags/enchantment/{tag}.json"))?;
        }
    }
    mob_ai::require_target_veto()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register_active_filter(reg, super::pack5::SERPENT, active_target_filter)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: ITEM,
                display_name: "Straddleboard",
                carrier: "minecraft:paper",
                model: "minecraft:item/bamboo_raft",
            },
            &defaults()?,
        )?;
    native_entity::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_damage(reg, damage)
}

fn serpentfriend_filters(reason: u32) -> bool {
    matches!(
        reason,
        target_reason::CLOSEST_PLAYER | target_reason::CLOSEST_ENTITY
    )
}

fn active_target_filter(world: World<'_>, _: Entity<'_>, rider: Entity<'_>, reason: u32) -> bool {
    !protects_rider(world, rider, reason)
}

fn protects_rider(world: World<'_>, rider: Entity<'_>, reason: u32) -> bool {
    if !serpentfriend_filters(reason) {
        return false;
    }
    let (Some(vehicle), Ok(entities), Ok(actors)) = (
        rider.vehicle(),
        entities::require(),
        native_entity::require(),
    ) else {
        return false;
    };
    entities.with_entity(world, vehicle, |board| serpentfriend_board(actors, board)) == Some(true)
}

pub(super) fn serpentfriend_board(actors: native_entity::Actors, entity: Entity<'_>) -> bool {
    entity.registry_id() == "minecraft:interaction"
        && actors
            .data(entity)
            .and_then(|data| serde_json::from_slice::<Board>(&data).ok())
            .is_some_and(|board| board.enchant("alexsmobs:serpentfriend") > 0)
}

fn damage(event: DamageEvent<'_>) -> bool {
    let _guard = ACTION.lock().unwrap_or_else(|e| e.into_inner());
    let Ok(actors) = native_entity::require() else {
        return false;
    };
    let Some(mut board) = actors
        .data(event.actor)
        .and_then(|data| serde_json::from_slice::<Board>(&data).ok())
    else {
        return false;
    };
    if board.remove_in.is_some()
        || matches!(event.message_id, "inFire" | "onFire" | "lava" | "hotFloor")
    {
        return false;
    }
    board.remove_in = Some(5);
    serde_json::to_vec(&board).is_ok_and(|data| actors.set_data(event.actor, &data))
}

fn draw(event: &Event<'_>, board: &Board) {
    let (Ok(displays), Some(view)) = (stacks::require_displays(), event.actor.entity.view()) else {
        return;
    };
    // shortcut: stock item display until the companion can render the original board geometry.
    let (s, c) = (board.yaw.to_radians() * -0.5).sin_cos();
    let (r, t) = ((90. + board.pitch).to_radians() * 0.5).sin_cos();
    let (u, v) = (board.roll.to_radians() * 0.5).sin_cos();
    let display = stacks::ItemDisplay {
        position: [view.position[0], view.position[1] + 0.15, view.position[2]],
        rotation: [
            c * r * v + s * t * u,
            s * t * v - c * r * u,
            c * t * u - s * r * v,
            c * t * v + s * r * u,
        ],
        scale: 1.5,
        context: 0,
        interpolation: 1,
    };
    let mut live = DISPLAYS.lock().unwrap_or_else(|e| e.into_inner());
    if live
        .get(&event.actor.uuid)
        .is_some_and(|&id| displays.update(event.world, id, &display))
    {
        return;
    }
    if let Some(id) = displays.spawn_item(event.world, &board.board_stack, &display) {
        live.insert(event.actor.uuid, id);
    }
}

pub fn event(event: Event<'_>, data: &[u8]) -> bool {
    let Ok(mut board) = serde_json::from_slice::<Board>(data) else {
        return false;
    };
    if matches!(event.phase, Phase::Removed | Phase::Unloaded) {
        if let Some(id) = DISPLAYS
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&event.actor.uuid)
            && let Ok(displays) = stacks::require_displays()
        {
            displays.remove(event.world, id);
        }
        return false;
    }
    let guard = ACTION.lock().unwrap_or_else(|e| e.into_inner());
    // Refresh after locking, since an attack can arrive from another callback.
    if let Some(current) = event
        .actor
        .data()
        .and_then(|d| serde_json::from_slice::<Board>(&d).ok())
    {
        board = current;
    }
    let (Ok(m), Ok(es), Some(view)) = (
        mobs::require(),
        entities::require(),
        event.actor.entity.view(),
    ) else {
        return false;
    };
    let actor = event.actor.entity;
    let world = event.world;
    match event.phase {
        Phase::Loaded => {
            event
                .actor
                .configure_seats(&[[0., 0.5, 0.]], &[[0., 2., 0.]]);
            actor.change(&EntityChange {
                mask: entities::SET_YAW,
                yaw: board.yaw,
                ..Default::default()
            });
        }
        Phase::Used => {
            if board.remove_in.is_some() {
                return false;
            }
            return event
                .player
                .as_ref()
                .and_then(|player| {
                    player.with_entity_context(|_, rider| {
                        m.player_input(rider)
                            .is_some_and(|keys| keys & mobs::PLAYER_INPUT_SNEAK == 0)
                            && event.actor.mount_seat(rider, 0, false)
                    })
                })
                .unwrap_or(false);
        }
        Phase::Tick => {
            let passengers = m.passengers(actor);
            if let Some(left) = board.remove_in {
                for &id in &passengers {
                    es.with_entity(world, id, |rider| rider.stop_riding());
                }
                let left = left.saturating_sub(1);
                board.roll = (f32::from(left) * 0.3 * std::f32::consts::PI).sin() * 50.;
                board.remove_in = Some(left);
                if left == 0 {
                    let returned = board.enchant("alexsmobs:board_return") > 0
                        && board
                            .rider
                            .and_then(|uuid| m.by_uuid(world, &uuid))
                            .is_some_and(|id| {
                                es.with_entity(world, id, |rider| {
                                    player_transactions::require_atomic_give().is_ok_and(|give| {
                                        give.give(world, rider, &board.board_stack)
                                    })
                                })
                                .unwrap_or(false)
                            });
                    if returned
                        || stacks::require().is_ok_and(|s| {
                            s.spawn(world, view.position, [0.; 3], &board.board_stack)
                                .is_some()
                        })
                    {
                        drop(guard);
                        actor.discard();
                        return false;
                    }
                }
            } else {
                board.age = board.age.wrapping_add(1);
                let on_lava = surface(world, view.position);
                let submerged = lava(world, view.position);
                let wet = matches!(
                    fluid(world, view.position).as_deref(),
                    Some("minecraft:water" | "minecraft:flowing_water")
                );
                let motion = board.motion(on_lava, submerged);
                actor.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
                actor.move_by(motion);
                let actual = actor.view().map_or(motion, |after| after.motion);
                let drag = if wet || view.on_ground {
                    0.05_f32
                } else {
                    0.98_f32
                };
                board.motion = actual.map(|v| v * f64::from(drag));
                let pitch = -(board.motion[1] as f32) * 0.5 * 180. / std::f32::consts::PI;
                board.pitch += (pitch - board.pitch).clamp(-5., 5.);
                board.forwards = 0.;
                let on_lava = actor.view().is_some_and(|v| surface(world, v.position));
                if let Some(&id) = passengers.first() {
                    es.with_entity(world, id, |rider| {
                        let Some(keys) = m.player_input(rider) else {
                            return;
                        };
                        if keys & mobs::PLAYER_INPUT_SNEAK != 0 {
                            rider.stop_riding();
                            return;
                        }
                        board.rider = m.uuid(rider);
                        m.set_on_fire(rider, 0);
                        if board.age.is_multiple_of(50) && board.enchant("alexsmobs:lavawax") > 0 {
                            rider.add_effect("minecraft:fire_resistance", 100, 0, true, false);
                        }
                        if let Some(v) = rider.view() {
                            board.steer(v.yaw, keys, on_lava);
                        }
                    });
                } else {
                    board.held_jump = false;
                }
                actor.change(&EntityChange {
                    mask: entities::SET_YAW,
                    yaw: board.yaw,
                    ..Default::default()
                });
                actor.set_pitch(board.pitch);
            }
        }
        _ => return false,
    }
    if let Ok(bytes) = serde_json::to_vec(&board) {
        event.actor.set_data(&bytes);
    }
    draw(&event, &board);
    false
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn lava_motion_and_drag_inputs() {
        let mut board = Board::new(vec![], 0.);
        board.steer(90., mobs::PLAYER_INPUT_FORWARD, true);
        assert_eq!(board.yaw, 6.);
        assert_eq!(board.forwards, 0.115);
        let motion = board.motion(true, false);
        assert!(motion[0] < 0. && motion[2] > 0.1);
        assert_eq!(motion[1], 0.);
        assert!((board.motion(false, true)[1] - 0.1).abs() < 1e-6);
        assert_eq!(board.motion(false, false)[1], -1.);
        board.steer(0., mobs::PLAYER_INPUT_BACKWARD, false);
        assert_eq!(board.forwards, 0.);
    }
    #[test]
    fn jump_only_from_lava_and_tapers() {
        let mut board = Board::new(vec![], 0.);
        board.steer(0., mobs::PLAYER_INPUT_JUMP, false);
        assert_eq!(board.jump, 0);
        board.steer(0., 0, true);
        board.steer(0., mobs::PLAYER_INPUT_JUMP, true);
        assert_eq!(board.jump, 12);
        assert_eq!(jump_ticks(100, 3), 27);
        assert_eq!(board.motion(false, false)[1], 1.);
        board.jump = 3;
        assert!((board.motion(false, false)[1] + 0.2).abs() < 1e-6);
    }
    #[test]
    fn serpentfriend_filters_proactive_targets_but_allows_retaliation() {
        assert!(serpentfriend_filters(target_reason::CLOSEST_PLAYER));
        assert!(serpentfriend_filters(target_reason::CLOSEST_ENTITY));
        assert!(!serpentfriend_filters(target_reason::RETALIATION));
        assert!(!serpentfriend_filters(target_reason::ALLY_RETALIATION));
    }

    #[test]
    fn straddleboard_enchantments_have_release_costs_and_board_only_admission() {
        let definitions = [
            (
                "straddle_jump",
                include_str!("../resources/data/alexsmobs/enchantment/straddle_jump.json"),
                10,
                3,
                1,
                [4, 5],
                [28, 6],
            ),
            (
                "lavawax",
                include_str!("../resources/data/alexsmobs/enchantment/lavawax.json"),
                5,
                1,
                2,
                [18, 6],
                [21, 10],
            ),
            (
                "serpentfriend",
                include_str!("../resources/data/alexsmobs/enchantment/serpentfriend.json"),
                2,
                1,
                4,
                [18, 6],
                [21, 10],
            ),
            (
                "board_return",
                include_str!("../resources/data/alexsmobs/enchantment/board_return.json"),
                5,
                1,
                2,
                [18, 6],
                [21, 10],
            ),
        ];
        for (id, definition, weight, level, anvil, min, max) in definitions {
            let def: serde_json::Value = serde_json::from_str(definition).unwrap();
            // Network registry definitions must not reference a server-only item holder
            // directly. The item tag still resolves to the logical board on the server.
            assert_eq!(def["supported_items"], "#alexsmobs:straddleboards");
            assert_eq!(def["slots"], serde_json::json!(["mainhand"]));
            assert_eq!(def["weight"], weight);
            assert_eq!(def["max_level"], level);
            assert_eq!(def["anvil_cost"], anvil);
            for (key, [base, per_level]) in [("min_cost", min), ("max_cost", max)] {
                assert_eq!(def[key]["base"], base);
                assert_eq!(def[key]["per_level_above_first"], per_level);
            }
            for tag in [
                include_str!(
                    "../resources/data/minecraft/tags/enchantment/in_enchanting_table.json"
                ),
                include_str!("../resources/data/minecraft/tags/enchantment/non_treasure.json"),
                include_str!("../resources/data/minecraft/tags/enchantment/tradeable.json"),
            ] {
                let tag: serde_json::Value = serde_json::from_str(tag).unwrap();
                assert!(
                    tag["values"]
                        .as_array()
                        .unwrap()
                        .contains(&serde_json::json!(format!("alexsmobs:{id}")))
                );
            }
        }
        let boards: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/tags/item/straddleboards.json"
        ))
        .unwrap();
        assert_eq!(boards["values"], serde_json::json!([ITEM]));
    }

    #[test]
    fn stored_stack_preserves_components() {
        let nbt = Nbt::from([
            ("count".into(), Value::Int(2)),
            (
                "components".into(),
                Value::Compound(Nbt::from([
                    ("minecraft:dyed_color".into(), Value::Int(123)),
                    (
                        "minecraft:enchantments".into(),
                        Value::Compound(Nbt::from([(
                            "alexsmobs:straddle_jump".into(),
                            Value::Int(2),
                        )])),
                    ),
                ])),
            ),
        ]);
        let bytes = one_stack(&fastnbt::to_bytes(&nbt).unwrap()).unwrap();
        let board = Board::new(bytes, 0.);
        let saved = serde_json::to_vec(&board).unwrap();
        let loaded: Board = serde_json::from_slice(&saved).unwrap();
        assert_eq!(loaded.enchant("alexsmobs:straddle_jump"), 2);
        let actual: Nbt = fastnbt::from_bytes(&loaded.board_stack).unwrap();
        assert_eq!(actual["count"], Value::Int(1));
        assert_eq!(actual["components"], nbt["components"]);
    }
}
