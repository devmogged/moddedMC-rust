//! Create 6.0.10's `BeltMovementHandler`: belts carry the entities standing on them.

use moddedmc_api::{
    Pos,
    content::{self, World},
    entities::{
        self, ENTITY_ALIVE, ENTITY_FLYING, ENTITY_HANGING, ENTITY_ITEM, ENTITY_LIVING,
        ENTITY_PLAYER, ENTITY_PUSH_IGNORED, ENTITY_SNEAKING, Entities, Entity, EntityChange,
    },
    equipment,
};

use crate::{
    ENTITIES, StateIds, belt_inventory,
    kinetics::{Belt, Kind, Kinetics, Part, Passenger, Slope, face_axis, positive},
};

/// `BeltBlockEntity.getBeltMovementSpeed` divides the speed by this.
pub const SPEED_DIVISOR: f32 = 480.0;
/// The top of a flat belt in `transportEntity`.
const TOP: f32 = 13.0 / 16.0;
/// `transportEntity` gives a moving up entity at least this much downward push first.
const MIN_VELOCITY: f32 = 0.13;

/// `BeltBlock.canTransportObjects`.
pub const fn can_transport_objects(belt: Belt) -> bool {
    !matches!(belt.slope, Slope::Vertical | Slope::Sideways)
}

/// `Entity.blockPosition`.
fn block_position([x, y, z]: [f64; 3]) -> Pos {
    Pos {
        x: x.floor() as i32,
        y: y.floor() as i32,
        z: z.floor() as i32,
    }
}

fn is_belt(kinetics: &Kinetics, pos: Pos) -> bool {
    matches!(kinetics.kind(pos), Some(Kind::Belt(_)))
}

const CARDBOARD_BOOTS: &str = "create:cardboard_boots";

fn is_cardboard_armor(id: &str) -> bool {
    matches!(
        id,
        "create:cardboard_helmet"
            | "create:cardboard_chestplate"
            | "create:cardboard_leggings"
            | CARDBOARD_BOOTS
    )
}

fn worn_armor(entity: Entity<'_>) -> Option<[String; 4]> {
    equipment::require().ok()?.living_armor(entity)
}

/// Contact admission and passenger retention are deliberately different rules.
/// The former examines the boots; the latter requires the full stealth state.
fn admits_contact(player: bool, flags: u32, armor: Option<&[String; 4]>) -> bool {
    if player
        && (flags & ENTITY_FLYING != 0
            || flags & ENTITY_SNEAKING != 0
                && armor.is_none_or(|pieces| pieces[3] != CARDBOARD_BOOTS))
    {
        return false;
    }
    // The released DivingBootsItem check applies to every living entity,
    // independently of sneaking, swimming or whether the belt is wet.
    !armor.is_some_and(|pieces| {
        matches!(
            pieces[3].as_str(),
            "create:copper_diving_boots" | "create:netherite_diving_boots"
        )
    })
}

fn stealth_retains(flags: u32, crouching: Option<bool>, armor: Option<&[String; 4]>) -> bool {
    flags & ENTITY_FLYING == 0
        && crouching == Some(true)
        && armor.is_some_and(|pieces| pieces.iter().all(|id| is_cardboard_armor(id)))
}

