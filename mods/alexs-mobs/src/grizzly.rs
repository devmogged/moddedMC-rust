//! Grizzly bear feeding and melee animation from the 1.22.9 release.
use super::{
    pack2::BEAR,
    pack2_items::{self as items, Held},
    random,
};
use moddedmc_api::{
    Pos, abi,
    content::World,
    entities::{self, Entity, EntityChange, EntityView},
    equipment::{self, Slot},
    interaction::{UseMob, UseResult},
    mob_ai, mobs, stacks,
};

const HONEY: &str = "alexsmobs:grizzly_honey";
const SALMON: &str = "alexsmobs:grizzly_tameables";
const FOOD: &str = "alexsmobs:grizzly_foodstuffs";
const FUR_TIMER: &str = "alexsmobs:grizzly_fur_timer";
const COMMAND: &str = "alexsmobs:grizzly_command";
const FLEEING_BEE: &str = "alexsmobs:grizzly_fleeing_bee";
const SNOW: &str = "alexsmobs:grizzly_snow";
const OWNER_DEFENSE: &str = "alexsmobs:grizzly_owner_defense";
const BREED: &str = "alexsmobs:grizzly_breedables";

#[derive(Default, serde::Serialize, serde::Deserialize)]
#[serde(default)]
struct Snow {
    snowy: bool,
    permanent: bool,
    next_check: i64,
}

impl Snow {
    fn load(mob: Entity<'_>) -> Self {
        mob.opaque_data(SNOW)
            .and_then(|bytes| serde_json::from_slice(&bytes).ok())
            .unwrap_or_default()
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        serde_json::to_vec(self).is_ok_and(|bytes| mob.set_opaque_data(SNOW, &bytes))
    }

    fn check(&mut self, snowing: bool) {
        // The release's server-side branch clears a nonpermanent coating on
        // the next check, even while it is still snowing.
        if self.snowy {
            if !self.permanent {
                self.snowy = false;
            }
        } else {
            self.snowy = snowing;
        }
    }
}

fn tick_snow(world: World<'_>, mob: Entity<'_>, view: EntityView) -> bool {
    let mut snow = Snow::load(mob);
    if let Some(now) = world.game_time()
        && (now >= snow.next_check || mob.age() == Some(1))
    {
        let [x, y, z] = view.position.map(|axis| axis.floor() as i32);
        snow.check(world.snowing_at(Pos { x, y, z }) == Some(true));
        snow.next_check = now.saturating_add(200 + random(400) as i64);
        snow.save(mob);
    }
    snow.snowy
}

fn snow_interact(
    click: &mut UseMob<'_>,
    mob: Entity<'_>,
    raw: &[u8],
    item: &str,
) -> Option<UseResult> {
    let mut snow = Snow::load(mob);
    let sound = if item == "minecraft:snow" && !snow.snowy {
        snow.snowy = true;
        snow.permanent = true;
        if !snow.save(mob) {
            return Some(UseResult::Fail);
        }
        if !click.creative {
            click.stack.shrink(1);
        }
        "minecraft:block.snow.place"
    } else if items::tagged("minecraft:shovels", item) && snow.snowy {
        let worn = if click.creative {
            None
        } else {
            Some(stacks::require().ok()?.damage(raw, 1)?)
        };
        snow.snowy = false;
        snow.permanent = false;
        if !snow.save(mob) {
            return Some(UseResult::Fail);
        }
        if let Some(worn) = worn {
            if worn.is_empty() {
                click.stack.shrink(1);
            } else {
                click.stack.write(&worn);
            }
        }
        "minecraft:block.snow.break"
    } else {
        return None;
    };
    if let Some(view) = mob.view() {
        click
            .world
            .emit_game_event("minecraft:entity_interact", view.position, Some(mob.id()));
    }
    super::desert::mob_sound(click.world, mob, sound, 1.);
    Some(UseResult::Success)
}

fn valid_target(
    world: World<'_>,
    mob: Entity<'_>,
    id: i32,
    mobs: mobs::Mobs,
    entities: entities::Entities,
) -> bool {
    entities.with_entity(world, id, |other| can_target(mob, other, mobs)) == Some(true)
}

