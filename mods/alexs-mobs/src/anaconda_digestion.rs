//! Release feeding and shedding after prey passes through the seven-part chain.
use moddedmc_api::{content::World, entities::Entity, mobs, stacks};
use serde::{Deserialize, Serialize};

const STATE: &str = "alexsmobs:anaconda_digestion";
const FULL_SWELL: u8 = 20;

#[derive(Default, Deserialize, Serialize)]
struct Digestion {
    // Six visible portions carry the meal. The last body section hands it to the tail.
    swell: [u8; 6],
    meals: u32,
    shedding: u16,
    cooldown: u16,
}

impl Digestion {
    fn read(mob: Entity<'_>) -> Option<Self> {
        serde_json::from_slice(&mob.opaque_data(STATE)?).ok()
    }

    fn save(&self, mob: Entity<'_>) -> bool {
        serde_json::to_vec(self).is_ok_and(|bytes| mob.set_opaque_data(STATE, &bytes))
    }

    fn move_meal(&mut self) -> bool {
        let last = self.swell.len() - 1;
        for i in 0..=last {
            if self.swell[i] == 0 || (i > 0 && self.swell[i - 1] != 0) {
                continue;
            }
            self.swell[i] -= 1;
            if i == last && self.swell[i] == 0 {
                self.meals = self.meals.saturating_add(1);
                return true;
            }
            if i < last {
                self.swell[i + 1] = self.swell[i + 1].saturating_add(1).min(FULL_SWELL);
            }
        }
        false
    }
}

pub(super) struct Swallow;

pub(super) fn shedding(mob: Entity<'_>) -> bool {
    Digestion::read(mob).is_some_and(|state| state.shedding > 0)
}

impl mobs::MobKill for Swallow {
    fn on_kill(_: World<'_>, killer: Entity<'_>, _: Entity<'_>) -> bool {
        let mut state = Digestion::read(killer).unwrap_or_default();
        state.swell[0] = FULL_SWELL;
        state.save(killer)
    }
}

pub(super) fn tick(world: World<'_>, mob: Entity<'_>) {
    let Some(mut state) = Digestion::read(mob) else {
        return;
    };
    if state.swell == [0; 6] && state.cooldown == 0 && state.shedding == 0 {
        return;
    }
    if state.move_meal() {
        if let Ok(mobs) = mobs::require() {
            mobs.heal(mob, 10.);
        }
        if state.meals.is_multiple_of(3) && state.cooldown == 0 {
            state.shedding = 500 + super::random(500) as u16;
        }
    }
    state.cooldown = state.cooldown.saturating_sub(1);
    if state.shedding > 0 {
        state.shedding -= 1;
        if state.shedding == 0 {
            drop_skin(world, mob);
            state.cooldown = 1000 + super::random(2000) as u16;
        }
    }
    state.save(mob);
}

fn drop_skin(world: World<'_>, mob: Entity<'_>) {
    use fastnbt::Value;
    let stack = super::MobNbt::from([
        (
            "id".into(),
            Value::String("alexsmobs:shed_snake_skin".into()),
        ),
        ("count".into(), Value::Int(1)),
    ]);
    let (Ok(stacks), Ok(bytes), Some(view)) =
        (stacks::require(), fastnbt::to_bytes(&stack), mob.view())
    else {
        return;
    };
    let offset = 1. + f64::from(world.random_float().unwrap_or_default());
    let (sin, cos) = offset.to_radians().sin_cos();
    let [x, y, z] = view.position;
    stacks.spawn(
        world,
        [x - offset * sin, y + 0.2, z + offset * cos],
        [0.; 3],
        &bytes,
    );
}

#[cfg(test)]
#[test]
fn a_full_meal_heals_once_after_passing_the_six_sections() {
    let mut state = Digestion {
        swell: [FULL_SWELL, 0, 0, 0, 0, 0],
        ..Digestion::default()
    };
    let ticks = (0..140).filter(|_| state.move_meal()).collect::<Vec<_>>();
    assert_eq!(ticks, [114]);
    assert_eq!(state.swell, [0; 6]);
    assert_eq!(state.meals, 1);
}
