//! Feeding, taming and owner commands for Alex's Caves animals.

use moddedmc_api::{
    Pos, RegistrationError, Registry, abi,
    content::World,
    effects,
    entities::{self, Entity},
    interaction::{self, UseMob, UseResult},
    mob_ai::{self, StatefulGoal},
    mobs::{self, Mobs},
};

use crate::{cave_eggs, dinosaur_breeding::distance, release_diets};

const COMMAND: &str = "alexscaves:dinosaur_command";
const STAY: u8 = 1;
const FOLLOW: u8 = 2;

fn current(mob: Entity<'_>) -> u8 {
    mob.opaque_data(COMMAND)
        .and_then(|data| data.first().copied())
        .unwrap_or_default()
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let hook = interaction::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for kind in cave_eggs::species().chain(["alexscaves:raycat", "alexscaves:candicorn"]) {
        hook.on_use_mob(registry, kind, crate::mob_catalog::interact)?;
    }
    Ok(())
}

#[derive(serde::Deserialize)]
struct Held {
    id: String,
}

pub(crate) fn feed(ctx: &mut UseMob<'_>) -> UseResult {
    let (Ok(mobs), Some(mob), Some(player)) = (mobs::require(), ctx.mob, ctx.player) else {
        return UseResult::Pass;
    };
    let Some(kind) = mobs.kind(mob) else {
        return UseResult::Pass;
    };
    let item = ctx
        .stack
        .read()
        .and_then(|s| fastnbt::from_bytes::<Held>(&s).ok());
    let id = item.as_ref().map_or("", |item| item.id.as_str());
    let owner = mobs.pet_owner(mob);
    // Wild raycats tame on the same fish that tamed ones use to breed.
    let taming = match (kind, id) {
        (
            "alexscaves:subterranodon",
            "alexscaves:trilocaris_tail" | "alexscaves:cooked_trilocaris_tail",
        ) => Some(3),
        _ => release_diets::taming_bound(kind, id),
    };
    if owner.is_none()
        && let Some(bound) = taming
        && let Some(uuid) = mobs.uuid(player)
    {
        if !ctx.creative {
            ctx.stack.shrink(1);
        }
        eat_sound(ctx.world, mob, kind);
        let tame =
            ctx.world.random_int(bound) == Some(0) && mobs.update_native_pet(mob, uuid, false);
        if tame || kind == "alexscaves:subterranodon" {
            mobs.make_persistent(mob);
        }
        mobs.tame_effect(ctx.world, mob, tame);
        return UseResult::Success;
    }
    if release_diets::matches_food(kind, id, owner.is_some()) {
        if mobs.feed_breeding(mob, player, &mut ctx.stack) {
            eat_sound(ctx.world, mob, kind);
            mobs.make_persistent(mob);
            return UseResult::Success;
        }
        return UseResult::Fail;
    }
    if kind == "alexscaves:candicorn"
        && let Some(result) = crate::candicorn::interact_tack(ctx, mob, player, id, owner)
    {
        return result;
    }
    if let Some(owner) = owner
        && mobs.uuid(player) == Some(owner)
        && command(mobs, mob, player, owner, ctx.sneaking)
    {
        return UseResult::Success;
    }
    // Do not let a carrier tame, feed, mount or change sitting state independently.
    if matches!(
        kind,
        "alexscaves:vallumraptor" | "alexscaves:raycat" | "alexscaves:candicorn"
    ) {
        return UseResult::Fail;
    }
    UseResult::Pass
}

fn eat_sound(world: World<'_>, mob: Entity<'_>, kind: &str) {
    if kind == "alexscaves:raycat"
        && let (Ok(fx), Some(view)) = (effects::require(), mob.view())
    {
        fx.play_sound(
            world,
            view.position,
            "alexscaves:raycat_eat",
            effects::SOUND_NEUTRAL,
            1.,
            1.,
        );
    }
}