fn can_target(mob: Entity<'_>, other: Entity<'_>, mobs: mobs::Mobs) -> bool {
    other.is_attackable() == Some(true)
        && other.flags() & entities::ENTITY_ALIVE != 0
        && !mobs.allied(mob, other)
        && !matches!(mobs.game_mode(other), Some(1 | 3))
}

fn owner_defense(
    world: World<'_>,
    mob: Entity<'_>,
    owner: [u8; 16],
    mobs: mobs::Mobs,
    entities: entities::Entities,
) -> Option<i32> {
    let events = entities.with_entity(world, mobs.by_uuid(world, &owner)?, |player| {
        [mobs.last_hurt_by_mob(player), mobs.last_hurt_mob(player)]
    })?;
    let mut seen = mob
        .opaque_data(OWNER_DEFENSE)
        .and_then(|bytes| serde_json::from_slice::<[i64; 2]>(&bytes).ok())
        .unwrap_or([-1; 2]);
    for (index, event) in events.into_iter().enumerate() {
        if let Some((id, timestamp)) = event
            && timestamp != seen[index]
            && valid_target(world, mob, id, mobs, entities)
        {
            seen[index] = timestamp;
            if let Ok(bytes) = serde_json::to_vec(&seen) {
                mob.set_opaque_data(OWNER_DEFENSE, &bytes);
            }
            return Some(id);
        }
    }
    None
}

fn flee_bees(world: World<'_>, bear: Entity<'_>, view: EntityView) -> bool {
    let (Ok(mobs), Ok(entities), Ok(ai)) =
        (mobs::require(), entities::require(), mob_ai::require())
    else {
        return false;
    };
    if let Some(bee) = bear
        .opaque_data(FLEEING_BEE)
        .and_then(|bytes| bytes.try_into().ok())
    {
        if ai.navigating(bear)
            && mobs.by_uuid(world, &bee).is_some_and(|id| {
                entities.with_entity(world, id, |bee| mobs.native_angry(bee) == Some(true))
                    == Some(true)
            })
        {
            return true;
        }
        ai.stop(bear);
        bear.set_opaque_data(FLEEING_BEE, &[]);
    }
    if !bear.age().is_some_and(|age| age % 3 == 0) {
        return false;
    }
    let radius = [14., 8., 14.];
    let min = std::array::from_fn(|i| view.position[i] - radius[i]);
    let max = std::array::from_fn(|i| view.position[i] + radius[i]);
    let threat = entities
        .entities_matching(
            world,
            min,
            max,
            bear.id(),
            moddedmc_api::entities::ENTITY_HANGING | moddedmc_api::entities::ENTITY_PUSH_IGNORED,
        )
        .into_iter()
        .find_map(|id| {
            entities
                .with_entity(world, id, |bee| {
                    if bee.registry_id() != "minecraft:bee"
                        || bee.flags() & entities::ENTITY_ALIVE == 0
                        || mobs.native_angry(bee) != Some(true)
                        || mobs.allied(bear, bee)
                        || !ai.can_see(bear, bee)
                    {
                        return None;
                    }
                    Some((mobs.uuid(bee)?, bee.view()?.position))
                })
                .flatten()
        });
    let Some((bee, origin)) = threat else {
        return false;
    };
    let Some(away) = ai.sample_land_pos(bear, 16, 7, Some(origin)) else {
        return false;
    };
    if items::distance(origin, away) < items::distance(origin, view.position)
        || ai.navigation_reaches(bear, away, 0.) != Some(true)
        || !ai.walk_to(bear, away, 0.7)
    {
        return false;
    }
    bear.set_opaque_data(FLEEING_BEE, &bee)
}

fn command(mob: Entity<'_>) -> u8 {
    mob.opaque_data(COMMAND)
        .and_then(|bytes| bytes.first().copied())
        .filter(|command| *command < 3)
        .unwrap_or_default()
}

