//! Staff banner fitting from Small Ships 2.0.2.
use crate::{Interfaces, ship::Ship};
use fastnbt::Value;
use moddedmc_api::{
    abi::{ItemDisplay, SOUND_NEUTRAL},
    content::World,
    entities::Entity,
    interaction::{UseMob, UseResult},
    stacks::Displays,
};
use std::collections::HashMap;

pub(crate) type Banner = HashMap<String, Value>;

fn is_banner(item: &str) -> bool {
    item.strip_prefix("minecraft:")
        .and_then(|item| item.strip_suffix("_banner"))
        .is_some_and(|color| crate::ship::SAIL_COLORS.contains(&color))
}

// Bannerable.java:37-45 fits a banner and returns the previous one as a
// single item. Preserve all stack components, including custom patterns.
pub(crate) fn single_banner(mut stack: Banner) -> Option<Banner> {
    if !matches!(stack.get("id"), Some(Value::String(id)) if is_banner(id))
        || !matches!(stack.get("count"), Some(Value::Int(count)) if *count > 0)
    {
        return None;
    }
    stack.insert("count".into(), Value::Int(1));
    Some(stack)
}

fn valid_banner(stack: &Banner) -> bool {
    matches!(stack.get("id"), Some(Value::String(id)) if is_banner(id))
        && stack.get("count") == Some(&Value::Int(1))
}

pub(crate) fn valid_bytes(bytes: &[u8]) -> bool {
    fastnbt::from_bytes::<Banner>(bytes).is_ok_and(|stack| valid_banner(&stack))
}

// Ship.java:1225-1238 and Bannerable.java:37-48 allow fitting on wrecks.
fn fit_saved_banner(ship: &mut Ship, fitted: Banner) -> Result<(), UseResult> {
    if !ship.valid() {
        return Err(UseResult::Pass);
    }
    if ship.banner_return.is_some() {
        return Err(UseResult::Fail);
    }
    let fitted = fastnbt::to_bytes(&fitted).map_err(|_| UseResult::Fail)?;
    ship.banner_return = ship.staff_banner.replace(fitted);
    Ok(())
}

// Called under SHIP_ACTION_LOCK after the lead and dye interactions.
pub(crate) fn fit(api: &Interfaces, ctx: &UseMob<'_>, actor: Entity<'_>) -> UseResult {
    if ctx
        .player
        .is_none_or(|player| api.mobs.game_mode(player) == Some(3))
    {
        return UseResult::Pass;
    }
    let Some(before_hand) = ctx.stack.read() else {
        return UseResult::Pass;
    };
    let Ok(mut held) = fastnbt::from_bytes::<Banner>(&before_hand) else {
        return UseResult::Pass;
    };
    let Some(fitted) = single_banner(held.clone()) else {
        return UseResult::Pass;
    };
    let count = ctx.stack.count();
    let Ok(count) = i32::try_from(count) else {
        return UseResult::Fail;
    };
    if count == 0 || held.get("count") != Some(&Value::Int(count)) {
        return UseResult::Fail;
    }
    let Some(before_ship) = api.actors.data(actor) else {
        return UseResult::Pass;
    };
    let Ok(mut ship) = serde_json::from_slice::<Ship>(&before_ship) else {
        return UseResult::Fail;
    };
    if let Err(result) = fit_saved_banner(&mut ship, fitted) {
        return result;
    }
    let Ok(after_ship) = serde_json::to_vec(&ship) else {
        return UseResult::Fail;
    };
    let saved = if ctx.creative {
        api.actors.set_data(actor, &after_ship)
    } else {
        let after_hand = if count == 1 {
            Vec::new()
        } else {
            held.insert("count".into(), Value::Int(count - 1));
            let Ok(bytes) = fastnbt::to_bytes(&held) else {
                return UseResult::Fail;
            };
            bytes
        };
        ctx.compare_hand_entity(&before_hand, &after_hand, &before_ship, &after_ship)
    };
    if !saved {
        return UseResult::Fail;
    }
    if let Some(view) = actor.view() {
        let [x, y, z] = view.position;
        api.effects.play_sound(
            ctx.world,
            [x, y + 4., z],
            "minecraft:block.wool.hit",
            SOUND_NEUTRAL,
            15.,
            1.,
        );
    }
    UseResult::Success
}

// Return the replaced banner only after the hand/actor edit commits. A failed
// item spawn leaves the return pending; further fitting is blocked until paid.
pub(crate) fn return_previous(
    api: &Interfaces,
    world: World<'_>,
    actor: Entity<'_>,
    ship: &mut Ship,
) {
    let Some(bytes) = ship.banner_return.take() else {
        return;
    };
    let spawned = actor.view().and_then(|view| {
        let [x, y, z] = view.position;
        api.stacks
            .spawn(world, [x, y + 4., z], [0., 0.1, 0.], &bytes)
    });
    if let Some(id) = spawned {
        if serde_json::to_vec(ship).is_ok_and(|payload| api.actors.set_data(actor, &payload)) {
            return;
        }
        // shortcut: the item spawn and pending-return clear are not a durable
        // transaction; upgrade when actor-to-world transfers support it.
        api.entities.with_entity(world, id, |item| item.discard());
    }
    ship.banner_return = Some(bytes);
}

