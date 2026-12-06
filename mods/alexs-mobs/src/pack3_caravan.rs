//! Silverback-led gorilla caravans, following GorillaAIFollowCaravan.
use moddedmc_api::{
    content::World,
    entities::{self, Entity},
    mob_ai::{self, goal_phase},
    mobs,
};

pub const FOLLOW: u64 = 3012;
const KIND: &str = "alexsmobs:gorilla";
const HEAD: &str = "alexsmobs:gorilla_caravan_head";
const TRAIL: &str = "alexsmobs:gorilla_caravan_trail";
const RESET_SPEED: &str = "alexsmobs:gorilla_caravan_reset_speed";
type Uuid = [u8; 16];

#[derive(Clone, Copy)]
struct Link {
    head: Uuid,
    speed_step: u8,
    grace: u8,
}

impl Link {
    fn load(mob: Entity<'_>) -> Option<Self> {
        let bytes: [u8; 18] = mob.opaque_data(HEAD)?.try_into().ok()?;
        Some(Self {
            head: bytes[..16].try_into().ok()?,
            speed_step: bytes[16],
            grace: bytes[17],
        })
    }

    fn save(self, mob: Entity<'_>) -> bool {
        let mut bytes = [0; 18];
        bytes[..16].copy_from_slice(&self.head);
        bytes[16] = self.speed_step;
        bytes[17] = self.grace;
        mob.set_opaque_data(HEAD, &bytes)
    }

    fn speed(self) -> f64 {
        match self.speed_step {
            0 => 0.8,
            1 => 0.8 * 1.2,
            2 => 0.8 * 1.2_f64.powi(2),
            3 => 0.8 * 1.2_f64.powi(3),
            4 => 0.8 * 1.2_f64.powi(4),
            5 => 1.5,
            _ => 1.5 * 1.2,
        }
    }

    fn continue_at(&mut self, distance: f64) -> bool {
        if distance > 676. {
            if self.speed() <= 1.5 {
                self.speed_step += 1;
                self.grace = 40;
                return true;
            }
            if self.grace == 0 {
                return false;
            }
        }
        self.grace = self.grace.saturating_sub(1);
        true
    }
}

#[derive(Clone, Copy)]
struct Gorilla {
    uuid: Uuid,
    position: [f64; 3],
    silverback: bool,
    head: Option<Uuid>,
    trail: Option<Uuid>,
}

fn snapshot(mob: Entity<'_>) -> Option<Gorilla> {
    let mobs = mobs::require().ok()?;
    if mobs.kind(mob) != Some(KIND) || mobs.health(mob)?.0 <= 0. {
        return None;
    }
    Some(Gorilla {
        uuid: mobs.uuid(mob)?,
        position: mob.view()?.position,
        silverback: super::pack3::silverback(mob),
        head: Link::load(mob).map(|link| link.head),
        trail: mob
            .opaque_data(TRAIL)
            .and_then(|bytes| bytes.try_into().ok()),
    })
}

fn with_gorilla<R>(world: World<'_>, uuid: Uuid, f: impl FnOnce(Entity<'_>) -> R) -> Option<R> {
    let mobs = mobs::require().ok()?;
    let entities = entities::require().ok()?;
    let id = mobs.by_uuid(world, &uuid)?;
    entities
        .with_entity(world, id, |mob| {
            (mobs.uuid(mob) == Some(uuid) && mobs.kind(mob) == Some(KIND)).then(|| f(mob))
        })
        .flatten()
}

fn get(world: World<'_>, uuid: Uuid) -> Option<Gorilla> {
    with_gorilla(world, uuid, snapshot).flatten()
}

fn rooted(mut node: Gorilla, mut depth: u8, mut get: impl FnMut(Uuid) -> Option<Gorilla>) -> bool {
    while depth <= 8 {
        let Some(head) = node.head.and_then(&mut get) else {
            return false;
        };
        if head.trail != Some(node.uuid) {
            return false;
        }
        if head.silverback {
            return true;
        }
        node = head;
        depth += 1;
    }
    false
}

fn distance(a: [f64; 3], b: [f64; 3]) -> f64 {
    a.into_iter().zip(b).map(|(x, y)| (x - y).powi(2)).sum()
}

fn follow_position(origin: [f64; 3], head: [f64; 3]) -> [f64; 3] {
    let length = distance(origin, head).sqrt();
    let scale = if length > 2. {
        (length - 2.) / length
    } else {
        0.
    };
    std::array::from_fn(|i| origin[i] + (head[i] - origin[i]) * scale)
}

fn leave(world: World<'_>, mob: Entity<'_>, uuid: Uuid) {
    if let Some(link) = Link::load(mob) {
        with_gorilla(world, link.head, |head| {
            if head.opaque_data(TRAIL).as_deref() == Some(uuid.as_slice()) {
                head.set_opaque_data(TRAIL, &[]);
            }
        });
        mob.set_opaque_data(HEAD, &[]);
    }
}

