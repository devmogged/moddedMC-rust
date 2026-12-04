//! Grizzly bear feeding and melee animation from the 1.22.9 release.
use super::{
    pack2::BEAR,
    pack2_items::{self as items, Held},
    random,
};
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mob_ai, mobs,
};

const HONEY: &str = "alexsmobs:grizzly_honey";
const SALMON: &str = "alexsmobs:grizzly_tameables";
const FOOD: &str = "alexsmobs:grizzly_foodstuffs";
fn attack_damage(animation: i32, tick: i32) -> bool {
    match animation {
        1 => tick > 3 && tick < 20 && tick % 5 == 0,
        2 | 3 => tick == 7,
        _ => false,
    }
}
fn duration(animation: i32) -> i32 {
    if animation == 3 { 15 } else { 20 }
}
fn remember_salmon_thrower(state: &mut Held, honeyed: bool, tameable: bool) {
    if !honeyed || !tameable {
        state.thrower = None;
    }
}
pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let (Ok(mobs), Ok(ai), Ok(entities), Some(view)) = (
        mobs::require(),
        mob_ai::require(),
        entities::require(),
        mob.view(),
    ) else {
        return;
    };
    let mut s = Held::load(mob);
    let honeyed_at_pickup = s.timer > 0;
    s.timer = (s.timer - 1).max(0);
    let mut target = ai.target(mob).filter(|&id| {
        entities
            .with_entity(world, id, |e| {
                e.is_attackable() == Some(true)
                    && e.flags() & entities::ENTITY_ALIVE != 0
                    && s.owner != mobs.uuid(e)
                    && !matches!(mobs.game_mode(e), Some(1 | 3))
            })
            .unwrap_or(false)
    });
    if mobs.age(mob).is_some_and(|age| age < 0) {
        target = None
    } else if target.is_none() {
        target = ai
            .last_hurt_by(mob)
            .filter(|&(_, hit)| mob.age().is_some_and(|age| age.saturating_sub(hit) < 100))
            .map(|p| p.0);
        if target.is_none() && s.owner.is_none() && s.timer == 0 && random(3) == 0 {
            target = items::nearest(world, mob, 5., |e| {
                e.type_id() == "minecraft:player"
                    && !matches!(mobs.game_mode(e), Some(1 | 3))
                    && e.is_attackable() == Some(true)
            })
            .map(|p| p.0);
        }
    }
    if s.timer > 0
        && target.is_some_and(|id| {
            entities
                .with_entity(world, id, |e| e.type_id() == "minecraft:player")
                .unwrap_or(false)
        })
    {
        target = None;
    }
    if target != ai.target(mob) {
        ai.set_target(world, mob, target);
    }
    if !s.stack.is_empty() {
        ai.stop(mob);
        s.ticks += 1;
        s.rest = 1;
        s.animation = 0;
        if s.ticks % 5 == 0 {
            super::desert::mob_sound(world, mob, "minecraft:entity.generic.eat", 1.);
        }
        if s.ticks > 100 {
            let id = s.item().unwrap_or_default();
            if items::tagged(HONEY, &id) {
                s.timer = 700;
                mobs.heal(mob, 10.);
            } else {
                mobs.heal(mob, 4.);
            }
            if items::tagged(SALMON, &id) && s.owner.is_none() && s.thrower.is_some() {
                items::tame(world, mob, &mut s, random(10) < 3);
            }
            items::finish_food(world, mob, &mut s);
        }
    } else if let Some(id) = target {
        s.rest = 0;
        entities.with_entity(world, id, |e| {
            let Some(v) = e.view() else { return };
            let d = items::distance(view.position, v.position);
            let width = e.body().map_or(0.6, |b| b.max[0] - b.min[0]);
            ai.look_at(mob, v.position);
            ai.walk_to(mob, v.position, 1.25);
            if s.animation == 0 && d * d <= 3. + width {
                s.animation = if random(2) == 0 {
                    1
                } else {
                    2 + random(2) as i32
                };
                s.anim_tick = 0;
            }
            if s.animation != 0 {
                s.anim_tick += 1;
                if d < width + mob.body().map_or(1.4, |b| b.max[0] - b.min[0]) + 2.5
                    && attack_damage(s.animation, s.anim_tick)
                {
                    ai.attack(
                        world,
                        mob,
                        id,
                        mob.attribute_value("minecraft:attack_damage").unwrap_or(8.) as f32,
                    );
                }
                if s.anim_tick >= duration(s.animation) {
                    s.animation = 0;
                    s.anim_tick = 0;
                }
            }
        });
    } else {
        s.animation = 0;
        if s.rest > 0 {
            s.rest -= 1;
            ai.stop(mob);
        } else if random(1500) == 0 {
            s.rest = 300 + random(250) as i32;
        } else if items::pickup(world, mob, &mut s, 16., 1.6, |id| items::tagged(FOOD, id)) {
            if !s.stack.is_empty() {
                let tameable = s.item().is_some_and(|id| items::tagged(SALMON, &id));
                remember_salmon_thrower(&mut s, honeyed_at_pickup, tameable);
            }
        } else if !items::follow(world, mob, s.owner, 5.) && random(120) == 0 {
            let p = [
                view.position[0] + random(15) as f64 - 7.,
                view.position[1],
                view.position[2] + random(15) as f64 - 7.,
            ];
            ai.walk_to(mob, p, 0.75);
        }
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.animation != 0 {
                "standing"
            } else if !s.stack.is_empty() {
                "eating"
            } else if s.rest > 0 {
                "sitting"
            } else {
                ""
            },
            if s.timer > 0 { "honeyed" } else { "" },
        );
    }
    s.save(mob);
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let s = Held::load(mob);
    (s.rest > 0 || !s.stack.is_empty()).then_some([0.; 3])
}
pub(super) fn register(
    reg: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    items::register_lifecycle(reg, BEAR)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn salmon_thrower_is_latched_at_honeyed_pickup() {
        let thrower = Some([1; 16]);
        let mut state = Held {
            thrower,
            timer: 1,
            ..Held::default()
        };
        remember_salmon_thrower(&mut state, true, true);
        state.timer = 0;
        assert_eq!(state.thrower, thrower);
        remember_salmon_thrower(&mut state, false, true);
        assert_eq!(state.thrower, None);
        state.thrower = thrower;
        remember_salmon_thrower(&mut state, true, false);
        assert_eq!(state.thrower, None);
    }
    #[test]
    fn maul_and_swipe_have_distinct_source_hit_windows() {
        assert_eq!(
            (0..20).filter(|&t| attack_damage(1, t)).collect::<Vec<_>>(),
            [5, 10, 15]
        );
        assert_eq!(
            (0..20).filter(|&t| attack_damage(2, t)).collect::<Vec<_>>(),
            [7]
        );
        assert_eq!(duration(3), 15);
    }
}