pub(super) fn interact(click: &mut UseMob<'_>) -> UseResult {
    let (Some(mob), Some(player), Ok(mobs)) = (click.mob, click.player, mobs::require()) else {
        return UseResult::Pass;
    };
    let raw = click.stack.read().unwrap_or_default();
    let item = items::item(&raw).unwrap_or_default();
    if let Some(result) = snow_interact(click, mob, &raw, &item) {
        return result;
    }
    let Some(owner) = Held::load(mob).owner else {
        return UseResult::Pass;
    };
    if items::tagged(BREED, &item) {
        return if mobs.feed_breeding(mob, player, &mut click.stack) {
            UseResult::Success
        } else {
            UseResult::Pass
        };
    }
    if mobs.uuid(player) != Some(owner) || item == "minecraft:name_tag" {
        return UseResult::Pass;
    }
    if !click.sneaking && mobs.age(mob).is_some_and(|age| age >= 0) {
        if mobs.passengers(mob).is_empty() && player.start_riding(mob.id(), true) {
            return UseResult::Success;
        }
        return UseResult::Pass;
    }
    let next = (command(mob) + 1) % 3;
    if !mob.set_opaque_data(COMMAND, &[next]) {
        return UseResult::Fail;
    }
    mobs.update_native_pet(mob, owner, next == 2);
    if let Some(player) = player.as_player() {
        player.action_bar(["Wandering", "Following", "Sitting"][usize::from(next)]);
    }
    UseResult::Success
}

fn ridden(
    world: World<'_>,
    mob: Entity<'_>,
    rider: Entity<'_>,
    view: EntityView,
    mobs: mobs::Mobs,
    ai: mob_ai::MobAi,
) -> Option<i32> {
    let input = mobs.player_input(rider).unwrap_or_default();
    let axis = |positive, negative| {
        f64::from(i32::from(input & positive != 0) - i32::from(input & negative != 0))
    };
    let forward = axis(abi::PLAYER_INPUT_FORWARD, abi::PLAYER_INPUT_BACKWARD);
    let side = axis(abi::PLAYER_INPUT_LEFT, abi::PLAYER_INPUT_RIGHT);
    ai.stop(mob);
    let rider_view = rider.view()?;
    ai.set_sprinting(mob, forward != 0.);
    if forward != 0. || side != 0. {
        let (sin, cos) = f64::from(rider_view.yaw).to_radians().sin_cos();
        let speed = mob
            .attribute_value("minecraft:movement_speed")
            .unwrap_or(0.25);
        let forward = forward * if forward < 0. { 0.25 } else { 0.5 };
        let side = if forward == 0. { 0. } else { side * 0.25 };
        mob.set_step_height(1.);
        mob.set_pitch(rider_view.pitch * 0.25);
        mob.change(&EntityChange {
            mask: entities::SET_YAW
                | entities::SET_HEAD_YAW
                | entities::SET_BODY_YAW
                | entities::SET_MOTION,
            yaw: rider_view.yaw,
            head_yaw: rider_view.yaw,
            body_yaw: rider_view.yaw,
            motion: [
                (side * cos - forward * sin) * speed,
                view.motion[1],
                (side * sin + forward * cos) * speed,
            ],
            ..Default::default()
        });
    }
    let entities = entities::require().ok()?;
    let (target, _) = mobs.last_hurt_mob(rider)?;
    entities
        .with_entity(world, target, |victim| {
            victim.id() != mob.id()
                && victim.is_attackable() == Some(true)
                && victim.flags() & entities::ENTITY_ALIVE != 0
                && !mobs.allied(mob, victim)
                && victim.view().is_some_and(|victim| {
                    items::distance(view.position, victim.position)
                        < mob.body().map_or(1.4, |body| body.max[0] - body.min[0]) + 3.
                })
        })
        .filter(|&admitted| admitted)
        .map(|_| target)
}
fn fur_tick(remaining: u32, adult_pet: bool) -> (u32, bool) {
    if adult_pet {
        (remaining.saturating_sub(1), remaining == 1)
    } else {
        (remaining, false)
    }
}

