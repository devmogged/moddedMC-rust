//! Crow food retrieval, taming and hay-bale home behaviour.
use super::{
    MobNbt,
    pack2::CROW,
    pack2_items::{self as items, Held},
    random,
};
use fastnbt::Value;
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, World},
    entities::{self, Entity, EntityChange, EntityView},
    interaction::{UseMob, UseResult},
    mob_ai, mobs, stacks, tags,
};

const FOLLOW: &str = "alexsmobs:crow_follow";

fn orbit_position(owner: [f64; 3], tick: u8, radius: f64, clockwise: bool) -> [f64; 3] {
    let offset = if clockwise { -8. } else { 8. } * f64::from(tick);
    let (sin, cos) = offset.to_radians().sin_cos();
    [owner[0] + radius * sin, owner[1], owner[2] + radius * cos]
}

fn fly_toward(mob: Entity<'_>, view: EntityView, target: [f64; 3], speed: f64) {
    let distance = items::distance(view.position, target);
    let mean_size = mob.body().map_or(0.5, |body| {
        (0..3).map(|i| body.max[i] - body.min[i]).sum::<f64>() / 3.
    });
    if distance < mean_size || distance == 0. {
        mob.change(&EntityChange {
            mask: entities::SET_MOTION,
            motion: view.motion.map(|component| component * 0.5),
            ..Default::default()
        });
    } else {
        let motion = std::array::from_fn(|i| {
            view.motion[i] + (target[i] - view.position[i]) * speed * 0.7 * 0.05 / distance
        });
        let yaw = -motion[0].atan2(motion[2]).to_degrees() as f32;
        mob.change(&EntityChange {
            mask: entities::SET_MOTION | entities::SET_YAW | entities::SET_BODY_YAW,
            motion,
            yaw,
            body_yaw: yaw,
            ..Default::default()
        });
    }
}

fn follow_owner(world: World<'_>, mob: Entity<'_>, view: EntityView, state: &Held) -> bool {
    let (Ok(m), Ok(es), Ok(ai), Some(owner)) = (
        mobs::require(),
        entities::require(),
        mob_ai::require(),
        state.owner,
    ) else {
        return false;
    };
    if mob.vehicle().is_some() || ai.target(mob).is_some() || m.is_in_love(mob) == Some(true) {
        return false;
    }
    let Some(owner_id) = m.by_uuid(world, &owner) else {
        return false;
    };
    es.with_entity(world, owner_id, |owner| {
        let Some(view_owner) = owner.view() else {
            return false;
        };
        if m.game_mode(owner) == Some(3) || owner.flags() & entities::ENTITY_ALIVE == 0 {
            return false;
        }
        let saved = mob.data(FOLLOW);
        let distance = items::distance(view.position, view_owner.position);
        if saved.as_ref().is_none_or(Vec::is_empty) && distance < 4. {
            return false;
        }
        let [phase, radius, clockwise] = saved
            .and_then(|bytes| <[u8; 3]>::try_from(bytes).ok())
            .unwrap_or_else(|| [0, random(200) as u8, random(2) as u8]);
        let eye = owner.eye_height().unwrap_or(1.62) + 0.2;
        let mut target = view_owner.position;
        let speed = if distance >= 12. {
            if phase.is_multiple_of(10) {
                try_follow_teleport(world, mob, view_owner.position, es);
            }
            1.
        } else {
            let point =
                orbit_position(target, phase, 1. + f64::from(radius) * 0.01, clockwise != 0);
            let block = Pos {
                x: point[0].floor() as i32,
                y: point[1].floor() as i32,
                z: point[2].floor() as i32,
            };
            if world.block_solid(block) == Some(false) {
                target = point;
            }
            0.7
        };
        target[1] += eye;
        let mut owner_eye = view_owner.position;
        owner_eye[1] += eye;
        ai.stop(mob);
        ai.look_at(mob, owner_eye);
        m.set_no_gravity(mob, true);
        fly_toward(mob, mob.view().unwrap_or(view), target, speed);
        mob.set_data(FOLLOW, &[phase.wrapping_add(1) % 90, radius, clockwise]);
        true
    })
    .unwrap_or(false)
}