/// `BeltBlock.entityInside`: admission follows the live worn boots, not a held item.
pub fn entity_inside(
    world: World<'_>,
    kinetics: &mut Kinetics,
    states: &StateIds,
    pos: Pos,
    state: u32,
    belt: Belt,
    entity: Entity<'_>,
) {
    if !can_transport_objects(belt) {
        return;
    }
    let Some(view) = entity.view() else { return };
    let player = view.kind & ENTITY_PLAYER != 0;
    let flags = if player { entity.flags() } else { 0 };
    let armor = if view.kind & (ENTITY_LIVING | ENTITY_PLAYER) != 0 {
        worn_armor(entity)
    } else {
        None
    };
    if !admits_contact(player, flags, armor.as_ref()) {
        return;
    }
    // BeltHelper.getSegmentBE.
    let Some(segment) = kinetics.get(pos) else {
        return;
    };
    if view.kind & ENTITY_ITEM != 0 {
        // BeltBlock.entityInside only admits loose stacks on an uncovered
        // segment. Native tunnels are represented by their registered loaded
        // states; they have no independent ordinary Andesite block entity.
        let cover = crate::belt_tunnel::read(
            world,
            Pos {
                y: pos.y + 1,
                ..pos
            },
        );
        if cover == content::UNLOADED_STATE || states.tunnels.contains_key(&cover) {
            return;
        }
        belt_inventory::entity_inside(kinetics, pos, entity, view.motion[1]);
        return;
    }
    // getControllerBE.
    let Some(controller) = segment
        .controller
        .filter(|&controller| is_belt(kinetics, controller))
    else {
        return;
    };
    let Some(passengers) = kinetics
        .get_mut(controller)
        .and_then(|be| be.passengers.as_mut())
    else {
        return;
    };
    let id = entity.id();
    if let Some(info) = passengers.get_mut(&id) {
        if info.ticks_since_last_collision != 0 || pos == block_position(view.position) {
            *info = Passenger::new(pos, state);
        }
    } else {
        passengers.insert(id, Passenger::new(pos, state));
        entity.change(&EntityChange {
            mask: entities::SET_ON_GROUND,
            on_ground: true,
            ..EntityChange::default()
        });
    }
}

/// `BeltMovementHandler.canBeTransported`.
fn can_be_transported(entity: Entity<'_>) -> bool {
    let flags = entity.flags();
    if flags & ENTITY_ALIVE == 0 {
        return false;
    }
    let player = entity
        .view()
        .is_some_and(|view| view.kind & ENTITY_PLAYER != 0);
    if !player || flags & ENTITY_SNEAKING == 0 {
        return true;
    }
    let armor = worn_armor(entity);
    stealth_retains(flags, entity.is_crouching(), armor.as_ref())
}

/// The passenger loop at the end of `BeltBlockEntity.tick`, for each controller in ticker
/// order. It runs after the kinetic ticks rather than inside each one: moving entities doesn't
/// touch the networks.
pub fn tick(world: World<'_>, kinetics: &mut Kinetics, states: &StateIds) {
    if !kinetics.has_kind(crate::kinetics::KindBucket::Belt) {
        return;
    }
    let Some(&entities) = ENTITIES.get() else {
        return;
    };
    players_on_belts(world, kinetics, states, entities);
    let controllers = kinetics.take_belt_passenger_controllers();
    for &controller in &controllers {
        let Some(be) = kinetics.get_mut(controller) else {
            continue;
        };
        let (Kind::Belt(belt), speed) = (be.kind, be.get_speed()) else {
            continue;
        };
        if speed == 0.0
            || be
                .passengers
                .as_ref()
                .is_none_or(rustc_hash::FxHashMap::is_empty)
        {
            continue;
        }
        let mut passengers = be.passengers.take().unwrap_or_default();
        let left_after = if belt.slope == Slope::Horizontal {
            1
        } else {
            3
        };
        let belts: &Kinetics = kinetics;
        passengers.retain(|&id, info| {
            let mut keep = false;
            entities.with_entity(world, id, |entity| {
                if !can_be_transported(entity) || info.ticks_since_last_collision > left_after {
                    return;
                }
                keep = true;
                info.ticks_since_last_collision += 1;
                transport_entity(
                    world,
                    belts,
                    states,
                    entities,
                    (speed, belt.slope),
                    entity,
                    info,
                );
            });
            keep
        });
        if let Some(be) = kinetics.get_mut(controller) {
            be.passengers = Some(passengers);
        }
    }
    kinetics.recycle_positions(controllers);
}