fn choose(origin: [f64; 3], candidates: impl IntoIterator<Item = Gorilla>) -> Option<Gorilla> {
    // A trailing member outranks even a nearer free silverback.
    candidates
        .into_iter()
        .filter(|g| g.head.is_some() || g.silverback)
        .min_by(|a, b| {
            a.head
                .is_none()
                .cmp(&b.head.is_none())
                .then_with(|| distance(origin, a.position).total_cmp(&distance(origin, b.position)))
        })
        .filter(|head| distance(origin, head.position) >= 2.)
}

pub fn goal(phase: u32, world: World<'_>, mob: Entity<'_>) -> bool {
    let (Some(own), Ok(ai), Ok(entities)) = (snapshot(mob), mob_ai::require(), entities::require())
    else {
        return false;
    };
    if phase == goal_phase::STOP {
        leave(world, mob, own.uuid);
        mob.set_opaque_data(RESET_SPEED, &[1]);
        ai.stop(mob);
        return false;
    }
    if super::pack3::ordered_sit(mob) {
        return false;
    }
    if phase == goal_phase::CAN_START {
        if own.silverback {
            return false;
        }
        // Goals are recreated on load; discard any saved previous head before rejoining.
        leave(world, mob, own.uuid);
        let Some(body) = mob.body() else { return false };
        let inflate = [15., 7.5, 15.];
        let candidates = entities
            .entities_in(
                world,
                std::array::from_fn(|i| body.min[i] - inflate[i]),
                std::array::from_fn(|i| body.max[i] + inflate[i]),
                mob.id(),
            )
            .into_iter()
            .filter_map(|id| entities.with_entity(world, id, snapshot).flatten())
            .filter(|g| {
                g.uuid != own.uuid
                    && g.trail
                        .and_then(|uuid| get(world, uuid))
                        .is_none_or(|trail| trail.head != Some(g.uuid))
            });
        let Some(head) = choose(own.position, candidates) else {
            return false;
        };
        if !head.silverback && !rooted(head, 1, |uuid| get(world, uuid)) {
            return false;
        }
        let link = Link {
            head: head.uuid,
            speed_step: if mob.opaque_data(RESET_SPEED).as_deref() == Some(&[1]) {
                5
            } else {
                0
            },
            grace: 0,
        };
        if !link.save(mob) {
            return false;
        }
        let joined = with_gorilla(world, head.uuid, |entity| {
            entity.set_opaque_data(TRAIL, &own.uuid)
        }) == Some(true);
        if !joined {
            mob.set_opaque_data(HEAD, &[]);
        }
        return joined;
    }
    let Some(mut link) = Link::load(mob) else {
        return false;
    };
    let Some(head) = get(world, link.head) else {
        return false;
    };
    if phase == goal_phase::CONTINUE {
        if !rooted(own, 0, |uuid| get(world, uuid)) {
            return false;
        }
        let previous = (link.speed_step, link.grace);
        let keep = link.continue_at(distance(own.position, head.position));
        if previous != (link.speed_step, link.grace) {
            link.save(mob);
        }
        return keep;
    }
    if phase == goal_phase::TICK && mob.navigation_state().is_some_and(|state| state.done) {
        ai.walk_to(
            mob,
            follow_position(own.position, head.position),
            link.speed(),
        );
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gorilla(id: u8, x: f64, silverback: bool, head: Option<u8>, trail: Option<u8>) -> Gorilla {
        Gorilla {
            uuid: [id; 16],
            position: [x, 0., 0.],
            silverback,
            head: head.map(|id| [id; 16]),
            trail: trail.map(|id| [id; 16]),
        }
    }

    #[test]
    fn caravan_prefers_existing_tail_and_rejects_broken_or_long_chains() {
        let root = gorilla(1, 2., true, None, Some(2));
        let tail = gorilla(2, 8., false, Some(1), None);
        let other = gorilla(3, 3., true, None, None);
        assert_eq!(choose([0.; 3], [other, tail]).unwrap().uuid, tail.uuid);
        assert!(rooted(tail, 1, |id| (id == root.uuid).then_some(root)));
        assert!(!rooted(tail, 9, |_| Some(root)));
        assert!(!rooted(tail, 1, |_| Some(other)));
        assert_eq!(follow_position([0.; 3], [5., 0., 0.]), [3., 0., 0.]);
        assert_eq!(follow_position([0.; 3], [1., 0., 0.]), [0.; 3]);
    }

    #[test]
    fn caravan_far_distance_accelerates_then_expires() {
        let mut link = Link {
            head: [1; 16],
            speed_step: 0,
            grace: 0,
        };
        assert_eq!(link.speed(), 0.8);
        for _ in 0..4 {
            assert!(link.continue_at(677.));
        }
        assert!(link.speed() > 1.5);
        for _ in 0..40 {
            assert!(link.continue_at(677.));
        }
        assert!(!link.continue_at(677.));
        assert!(link.continue_at(676.));
    }
}