fn try_follow_teleport(
    world: World<'_>,
    mob: Entity<'_>,
    owner: [f64; 3],
    entities: entities::Entities,
) {
    for _ in 0..10 {
        let point = [
            owner[0].floor() + random(7) as f64 - 2.5,
            owner[1].floor() + random(3) as f64 - 1.,
            owner[2].floor() + random(7) as f64 - 2.5,
        ];
        if (point[0] - owner[0]).abs() < 2. && (point[2] - owner[2]).abs() < 2. {
            continue;
        }
        let floor = Pos {
            x: point[0].floor() as i32,
            y: point[1] as i32 - 1,
            z: point[2].floor() as i32,
        };
        if world.face_sturdy(floor, 1) && entities.mob_spawn_clear(world, CROW, point) {
            mob.set_position(point);
            return;
        }
    }
}

fn food_with(
    stack: &[u8],
    edible: impl FnOnce(&[u8]) -> bool,
    tagged: impl FnOnce(&str) -> bool,
) -> bool {
    edible(stack) || items::item(stack).is_some_and(|id| tagged(&id))
}
fn food(stack: &[u8]) -> bool {
    food_with(
        stack,
        |b| stacks::require_inspection().is_ok_and(|i| i.food(b).is_some()),
        |id| items::tagged("alexsmobs:crow_foodstuffs", id),
    )
}
fn may_pick_up(owned: bool, stack: &[u8]) -> bool {
    owned || food(stack)
}
fn eat_due(ticks: i32, owned: bool, wounded: bool) -> bool {
    ticks > 60 && (!owned || wounded)
}
fn home(world: World<'_>, pos: Pos) -> bool {
    let (Ok(c), Ok(t)) = (content::require(), tags::require()) else {
        return false;
    };
    let mut state = [0];
    world.read(&[pos], &mut state)
        && c.describe_state(state[0]).is_some_and(|s| {
            t.contains(
                "block",
                "alexsmobs:crow_home_blocks",
                s.split('[').next().unwrap_or(&s),
            )
        })
}
fn perch_position(p: Pos) -> [f64; 3] {
    [p.x as f64 + 0.5, p.y as f64 + 1., p.z as f64 + 0.5]
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Some(view)) = (mobs::require(), mob_ai::require(), mob.view()) else {
        return;
    };
    let mut s = Held::load(mob);
    if !s.stack.is_empty() {
        s.ticks = s.ticks.saturating_add(1);
        if eat_due(
            s.ticks,
            s.owner.is_some(),
            mobs.health(mob).is_some_and(|(h, m)| h < m),
        ) && food(&s.stack)
        {
            mobs.heal(mob, 4.);
            super::desert::mob_sound(world, mob, "minecraft:entity.parrot.eat", 1.);
            if s.owner.is_none()
                && s.item()
                    .is_some_and(|id| items::tagged("alexsmobs:crow_tameables", &id))
            {
                items::tame(world, mob, &mut s, random(10) < 3);
                if s.owner.is_some() {
                    s.rest = 1;
                }
            }
            items::finish_food(world, mob, &mut s);
        }
    }
    if s.owner.is_some() {
        s.timer = (s.timer + 1) % 50;
        if s.timer == 0 {
            let p = Pos {
                x: view.position[0].floor() as i32,
                y: view.position[1].floor() as i32 - 1,
                z: view.position[2].floor() as i32,
            };
            if home(world, p) {
                s.perch = Some(p);
                mobs.heal(mob, 1.);
            } else if s.perch.is_some_and(|p| !home(world, p)) {
                s.perch = None;
            }
        }
    }
    let owned = s.owner.is_some();
    let mut flying = false;
    if s.rest == 2 {
        ai.stop(mob);
    } else if s.stack.is_empty()
        && items::pickup_stack(world, mob, &mut s, 16., 1., |b| may_pick_up(owned, b))
    {
    } else if s.rest == 1 && follow_owner(world, mob, view, &s) {
        flying = true;
    } else if s.rest == 3
        && let Some(p) = s.perch
    {
        let dest = perch_position(p);
        if items::distance(view.position, dest) > 1. {
            ai.walk_to(mob, dest, 1.);
        } else {
            ai.stop(mob);
        }
    } else if random(120) == 0 {
        ai.walk_to(
            mob,
            [
                view.position[0] + random(15) as f64 - 7.,
                view.position[1],
                view.position[2] + random(15) as f64 - 7.,
            ],
            1.,
        );
    }
    if !flying && mob.data(FOLLOW).is_some_and(|saved| !saved.is_empty()) {
        mob.set_data(FOLLOW, &[]);
        mobs.set_no_gravity(mob, false);
    }
    if let Ok(p) = mobs::require_presentation() {
        let pose = if s.rest == 2 {
            "sitting"
        } else if flying {
            "flying"
        } else {
            ""
        };
        p.set(world, mob, pose, "");
    }
    s.save(mob);
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    (Held::load(mob).rest == 2).then_some([0.; 3])
}
pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs), Ok(stacks)) =
        (click.mob, click.player, mobs::require(), stacks::require())
    else {
        return UseResult::Pass;
    };
    let mut s = Held::load(mob);
    if !s.stack.is_empty() {
        let Some(v) = mob.view() else {
            return UseResult::Fail;
        };
        if stacks
            .spawn(click.world, v.position, [0.; 3], &s.stack)
            .is_none()
        {
            return UseResult::Fail;
        }
        s.clear();
        s.save(mob);
        return UseResult::Success;
    }
    if s.owner.is_none() || s.owner != mobs.uuid(player) {
        return UseResult::Pass;
    }
    let raw_stack = click.stack.read();
    let stack = raw_stack
        .as_deref()
        .and_then(|b| fastnbt::from_bytes::<MobNbt>(b).ok());
    let id = stack.as_ref().and_then(|b| match b.get("id") {
        Some(Value::String(s)) => Some(s.as_str()),
        _ => None,
    });
    if id == Some("minecraft:name_tag") {
        return UseResult::Pass;
    }
    if id.is_some_and(|id| items::tagged("alexsmobs:crow_breedables", id)) {
        return if mobs.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Fail
        };
    }
    s.rest = (s.rest + 1) % 4;
    if raw_stack.as_deref().is_some_and(food)
        && let Some(mut stack) = stack
    {
        stack.insert("count".into(), Value::Int(1));
        let Ok(single) = fastnbt::to_bytes(&stack) else {
            return UseResult::Fail;
        };
        s.stack = single;
        s.ticks = 0;
        if !s.save(mob) {
            return UseResult::Fail;
        }
        click.stack.shrink(1);
    } else if !s.save(mob) {
        return UseResult::Fail;
    }
    UseResult::Success
}
pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items::register_lifecycle(reg, CROW)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn crow_recognizes_native_food_components_and_tagged_food() {
        let stack = |id: &str| {
            fastnbt::to_bytes(&MobNbt::from([
                ("id".into(), Value::String(id.into())),
                ("count".into(), Value::Int(1)),
            ]))
            .unwrap()
        };
        let custom = stack("example:custom_food");
        let edible = |b: &[u8]| b == custom.as_slice();
        let tagged = |id: &str| id == "minecraft:pumpkin_seeds";
        assert!(food_with(&custom, edible, tagged));
        assert!(food_with(&stack("minecraft:pumpkin_seeds"), edible, tagged));
        let diamond = stack("minecraft:diamond");
        assert!(!food_with(&diamond, edible, tagged));
        assert!(may_pick_up(true, &diamond));
    }
    #[test]
    fn source_meal_window_and_healing_gate() {
        assert!(!eat_due(60, false, false));
        assert!(eat_due(61, false, false));
        assert!(!eat_due(61, true, false));
        assert!(eat_due(61, true, true));
    }
}