/// `BeltBlock.updateEntityAfterFallOn` for players. Create's client runs it when its player
/// lands on a belt. A stock client stands on the carrier block's full cube instead and the
/// server never moves players, so look for players resting on a moving chain. Players are few,
/// while a belt's area also holds every carried item's display.
fn players_on_belts(
    world: World<'_>,
    kinetics: &mut Kinetics,
    states: &StateIds,
    entities: Entities,
) {
    let mut players = entities.players(world);
    players.sort_unstable();
    for id in players {
        entities.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else { return };
            if view.kind & ENTITY_PLAYER == 0 || !view.on_ground {
                return;
            }
            let standing = block_position(view.position);
            let below = Pos {
                y: standing.y - 1,
                ..standing
            };
            let mut state = [content::UNLOADED_STATE; 2];
            if !world.read(&[standing, below], &mut state) {
                return;
            }
            for (pos, state) in [(standing, state[0]), (below, state[1])] {
                if let Some(Kind::Belt(belt)) = states.kind(state) {
                    if moving_chain(kinetics, pos) {
                        entity_inside(world, kinetics, states, pos, state, belt, entity);
                    }
                    return;
                }
            }
        });
    }
}

/// Whether the segment at `pos` belongs to a chain whose controller turns.
fn moving_chain(kinetics: &Kinetics, pos: Pos) -> bool {
    kinetics
        .get(pos)
        .and_then(|segment| segment.controller)
        .and_then(|controller| {
            kinetics
                .get(controller)
                .filter(|be| be.controller == Some(controller))
        })
        .is_some_and(|be| matches!(be.kind, Kind::Belt(_)) && be.get_speed() != 0.0)
}

fn scale([x, y, z]: [f64; 3], factor: f64) -> [f64; 3] {
    [x * factor, y * factor, z * factor]
}