fn tick_fur(world: World<'_>, mob: Entity<'_>, adult_pet: bool, position: [f64; 3]) {
    if !adult_pet {
        return;
    }
    let remaining = mob
        .data(FUR_TIMER)
        .and_then(|bytes| fastnbt::from_bytes::<super::MobNbt>(&bytes).ok())
        .and_then(|mut state| match state.remove("ticks") {
            Some(fastnbt::Value::Int(ticks)) if ticks > 0 => Some(ticks as u32),
            _ => None,
        })
        .unwrap_or_else(|| 24000 + random(24000) as u32);
    let (next, shed) = fur_tick(remaining, adult_pet);
    let next = if shed {
        24000 + random(24000) as u32
    } else {
        next
    };
    let state = super::MobNbt::from([("ticks".into(), fastnbt::Value::Int(next as i32))]);
    if let Ok(state) = fastnbt::to_bytes(&state)
        && mob.set_data(FUR_TIMER, &state)
        && shed
    {
        let nbt = super::MobNbt::from([
            (
                "id".into(),
                fastnbt::Value::String("alexsmobs:bear_fur".into()),
            ),
            ("count".into(), fastnbt::Value::Int(1)),
        ]);
        if let (Ok(stacks), Ok(bytes)) = (stacks::require(), fastnbt::to_bytes(&nbt)) {
            stacks.spawn(world, position, [0.; 3], &bytes);
        }
    }
}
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
    let previous_owner = s.owner;
    if let Some(owner) = s.owner {
        mobs.update_native_pet(mob, owner, command(mob) == 2);
    }
    let previous_hand = s.stack.clone();
    let command = command(mob);
    let snowy = tick_snow(world, mob, view);
    let rider = mobs.passengers(mob).into_iter().find(|&id| {
        entities.with_entity(world, id, |rider| {
            rider.as_player().is_some() && mobs.uuid(rider) == s.owner
        }) == Some(true)
    });
    tick_fur(
        world,
        mob,
        s.owner.is_some()
            && mob.flags() & entities::ENTITY_ALIVE != 0
            && mobs.age(mob).is_some_and(|age| age >= 0),
        view.position,
    );
    let honeyed_at_pickup = s.timer > 0;
    s.timer = (s.timer - 1).max(0);
    let mut target = ai
        .target(mob)
        .filter(|&id| valid_target(world, mob, id, mobs, entities));
    if mobs.age(mob).is_some_and(|age| age < 0) {
        target = None
    } else if target.is_none() {
        target = s
            .owner
            .and_then(|owner| owner_defense(world, mob, owner, mobs, entities))
            .or_else(|| {
                ai.last_hurt_by(mob)
                    .filter(|&(id, hit)| {
                        mob.age().is_some_and(|age| age.saturating_sub(hit) < 100)
                            && valid_target(world, mob, id, mobs, entities)
                    })
                    .map(|p| p.0)
            });
        if target.is_none() && s.owner.is_none() && s.timer == 0 && random(3) == 0 {
            target = items::nearest(world, mob, 5., |e| {
                e.registry_id() == "minecraft:player"
                    && !matches!(mobs.game_mode(e), Some(1 | 3))
                    && e.is_attackable() == Some(true)
            })
            .map(|p| p.0);
        }
        if target.is_none() && s.owner.is_none() && random(10) == 0 {
            target = items::nearest(world, mob, 16., |other| {
                matches!(other.registry_id(), "minecraft:fox" | "minecraft:wolf")
                    && can_target(mob, other, mobs)
                    && ai.can_see(mob, other)
            })
            .map(|p| p.0);
        }
    }
    if s.timer > 0
        && target.is_some_and(|id| {
            entities
                .with_entity(world, id, |e| e.registry_id() == "minecraft:player")
                .unwrap_or(false)
        })
    {
        target = None;
    }
    if let Some(rider) = rider {
        target = entities
            .with_entity(world, rider, |rider| {
                ridden(world, mob, rider, view, mobs, ai)
            })
            .flatten();
    }
    if target != ai.target(mob) {
        ai.set_target(world, mob, target);
    }
    let mut raiding = false;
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
            if rider.is_none() && command != 2 {
                ai.look_at(mob, v.position);
                ai.walk_to(mob, v.position, 1.25);
            }
            if s.animation == 0 && (rider.is_some() || d * d <= 3. + width) {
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
                    if matches!(s.animation, 2 | 3) {
                        let offset = if s.animation == 2 { 90. } else { -90. };
                        let (sin, cos) = (f64::from(view.yaw) + offset).to_radians().sin_cos();
                        mobs.projectile_knockback(e, 0.5, [-sin, cos], None);
                    }
                }
                if s.anim_tick >= duration(s.animation) {
                    s.animation = 0;
                    s.anim_tick = 0;
                }
            }
        });
    } else {
        s.animation = 0;
        if rider.is_some() || command == 2 {
            ai.stop(mob);
        } else if command == 1 && items::follow(world, mob, s.owner, 5.) {
            s.rest = 0;
        } else if s.rest > 0 {
            if s.owner.is_none() && flee_bees(world, mob, view) {
                s.rest = 0;
            } else {
                s.rest -= 1;
                ai.stop(mob);
            }
        } else if random(1500) == 0 {
            s.rest = 300 + random(250) as i32;
        } else if items::pickup(world, mob, &mut s, 16., 1.6, |id| items::tagged(FOOD, id)) {
            if !s.stack.is_empty() {
                let tameable = s.item().is_some_and(|id| items::tagged(SALMON, &id));
                remember_salmon_thrower(&mut s, honeyed_at_pickup, tameable);
            }
        } else if let Some(standing) = super::grizzly_hive::tick(world, mob, view) {
            raiding = true;
            s.animation = i32::from(standing);
        } else if s.owner.is_none() && flee_bees(world, mob, view) {
            s.rest = 0;
        } else if random(120) == 0 {
            let p = [
                view.position[0] + random(15) as f64 - 7.,
                view.position[1],
                view.position[2] + random(15) as f64 - 7.,
            ];
            ai.walk_to(mob, p, 0.75);
        }
    }
    if !raiding {
        super::grizzly_hive::stop(mob);
    }
    if let Ok(p) = mobs::require_presentation() {
        p.set(
            world,
            mob,
            if s.animation != 0 {
                "standing"
            } else if !s.stack.is_empty() {
                "eating"
            } else if s.rest > 0 || command == 2 {
                "sitting"
            } else {
                ""
            },
            match (snowy, s.timer > 0) {
                (true, true) => "snowy_honeyed",
                (true, false) => "snowy",
                (false, true) => "honeyed",
                _ => "",
            },
        );
    }
    if s.save(mob) {
        if let Some(owner) = s.owner {
            mobs.update_native_pet(mob, owner, command == 2 && rider.is_none());
        }
        if previous_owner.is_none()
            && let Some(owner) = s.owner
        {
            super::advancements::award_owner(world, owner, "alexsmobs:alexsmobs/tame_grizzly_bear");
        }
        if (s.stack != previous_hand || (!s.stack.is_empty() && mob.age() == Some(1)))
            && let Ok(equipment) = equipment::require()
        {
            equipment.set_living_equipment(
                mob,
                Slot::MainHand,
                (!s.stack.is_empty()).then_some(s.stack.as_slice()),
                false,
            );
        }
    }
}
pub(super) fn travel(mob: Entity<'_>) -> Option<[f64; 3]> {
    let s = Held::load(mob);
    let riding = mobs::require().is_ok_and(|mobs| !mobs.passengers(mob).is_empty());
    (!riding && (s.rest > 0 || !s.stack.is_empty() || command(mob) == 2)).then_some([0.; 3])
}
pub(super) fn register(
    reg: &mut moddedmc_api::Registry<'_>,
) -> Result<(), moddedmc_api::RegistrationError> {
    items::register_lifecycle(reg, BEAR)?;
    mobs::require()
        .map_err(|_| moddedmc_api::RegistrationError::InvalidDefinition)?
        .add_breeding_goal(reg, BEAR, 6, 1.)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_adult_pets_shed_fur_when_the_timer_expires() {
        assert_eq!(fur_tick(1, false), (1, false));
        assert_eq!(fur_tick(2, true), (1, false));
        assert_eq!(fur_tick(1, true), (0, true));
    }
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

    #[test]
    fn permanent_snow_survives_periodic_server_checks() {
        let mut snow = Snow::default();
        snow.check(true);
        assert!(snow.snowy);
        snow.check(true);
        assert!(!snow.snowy);
        snow.snowy = true;
        snow.permanent = true;
        snow.check(false);
        assert!(snow.snowy);
    }
}