fn command(
    mobs: Mobs,
    mob: Entity<'_>,
    player: Entity<'_>,
    owner: [u8; 16],
    sneaking: bool,
) -> bool {
    let name = match mobs.kind(mob) {
        Some("alexscaves:raycat") if !sneaking => "Raycat",
        Some("alexscaves:candicorn") if sneaking => "Candicorn",
        Some("alexscaves:vallumraptor") => "Vallumraptor",
        Some("alexscaves:subterranodon") if sneaking => "Subterranodon",
        Some("alexscaves:tremorsaurus") if sneaking => "Tremorsaurus",
        Some("alexscaves:tremorzilla") if sneaking => "Tremorzilla",
        _ => return false,
    };
    // Hatchlings are ordered to sit independently of the command, which starts at 0.
    let next = match current(mob) {
        0 => STAY,
        STAY => FOLLOW,
        _ => 0,
    };
    if !mob.set_opaque_data(COMMAND, &[next]) || !mobs.update_native_pet(mob, owner, next == STAY) {
        return false;
    }
    let mode = ["wandering", "staying", "following"][usize::from(next)];
    // The host can't localize a mod translation key. Keep player-assigned names.
    let custom = mob.display_name().filter(|s| {
        !s.trim_start_matches("minecraft:")
            .starts_with("entity.alexscaves.")
    });
    let label = custom.as_deref().unwrap_or(name);
    mobs.message(player, &format!("{label} is {mode}"), true);
    true
}

#[derive(Default)]
pub(crate) struct Follow {
    recalculate: i32,
    flight: Option<mobs::MobMoveTarget>,
    time_flying: u32,
}

struct Owner {
    position: [f64; 3],
    height: f64,
    distance: f64,
    flying: bool,
    giant: bool,
    speed: f64,
    start_distance: f64,
    stop_distance: f64,
}

impl Owner {
    fn find(world: World<'_>, mob: Entity<'_>) -> Option<Self> {
        let mobs = mobs::require().ok()?;
        let uuid = mobs.pet_owner(mob)?;
        if current(mob) != FOLLOW || mobs.ordered_to_sit(mob) {
            return None;
        }
        let kind = mobs.kind(mob)?;
        let flying = kind == "alexscaves:subterranodon";
        let giant = kind == "alexscaves:tremorzilla";
        if !flying && (mob.vehicle().is_some() || mobs.leash_holder(mob).is_some()) {
            return None;
        }
        let owner = mobs.by_uuid(world, &uuid)?;
        let entities = entities::require().ok()?;
        let (position, height) = entities.with_entity(world, owner, |player| {
            if mobs.game_mode(player)? == 3 {
                return None;
            }
            let bounds = player.body()?;
            Some((player.view()?.position, bounds.max[1] - bounds.min[1]))
        })??;
        let distance = distance(mob.view()?.position, position);
        if distance < if giant { 50. } else { 30. }
            && let Some(target) = mob_ai::require().ok()?.target(mob)
            && entities.with_entity(world, target, |other| {
                mobs.health(other).is_some_and(|(hp, _)| hp > 0.)
            }) == Some(true)
        {
            return None;
        }
        let (speed, start_distance, stop_distance) = match kind {
            "alexscaves:tremorzilla" => (1., 14., 6.),
            "alexscaves:candicorn" => (1., 8., f64::from(1.4_f32)),
            "alexscaves:raycat" | "alexscaves:subterranodon" | "alexscaves:tremorsaurus" => {
                (1.2, 5., 2.)
            }
            _ => (1., 5., 2.),
        };
        Some(Self {
            position,
            height,
            distance,
            flying,
            giant,
            speed,
            start_distance,
            stop_distance,
        })
    }