fn add(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

/// `Vec3.normalize`.
pub fn normalize(v: [f64; 3]) -> [f64; 3] {
    let length = v.iter().map(|c| c * c).sum::<f64>().sqrt();
    if length < f64::from(1.0e-5_f32) {
        [0.0; 3]
    } else {
        scale(v, 1.0 / length)
    }
}

fn belt_block_at(world: World<'_>, states: &StateIds, pos: Pos) -> bool {
    let mut state = [content::UNLOADED_STATE];
    world.read(&[pos], &mut state) && matches!(states.kind(state[0]), Some(Kind::Belt(_)))
}

/// Not `shouldIgnoreBlocking`: a hanging entity, one pistons ignore, or one riding `me`.
fn blocks(me: Entity<'_>, other: Entity<'_>) -> bool {
    other.flags() & (ENTITY_HANGING | ENTITY_PUSH_IGNORED) == 0
        && !me.has_indirect_passenger(other.id())
}

/// `BeltMovementHandler.transportEntity`. `controller` is the belt entity's speed and slope.
#[expect(
    clippy::too_many_lines,
    reason = "one Create method, kept whole for review against it"
)]
fn transport_entity(
    world: World<'_>,
    kinetics: &Kinetics,
    states: &StateIds,
    entities: Entities,
    (speed, controller_slope): (f32, Slope),
    entity: Entity<'_>,
    info: &mut Passenger,
) {
    let pos = info.last_pos;
    let Some(view) = entity.view() else { return };
    let below_passenger = block_position(view.position);
    // Don't fight other belts.
    if !is_belt(kinetics, pos) || (below_passenger != pos && is_belt(kinetics, below_passenger)) {
        return;
    }
    let Some(Kind::Belt(belt)) = states.kind(info.last_state) else {
        return;
    };
    let not_horizontal = controller_slope != Slope::Horizontal;
    if speed.abs() < 1.0 {
        return;
    }
    let [x, y, z] = view.position;
    if y - f64::from(0.25_f32) < f64::from(pos.y) {
        return;
    }
    // Lock entities in place.
    let is_player = view.kind & ENTITY_PLAYER != 0;
    let living = view.kind & ENTITY_LIVING != 0;
    if living && !is_player {
        entity.add_effect("minecraft:slowness", 10, 1, false, false);
    }

    let axis = face_axis(belt.facing);
    let movement_speed = speed / SPEED_DIVISOR;
    // Direction.get(axis == X ? NEGATIVE : POSITIVE, axis), and the clockwise axis's positive.
    let (movement_direction, centering_direction) = if axis == 0 {
        ([-1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
    } else {
        ([0.0, 0.0, 1.0], [1.0, 0.0, 0.0])
    };
    let mut movement = scale(movement_direction, f64::from(movement_speed));
    let diff_center = if axis == 2 {
        f64::from(pos.x as f32 + 0.5) - x
    } else {
        f64::from(pos.z as f32 + 0.5) - z
    };
    if diff_center.abs() > f64::from(48.0_f32 / 64.0) {
        return;
    }

    let height = y - f64::from(pos.y);
    let top = f64::from(TOP);
    let upward = belt.slope == Slope::Upward;
    let on_slope = not_horizontal
        && (matches!(belt.part, Part::Middle | Part::Pulley)
            || belt.part == (if upward { Part::End } else { Part::Start }) && height < top
            || belt.part == (if upward { Part::Start } else { Part::End }) && height > top);
    // movementFacing is the belt axis's positive end when the speed is negative.
    let with_facing = (speed < 0.0) == positive(belt.facing);
    let (down, up) = if with_facing {
        (Slope::Downward, Slope::Upward)
    } else {
        (Slope::Upward, Slope::Downward)
    };
    let mut moving_down = on_slope && belt.slope == down;
    let mut moving_up = on_slope && belt.slope == up;
    if axis == 2 {
        std::mem::swap(&mut moving_down, &mut moving_up);
    }
    let along = movement[usize::from(axis)].abs();
    if moving_up {
        movement[1] += along;
    }
    if moving_down {
        movement[1] -= along;
    }

    let centering = scale(
        centering_direction,
        diff_center * f64::from(movement_speed.abs().min(0.1)) * 4.0,
    );
    let body = entity.body();
    // Non-living entities report no input.
    if body.is_none_or(|body| body.input[0] == 0.0 && body.input[2] == 0.0) {
        movement = add(movement, centering);
    }

    let step = if is_player {
        None
    } else {
        entity.step_height().map(|step| step as f32)
    };
    if step.is_some() {
        entity.set_step_height(1.0);
    }

    // Entity collisions.
    if movement_speed.abs() < 0.5
        && let Some(body) = body
    {
        let check = scale(normalize(movement), 0.5);
        // bb.move(check).inflate(-|check|), which AABB's constructor re-sorts per axis.
        let corners = [0, 1, 2].map(|i| {
            let (a, b) = (
                body.min[i] + check[i] + check[i].abs(),
                body.max[i] + check[i] - check[i].abs(),
            );
            (a.min(b), a.max(b))
        });
        let blocked = entities
            .entities_matching(
                world,
                corners.map(|c| c.0),
                corners.map(|c| c.1),
                entity.id(),
                ENTITY_HANGING | ENTITY_PUSH_IGNORED,
            )
            .into_iter()
            .any(|other| {
                entities
                    .with_entity(world, other, |other| blocks(entity, other))
                    .unwrap_or(false)
            });
        if blocked {
            // Create leaves the step height at 1 on this path.
            entity.change(&EntityChange {
                mask: entities::SET_MOTION,
                ..EntityChange::default()
            });
            info.ticks_since_last_collision -= 1;
            return;
        }
    }

    entity.reset_fall_distance();
    if is_player {
        // Create moves the player on its own client. A stock client moves itself and Pumpkin's
        // move skips players, so the push goes to the client as motion, which its next move
        // applies.
        entity.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_ON_GROUND,
            motion: movement,
            on_ground: true,
            ..EntityChange::default()
        });
        return;
    }
    if moving_up {
        let y_movement = -(movement[1].abs().max(f64::from(MIN_VELOCITY))) as f32;
        entity.move_by([0.0, f64::from(y_movement), 0.0]);
        entity.move_by([movement[0], 0.0, movement[2]]);
    } else if moving_down {
        entity.move_by([movement[0], 0.0, movement[2]]);
        entity.move_by([0.0, movement[1], 0.0]);
    } else {
        entity.move_by(movement);
    }
    entity.change(&EntityChange {
        mask: entities::SET_ON_GROUND,
        on_ground: true,
        ..EntityChange::default()
    });
    if let Some(step) = step {
        entity.set_step_height(f64::from(step));
    }

    let Some(moved) = entity.view() else { return };
    let here = block_position(moved.position);
    let moved_past_ending_slope = on_slope
        && (belt_block_at(world, states, here)
            || belt_block_at(
                world,
                states,
                Pos {
                    y: here.y - 1,
                    ..here
                },
            ));
    if moved_past_ending_slope && !moving_down && movement_speed.abs() > 0.0 {
        let [x, y, z] = moved.position;
        entity.set_position([x, y + movement[1], z]);
    }
    if moved_past_ending_slope {
        entity.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: movement,
            ..EntityChange::default()
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn armor(ids: [&str; 4]) -> [String; 4] {
        ids.map(str::to_owned)
    }

    #[test]
    fn belt_contact_distinguishes_worn_boots_for_players_and_other_living_entities() {
        let bare = armor(["minecraft:air"; 4]);
        let mut boots = bare.clone();
        boots[3] = CARDBOARD_BOOTS.to_owned();
        assert!(admits_contact(true, 0, Some(&bare)));
        assert!(!admits_contact(true, ENTITY_SNEAKING, Some(&bare)));
        assert!(admits_contact(true, ENTITY_SNEAKING, Some(&boots)));
        assert!(!admits_contact(
            true,
            ENTITY_SNEAKING | ENTITY_FLYING,
            Some(&boots)
        ));
        assert!(!admits_contact(true, ENTITY_SNEAKING, None));
        assert!(admits_contact(false, 0, None));
        for id in [
            "create:copper_diving_boots",
            "create:netherite_diving_boots",
        ] {
            boots[3] = id.to_owned();
            assert!(!admits_contact(true, 0, Some(&boots)));
            assert!(!admits_contact(false, 0, Some(&boots)));
        }
        boots[3] = "moddedmc:cardboard_boots".to_owned();
        assert!(!admits_contact(true, ENTITY_SNEAKING, Some(&boots)));
    }

    #[test]
    fn sneaking_retention_requires_actual_full_cardboard_stealth() {
        let full = armor([
            "create:cardboard_helmet",
            "create:cardboard_chestplate",
            "create:cardboard_leggings",
            CARDBOARD_BOOTS,
        ]);
        assert!(stealth_retains(ENTITY_SNEAKING, Some(true), Some(&full)));
        assert!(!stealth_retains(ENTITY_SNEAKING, Some(false), Some(&full)));
        assert!(!stealth_retains(ENTITY_SNEAKING, None, Some(&full)));
        assert!(!stealth_retains(
            ENTITY_SNEAKING | ENTITY_FLYING,
            Some(true),
            Some(&full)
        ));
        let mut partial = full.clone();
        partial[0] = "minecraft:air".to_owned();
        assert!(admits_contact(true, ENTITY_SNEAKING, Some(&partial)));
        assert!(!stealth_retains(
            ENTITY_SNEAKING,
            Some(true),
            Some(&partial)
        ));
        // The release tests item class, not which particular cardboard piece
        // occupies each slot. Only the admission gate requires the actual boots.
        let mut swapped = full;
        swapped.swap(0, 3);
        assert!(!admits_contact(true, ENTITY_SNEAKING, Some(&swapped)));
        assert!(stealth_retains(ENTITY_SNEAKING, Some(true), Some(&swapped)));
    }
}
