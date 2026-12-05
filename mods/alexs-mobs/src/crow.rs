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
    entities::Entity,
    interaction::{UseMob, UseResult},
    mob_ai, mobs, stacks, tags,
};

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
    if s.rest == 2 {
        ai.stop(mob);
    } else if (s.stack.is_empty()
        && items::pickup_stack(world, mob, &mut s, 16., 1., |b| may_pick_up(owned, b)))
        || (s.rest == 1 && items::follow(world, mob, s.owner, 4.))
    {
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
    if let Ok(p) = mobs::require_presentation() {
        p.set(world, mob, if s.rest == 2 { "sitting" } else { "" }, "");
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