    fn teleport(&self, world: World<'_>, mob: Entity<'_>) {
        let Ok(ai) = mob_ai::require() else { return };
        let (Some(view), Some(body)) = (mob.view(), mob.body()) else {
            return;
        };
        let [x, y, z] = self.position.map(|n| n.floor() as i32);
        let (radius, minimum) = if self.giant { (10, 6.) } else { (3, 2.) };
        for _ in 0..10 {
            let (Some(dx), Some(dy), Some(dz)) = (
                world.random_int(2 * radius + 1),
                world.random_int(3),
                world.random_int(2 * radius + 1),
            ) else {
                return;
            };
            let pos = Pos {
                x: x + dx - radius,
                y: y + dy - 1,
                z: z + dz - radius,
            };
            if (f64::from(pos.x) - self.position[0]).abs() < minimum
                && (f64::from(pos.z) - self.position[2]).abs() < minimum
            {
                continue;
            }
            // The land-node check translates the current box by whole blocks.
            // Check the exact centered destination too, including partial shapes.
            let at = [
                f64::from(pos.x) + 0.5,
                f64::from(pos.y),
                f64::from(pos.z) + 0.5,
            ];
            let shifted =
                |point: [f64; 3]| std::array::from_fn(|i| at[i] + (point[i] - view.position[i]));
            if ai.land_teleport_clear(mob, pos)
                && mob.collision_box_clear(at, shifted(body.min), shifted(body.max)) == Some(true)
            {
                mob.set_position(at);
                ai.stop(mob);
                return;
            }
        }
    }
}

impl Follow {
    fn fly(&mut self, mob: Entity<'_>) {
        let Some(target) = self.flight else { return };
        let hover = self.time_flying < 30;
        let horizontal = if hover { f64::from(0.2_f32) } else { 1. };
        if crate::mob_catalog::approach(mob, target, 0.1, horizontal) {
            self.flight = None;
        }
        self.time_flying = self.time_flying.saturating_add(1);
        if let Some(view) = mob.view() {
            let mut motion = view.motion;
            if motion[1] < 0. {
                motion[1] *= 0.6;
            }
            if self.time_flying < 30 {
                motion[1] += 0.075;
            }
            if motion[1] != view.motion[1] {
                mob.change(&abi::EntityChange {
                    mask: abi::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        }
    }
}

impl StatefulGoal for Follow {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        Owner::find(world, mob).is_some_and(|o| o.distance >= o.start_distance)
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        Owner::find(world, mob).is_some_and(|o| {
            o.distance > o.stop_distance
                && (o.flying || mob_ai::require().is_ok_and(|ai| ai.navigating(mob)))
        })
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        *self = Self::default();
    }

    fn stop(&mut self, _: World<'_>, mob: Entity<'_>) {
        if let Ok(ai) = mob_ai::require() {
            ai.stop(mob);
        }
    }

    fn tick(&mut self, world: World<'_>, mob: Entity<'_>) {
        let (Ok(ai), Ok(mobs), Some(owner)) =
            (mob_ai::require(), mobs::require(), Owner::find(world, mob))
        else {
            return;
        };
        ai.look_at(mob, owner.position);
        self.recalculate -= 1;
        if self.recalculate > 0 {
            self.fly(mob);
            return;
        }
        // Flight integrates every tick, but the goal only retargets every ten
        // alternate ticks. Ground goals still run at reduced cadence.
        self.recalculate = if owner.flying { 20 } else { 5 };
        self.flight = None;
        if mobs.leash_holder(mob).is_some() || mob.vehicle().is_some() {
            return;
        }
        if owner.distance >= if owner.giant { 32. } else { 12. } {
            owner.teleport(world, mob);
            if !owner.flying {
                return;
            }
        }
        // SubterranodonEntity.setFlying refuses takeoff for hatchlings.
        if owner.flying
            && mobs.age(mob).is_some_and(|age| age >= 0)
            && mob
                .view()
                .is_some_and(|v| distance(v.position, owner.position) > 5.)
        {
            let mut head = owner.position;
            head[1] += owner.height;
            ai.stop(mob);
            self.flight = Some(mobs::MobMoveTarget {
                position: head,
                speed: owner.speed,
            });
            self.fly(mob);
        } else {
            ai.walk_to(mob, owner.position, owner.speed);
        }
    }
}