#[derive(Default)]
pub(crate) struct LiveBanner {
    id: Option<i32>,
    stack: Option<Vec<u8>>,
}

impl LiveBanner {
    pub(crate) fn remove(&mut self, displays: Displays, world: World<'_>) {
        if let Some(id) = self.id.take() {
            displays.remove(world, id);
        }
        self.stack = None;
    }

    pub(crate) fn draw(
        &mut self,
        displays: Displays,
        world: World<'_>,
        ship: &Ship,
        position: [f64; 3],
    ) {
        let Some(stack) = ship.staff_banner.as_ref() else {
            self.remove(displays, world);
            return;
        };
        let [x, y, z] = position;
        let yaw = -ship.yaw.to_radians() / 2.;
        // shortcut: vanilla item display at the stock mast, until the
        // per-hull patterned staff renderer and wave animation are available.
        let frame = ItemDisplay {
            position: [x, y + 3.5, z],
            rotation: [0., yaw.sin(), 0., yaw.cos()],
            scale: 1.,
            context: 0,
            interpolation: 2,
        };
        if let Some(id) = self.id.filter(|&id| displays.update(world, id, &frame)) {
            if self.stack.as_ref() == Some(stack) {
                return;
            }
            if displays.set_item(world, id, stack) {
                self.stack = Some(stack.clone());
                return;
            }
            self.remove(displays, world);
        }
        self.id = displays.spawn_item(world, stack, &frame);
        self.stack = self.id.map(|_| stack.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn staff_banner_fitting_accepts_wrecks() {
        use crate::damage::Wreck;
        let banner = |color: &str| {
            HashMap::from([
                (
                    "id".into(),
                    Value::String(format!("minecraft:{color}_banner")),
                ),
                ("count".into(), Value::Int(1)),
            ])
        };
        for wreck in [
            Wreck::Afloat,
            Wreck::Sinking {
                animation: 0,
                ticks: 0,
            },
            Wreck::Sunken { animation: 0 },
        ] {
            let mut ship = Ship::new(0, 0, 0.).unwrap();
            if !wreck.afloat() {
                ship.hull_damage = Some(ship.health + 1.);
                ship.health = -1.;
            }
            ship.wreck = wreck;
            assert!(fit_saved_banner(&mut ship, banner("red")).is_ok());
            let red = ship.staff_banner.clone();
            assert!(red.is_some());
            assert!(fit_saved_banner(&mut ship, banner("blue")).is_ok());
            assert_eq!(ship.banner_return, red);
            assert!(matches!(
                fit_saved_banner(&mut ship, banner("white")),
                Err(UseResult::Fail)
            ));
            assert!(ship.valid());
        }
    }

    #[test]
    fn staff_banner_keeps_patterns_and_normalizes_count() {
        // Bannerable.java:23-45 saves complete stacks and consumes one item.
        let mut stack = HashMap::from([
            ("id".into(), Value::String("minecraft:red_banner".into())),
            ("count".into(), Value::Int(16)),
            (
                "components".into(),
                Value::Compound(HashMap::from([(
                    "minecraft:custom_name".into(),
                    Value::String("Flag".into()),
                )])),
            ),
        ]);
        let fitted = single_banner(stack.clone()).expect("valid banner");
        assert!(valid_banner(&fitted));
        assert_eq!(fitted.get("components"), stack.get("components"));
        assert_eq!(fitted.get("count"), Some(&Value::Int(1)));
        stack.insert(
            "id".into(),
            Value::String("minecraft:red_wall_banner".into()),
        );
        assert!(single_banner(stack).is_none());
    }

    #[test]
    fn replacement_and_return_survive_ship_payload_round_trip() {
        // Bannerable.java:23-45: saved staff banner and single previous drop.
        let mut ship = Ship::new(0, 0, 0.).expect("valid hull");
        assert!(ship.staff_banner.is_none());
        assert!(ship.banner_return.is_none());
        let legacy = serde_json::to_vec(&ship).expect("save without banner fields");
        let migrated: Ship = serde_json::from_slice(&legacy).expect("load legacy payload");
        assert!(migrated.staff_banner.is_none());
        assert!(migrated.banner_return.is_none());
        let make = |color: &str| {
            fastnbt::to_bytes(&HashMap::from([
                ("id", Value::String(format!("minecraft:{color}_banner"))),
                ("count", Value::Int(1)),
            ]))
            .expect("valid banner")
        };
        let red = make("red");
        let blue = make("blue");
        ship.staff_banner = Some(red.clone());
        ship.banner_return = ship.staff_banner.replace(blue.clone());
        let payload = serde_json::to_vec(&ship).expect("save");
        let loaded: Ship = serde_json::from_slice(&payload).expect("load");
        assert!(loaded.valid());
        assert_eq!(loaded.staff_banner, Some(blue));
        assert_eq!(loaded.banner_return, Some(red));
        assert!(!valid_bytes(b"invalid"));
    }
}
