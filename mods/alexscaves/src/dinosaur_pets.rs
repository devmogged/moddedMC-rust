//! Owner commands from DinosaurEntity and its four follow goals.

use moddedmc_api::{
    Pos,
    content::World,
    entities::{self, Entity},
    mob_ai::{self, StatefulGoal},
    mobs::{self, Mobs},
};

use crate::dinosaur_breeding::distance;

const COMMAND: &str = "alexscaves:dinosaur_command";
const STAY: u8 = 1;
const FOLLOW: u8 = 2;

fn current(mob: Entity<'_>) -> u8 {
    mob.opaque_data(COMMAND)
        .and_then(|data| data.first().copied())
        .unwrap_or_default()
}

pub(crate) fn command(
    mobs: Mobs,
    mob: Entity<'_>,
    player: Entity<'_>,
    owner: [u8; 16],
    sneaking: bool,
) -> bool {
    let name = match mobs.kind(mob) {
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
}

struct Owner {
    position: [f64; 3],
    height: f64,
    distance: f64,
    flying: bool,
    giant: bool,
    speed: f64,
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
        let speed = if flying || kind == "alexscaves:tremorsaurus" {
            1.2
        } else {
            1.
        };
        Some(Self {
            position,
            height,
            distance,
            flying,
            giant,
            speed,
        })
    }

    fn teleport(&self, world: World<'_>, mob: Entity<'_>) {
        let Ok(ai) = mob_ai::require() else { return };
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
            if ai.land_teleport_clear(mob, pos) {
                mob.set_position([
                    f64::from(pos.x) + 0.5,
                    f64::from(pos.y),
                    f64::from(pos.z) + 0.5,
                ]);
                ai.stop(mob);
                return;
            }
        }
    }
}

impl StatefulGoal for Follow {
    fn can_start(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        Owner::find(world, mob).is_some_and(|o| o.distance >= if o.giant { 14. } else { 5. })
    }

    fn should_continue(&mut self, world: World<'_>, mob: Entity<'_>) -> bool {
        Owner::find(world, mob).is_some_and(|o| {
            o.distance > if o.giant { 6. } else { 2. }
                && (o.flying || mob_ai::require().is_ok_and(|ai| ai.navigating(mob)))
        })
    }

    fn start(&mut self, _: World<'_>, _: Entity<'_>) {
        self.recalculate = 0;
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
            return;
        }
        // Subterranodon uses ten goal ticks, the ground goals use adjustedTickDelay(10).
        self.recalculate = if owner.flying { 10 } else { 5 };
        if mobs.leash_holder(mob).is_some() || mob.vehicle().is_some() {
            return;
        }
        if owner.distance >= if owner.giant { 32. } else { 12. } {
            owner.teleport(world, mob);
            if !owner.flying {
                return;
            }
        }
        if owner.flying
            && mob
                .view()
                .is_some_and(|v| distance(v.position, owner.position) > 5.)
        {
            let mut head = owner.position;
            head[1] += owner.height;
            ai.move_control_target(mob, head, owner.speed);
        } else {
            ai.walk_to(mob, owner.position, owner.speed);
        }
    }
}
