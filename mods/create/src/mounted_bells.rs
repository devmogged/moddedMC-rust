//! Create 6.0.10 BellMovementBehaviour and HauntedBellMovementBehaviour.
use moddedmc_api::{Pos, content::World, effects::SOUND_BLOCKS};
use serde::{Deserialize, Serialize};

use crate::{EFFECTS, collider::Frame, contraption::Blocks, large_bells};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
enum Kind {
    Desk,
    Peculiar,
    Haunted,
    Vanilla,
}

impl Kind {
    fn id(self) -> &'static str {
        match self {
            Self::Desk => "create:desk_bell",
            Self::Peculiar => "create:peculiar_bell",
            Self::Haunted => "create:haunted_bell",
            Self::Vanilla => "minecraft:bell",
        }
    }

    fn from_id(id: &str) -> Option<Self> {
        match id {
            "create:desk_bell" => Some(Self::Desk),
            "create:peculiar_bell" => Some(Self::Peculiar),
            "create:haunted_bell" => Some(Self::Haunted),
            "minecraft:bell" => Some(Self::Vanilla),
            _ => None,
        }
    }

    fn ring(self, world: World<'_>, pos: Pos) {
        let (sound, volume, pitch) = match self {
            Self::Desk => ("create:desk_bell", 1.0, 1.0),
            Self::Peculiar => ("create:peculiar_bell_use", 2.0, 0.94),
            Self::Haunted => ("create:haunted_bell_use", 4.0, 1.0),
            Self::Vanilla => ("minecraft:block.bell.use", 2.0, 1.0),
        };
        if let Some(effects) = EFFECTS.get() {
            effects.play_sound(
                world,
                [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
                sound,
                SOUND_BLOCKS,
                volume,
                pitch,
            );
        }
    }
}

#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "PascalCase")]
pub(crate) struct Actor {
    local: [i32; 3],
    kind: Kind,
    motion: [f64; 3],
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<[i32; 3]>,
    first_movement: bool,
    recharge: u8,
    elevator_moved: bool,
}

impl Actor {
    fn new(local: [i32; 3], kind: Kind) -> Self {
        Self {
            local,
            kind,
            motion: [0.0; 3],
            last: None,
            first_movement: true,
            recharge: 0,
            elevator_moved: false,
        }
    }

    fn center(&self, frame: Frame) -> [f64; 3] {
        frame.to_world(self.local.map(|v| f64::from(v) + 0.5))
    }

    fn step(
        &mut self,
        at: [i32; 3],
        motion: [f64; 3],
        elevator_moving: Option<bool>,
    ) -> (u8, bool) {
        let moving = motion.iter().any(|v| v.abs() > 1e-9);
        let visit = self.last.is_some_and(|last| last != at) || moving && self.first_movement;
        let pulse = self.kind == Kind::Haunted && visit && self.recharge == 0;
        if pulse {
            self.recharge = 65;
        }
        if visit {
            self.first_movement = false;
        }
        self.last = Some(at);
        let mut rings = u8::from(pulse);
        if let Some(travelling) = elevator_moving {
            if self.kind != Kind::Haunted {
                if travelling {
                    self.elevator_moved = true;
                } else if std::mem::take(&mut self.elevator_moved) {
                    rings += 1;
                }
            }
        } else if moving
            && self
                .motion
                .into_iter()
                .zip(motion)
                .map(|(a, b)| a * b)
                .sum::<f64>()
                <= 0.0
        {
            rings += 1;
        }
        self.motion = motion;
        self.recharge = self.recharge.saturating_sub(1);
        (rings, pulse)
    }

    fn tick(
        &mut self,
        world: World<'_>,
        before: Frame,
        after: Frame,
        elevator: Option<bool>,
    ) -> bool {
        let previous = self.clone();
        let point = self.center(after);
        let old = self.center(before);
        let motion = std::array::from_fn(|i| point[i] - old[i]);
        let at = point.map(|n| n.floor() as i32);
        let [x, y, z] = at;
        let pos = Pos { x, y, z };
        let (rings, pulse) = self.step(at, motion, elevator);
        for _ in 0..rings {
            self.kind.ring(world, pos);
        }
        if pulse {
            large_bells::mounted_pulse(world, pos);
        }
        *self != previous
    }
}

pub(crate) fn capture(blocks: &Blocks) -> Vec<Actor> {
    blocks
        .block_list
        .iter()
        .filter_map(|block| {
            let kind = Kind::from_id(&blocks.palette.get(block.palette_index())?.name)?;
            Some(Actor::new(block.local_pos(), kind))
        })
        .collect()
}

pub(crate) fn tick(
    actors: &mut [Actor],
    world: World<'_>,
    before: Frame,
    after: Frame,
    elevator: Option<bool>,
    disabled: &crate::contraption_controls::DisabledActors,
) -> bool {
    let mut dirty = false;
    for actor in actors {
        if !disabled.disables(actor.kind.id()) {
            dirty |= actor.tick(world, before, after, elevator);
        }
    }
    dirty
}

pub(crate) fn stop(actors: &[Actor], world: World<'_>, frame: Frame) {
    for actor in actors {
        if actor.last.is_some() || actor.elevator_moved {
            let [x, y, z] = actor.center(frame).map(|n| n.floor() as i32);
            actor.kind.ring(world, Pos { x, y, z });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ordinary_bell_rings_on_start_reverse_and_elevator_arrival() {
        let mut actor = Actor::new([1, 0, 0], Kind::Desk);
        let pos = [0; 3];
        assert_eq!(actor.step(pos, [0.0; 3], None), (0, false));
        assert_eq!(actor.step(pos, [1.0, 0.0, 0.0], None), (1, false));
        assert_eq!(actor.step(pos, [2.0, 0.0, 0.0], None), (0, false));
        assert_eq!(actor.step(pos, [-1.0, 0.0, 0.0], None), (1, false));
        assert_eq!(actor.step(pos, [0.0, 1.0, 0.0], Some(true)), (0, false));
        assert_eq!(actor.step(pos, [0.0; 3], Some(false)), (1, false));
        assert_eq!(actor.step(pos, [0.0; 3], Some(false)), (0, false));
    }

    #[test]
    fn haunted_recharge_survives_serialization_and_requires_new_position() {
        let mut actor = Actor::new([0; 3], Kind::Haunted);
        assert_eq!(actor.step([0; 3], [0.0; 3], None), (0, false));
        assert_eq!(actor.last, Some([0; 3]));
        assert_eq!(actor.step([0; 3], [1.0, 0.0, 0.0], None), (2, true));
        assert_eq!(actor.recharge, 64);
        let bytes = fastnbt::to_bytes(&actor).unwrap();
        let mut actor: Actor = fastnbt::from_bytes(&bytes).unwrap();
        for i in 1..65 {
            assert!(!actor.step([i, 0, 0], [1.0, 0.0, 0.0], None).1);
        }
        assert_eq!(actor.recharge, 0);
        assert!(!actor.step([64, 0, 0], [0.0; 3], None).1);
        assert!(actor.step([65, 0, 0], [1.0, 0.0, 0.0], None).1);
    }
}
