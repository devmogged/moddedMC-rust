//! Mechanical grindstone shaft geometry and network lifecycle.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, ShapeBox, State, World},
    services::create_kinetics::{self, Drive, Kinetics},
};
use std::{
    collections::HashMap,
    sync::{LazyLock, Mutex, OnceLock, PoisonError},
};

const ID: &str = "create_enchantment_industry:mechanical_grindstone";
const AXES: [&str; 3] = ["axis=x", "axis=y", "axis=z"];
static KINETICS: OnceLock<Kinetics> = OnceLock::new();
static CONTENT: OnceLock<Content> = OnceLock::new();

fn drive(axis: usize) -> Drive {
    Drive::consumer(axis as u8, [0b110000, 0b000011, 0b001100][axis], 4.0)
}

fn axis(state: u32) -> Option<usize> {
    let c = CONTENT.get()?;
    AXES.iter()
        .position(|p| c.state(&format!("{ID}[{p}]")) == Some(state))
}

pub fn require(c: Content) -> Result<(), InterfaceUnavailable> {
    c.require_extension(content::WorldExtension::ContentEntityTransaction)?;
    let _ = CONTENT.set(c);
    let _ = KINETICS.set(create_kinetics::require()?);
    Ok(())
}

pub fn register(c: Content, reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let shapes = [
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [0, 5, 5],
                max: [16, 11, 11],
            },
        ],
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [5, 0, 5],
                max: [11, 16, 11],
            },
        ],
        [
            ShapeBox {
                min: [3, 3, 3],
                max: [13, 13, 13],
            },
            ShapeBox {
                min: [5, 5, 0],
                max: [11, 11, 16],
            },
        ],
    ];
    let states = std::array::from_fn::<_, 3, _>(|i| State {
        properties: AXES[i],
        physical: "minecraft:stone",
        model: "create_enchantment_industry:block/mechanical_grindstone",
        rotating_model: "",
        x: [90, 0, 90][i],
        y: [90, 0, 180][i],
        orientation: [0., 0., 0., 1.],
        shape: &shapes[i],
    });
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Mechanical Grindstone",
            entity: ID,
            item_model: "create_enchantment_industry:item/mechanical_grindstone",
            states: &states,
        },
        Some(place),
    )?;
    c.on_tick(reg, tick)
}

fn place(ctx: Placement<'_>) -> Option<u32> {
    let c = CONTENT.get()?;
    let a = match ctx.face {
        0 | 1 => 1,
        2 | 3 => 2,
        4 | 5 => 0,
        _ => return None,
    };
    c.state(&format!("{ID}[{}]", AXES[a]))
}

struct Loaded {
    axis: usize,
    incarnation: u64,
    registered: bool,
    restore: bool,
}
static WORLDS: LazyLock<Mutex<HashMap<usize, HashMap<Pos, Loaded>>>> =
    LazyLock::new(Mutex::default);

fn tick(world: World<'_>, _: u64, events: &[ContentEvent]) {
    let Some(&kinetics) = KINETICS.get() else {
        return;
    };
    let mut worlds = WORLDS.lock().unwrap_or_else(PoisonError::into_inner);
    let loaded = worlds.entry(world.id()).or_default();
    for e in events {
        if !matches!(
            e.reason,
            content::LOADED
                | content::UNLOADED
                | content::STATE_CHANGED
                | content::MOVED_STATE_CHANGED
        ) {
            continue;
        }
        let pos = e.position;
        if !loaded.contains_key(&pos) && axis(e.state).is_none() {
            continue;
        }
        if e.reason == content::UNLOADED {
            if loaded.remove(&pos).is_some() {
                kinetics.unload(world, pos);
            }
            continue;
        }
        let current = world
            .entity_snapshot(pos)
            .and_then(|s| axis(s.state).map(|a| (s, a)));
        if let Some((s, a)) = current {
            if loaded
                .get(&pos)
                .is_some_and(|l| l.axis == a && l.incarnation == s.incarnation)
            {
                continue;
            }
            if loaded.remove(&pos).is_some() {
                kinetics.remove(world, pos);
            }
            loaded.insert(
                pos,
                Loaded {
                    axis: a,
                    incarnation: s.incarnation,
                    registered: false,
                    restore: e.reason == content::LOADED,
                },
            );
        } else if loaded.remove(&pos).is_some() {
            kinetics.remove(world, pos);
        }
    }
    loaded.retain(|&pos, l| {
        if !world
            .entity_snapshot(pos)
            .is_some_and(|s| s.incarnation == l.incarnation && axis(s.state) == Some(l.axis))
        {
            kinetics.remove(world, pos);
            return false;
        }
        if !l.registered {
            l.registered = kinetics.register(world, pos, drive(l.axis), l.restore);
        }
        true
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn released_shaft_geometry() {
        for a in 0..3 {
            assert_eq!(drive(a).axis, a as u8);
            assert_eq!(drive(a).shaft_faces, [48, 3, 12][a]);
            assert_eq!(drive(a).impact, 4.);
        }
    }
}
