//! BlockSculkBoomer / TileEntitySculkBoomer from Alex's Mobs 1.22.9.
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry,
    block_ticks::{self, ScheduledBlock},
    content::{self, Block, BlockMaterial, ContentEvent, Placement, State, World, WorldExtension},
    effects,
    entities::{self, EntityChange, EntityView},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    sync::{LazyLock, Mutex, OnceLock},
};

pub const ID: &str = "alexsmobs:sculk_boomer";
const RANGE: i32 = 8;
const SCAN_INTERVAL: u64 = 4;

pub fn require() -> Result<(), InterfaceUnavailable> {
    let c = content::require()?;
    c.require_extension(WorldExtension::FilteredOutline)?;
    c.require_extension(WorldExtension::Signal)?;
    block_ticks::require()?.require_neighbor()?;
    Ok(())
}

fn properties(open: bool, powered: bool) -> String {
    format!("open={open},powered={powered}")
}

pub fn place(p: Placement<'_>) -> Option<u32> {
    content::require().ok()?.state(&format!(
        "{ID}[{}]",
        properties(false, p.world.has_neighbor_signal(p.position))
    ))
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let c = content::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    let variants = [(false, false), (true, false), (false, true), (true, true)];
    let props = variants.map(|(open, powered)| properties(open, powered));
    let states = variants
        .iter()
        .zip(&props)
        .map(|(&(open, powered), properties)| State {
            properties,
            physical: "minecraft:sculk",
            // shortcut: use vanilla models until the released client art is packaged.
            model: if powered {
                "minecraft:block/sculk"
            } else if open {
                "minecraft:block/sculk_catalyst_bloom"
            } else {
                "minecraft:block/sculk_catalyst"
            },
            rotating_model: "",
            x: 0,
            y: 0,
            orientation: [0., 0., 0., 1.],
            shape: &[],
        })
        .collect::<Vec<_>>();
    c.add_block(
        reg,
        &Block {
            id: ID,
            display_name: "Sculk Boomer",
            entity: ID,
            item_model: "minecraft:block/sculk_catalyst",
            states: &states,
        },
        Some(super::feeder::place),
    )?;
    // shortcut: BlockMaterial cannot override the release's blast resistance (12).
    c.set_block_material(
        reg,
        ID,
        &BlockMaterial {
            template: "minecraft:sculk_catalyst",
            hardness: Some(3.),
            map_color: Some("color_blue"),
        },
    )?;
    block_ticks::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register::<BoomerPower>(reg, ID)
}

struct BoomerPower;

impl ScheduledBlock for BoomerPower {
    const PLACED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);
    const NEIGHBOR_CHANGED: Option<fn(World<'_>, Pos, u32)> = Some(Self::tick);

    fn tick(world: World<'_>, pos: Pos, state: u32) {
        let Ok(content) = content::require() else {
            return;
        };
        let Some(name) = content.describe_state(state) else {
            return;
        };
        if name.split('[').next() != Some(ID) {
            return;
        }
        let powered = world.has_neighbor_signal(pos);
        if powered != name.contains("powered=true")
            && let Some(next) = content.state(&format!(
                "{ID}[{}]",
                properties(name.contains("open=true"), powered)
            ))
            && world.compare_state(pos, state, next)
        {
            world.update_neighbors(Pos {
                y: pos.y - 1,
                ..pos
            });
        }
    }
}

#[derive(Default, Debug, Serialize, Deserialize)]
#[serde(default)]
struct Scream {
    #[serde(rename = "ScreamCooldown")]
    time: i32,
}

impl Scream {
    fn trigger(&mut self) {
        if self.time == 0 {
            self.time = -20;
        }
    }

    // Negative time is the expanding wave; redstone pauses it without closing
    // the block. Positive cooldown still runs while powered.
    fn step(&mut self, powered: bool, open: bool) -> (bool, Option<f64>) {
        let mut open = open;
        let mut progress = None;
        if self.time < 0 && !powered {
            self.time += 1;
            open = self.time < 0;
            if open {
                progress = Some(1. + f64::from(self.time) / 20.);
            } else {
                self.time = 100;
            }
        }
        if self.time > 0 {
            self.time -= 1;
        }
        (open, progress)
    }
}

#[derive(Default)]
struct Boomer {
    active_sensors: HashSet<Pos>,
}

type Loaded = HashMap<usize, HashMap<Pos, Boomer>>;
static LOADED: LazyLock<Mutex<Loaded>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static OFFSETS: LazyLock<Vec<Pos>> = LazyLock::new(|| {
    let mut offsets = Vec::new();
    for x in -RANGE..=RANGE {
        for y in -RANGE..=RANGE {
            for z in -RANGE..=RANGE {
                if x * x + y * y + z * z <= RANGE * RANGE {
                    offsets.push(Pos { x, y, z });
                }
            }
        }
    }
    offsets
});

fn center(pos: Pos) -> [f64; 3] {
    [
        f64::from(pos.x) + 0.5,
        f64::from(pos.y) + 0.5,
        f64::from(pos.z) + 0.5,
    ]
}

fn is_occluded(world: World<'_>, from: [f64; 3], to: [f64; 3]) -> bool {
    let from = from.map(|v| v.floor() + 0.5);
    let to = to.map(|v| v.floor() + 0.5);
    // The source tests all six slight offsets; one clear ray is sufficient.
    (0..3).all(|axis| {
        [-1., 1.].into_iter().all(|sign| {
            let mut start = from;
            start[axis] += sign * 1.0e-5;
            world
                .filtered_outline(start, to, "minecraft:occludes_vibration_signals")
                .is_none_or(|hit| hit.hit)
        })
    })
}

fn active_states(c: content::Content) -> &'static HashSet<u32> {
    static STATES: OnceLock<HashSet<u32>> = OnceLock::new();
    STATES.get_or_init(|| {
        let mut ids = HashSet::new();
        for power in 0..=15 {
            for waterlogged in [false, true] {
                let props =
                    format!("power={power},sculk_sensor_phase=active,waterlogged={waterlogged}");
                if let Some(id) = c.state(&format!("minecraft:sculk_sensor[{props}]")) {
                    ids.insert(id);
                }
                for facing in ["north", "south", "east", "west"] {
                    if let Some(id) = c.state(&format!(
                        "minecraft:calibrated_sculk_sensor[facing={facing},{props}]"
                    )) {
                        ids.insert(id);
                    }
                }
            }
        }
        ids
    })
}

fn scan(world: World<'_>, pos: Pos, c: content::Content, boomer: &mut Boomer) -> bool {
    // shortcut: the current game-event ABI only accepts a registered mob as
    // listener. Sample nearby sensor activations until a block-position
    // listener is available (up to three ticks late, including on reload).
    let positions: Vec<_> = OFFSETS
        .iter()
        .map(|p| Pos {
            x: pos.x + p.x,
            y: pos.y + p.y,
            z: pos.z + p.z,
        })
        .collect();
    let mut states = vec![0; positions.len()];
    if !world.read(&positions, &mut states) {
        return false;
    }
    let active_ids = active_states(c);
    let active: HashSet<_> = positions
        .into_iter()
        .zip(states)
        .filter_map(|(p, state)| active_ids.contains(&state).then_some(p))
        .collect();
    let trigger = active
        .difference(&boomer.active_sensors)
        .any(|&sensor| !is_occluded(world, center(pos), center(sensor)));
    boomer.active_sensors = active;
    trigger
}

fn in_wave(distance: f64, progress: f64) -> bool {
    distance < 4. * progress && distance > 3.5 * progress
}

fn knockback(view: &EntityView, x: f64, z: f64, resistance: f64) -> Option<[f64; 3]> {
    let len = x.hypot(z);
    let strength = 0.4 * (1. - resistance);
    if len <= 1e-7 || strength <= 0. {
        return None;
    }
    Some([
        view.motion[0] * 0.5 + x / len * strength,
        if view.on_ground {
            (view.motion[1] * 0.5 + strength).min(0.4)
        } else {
            view.motion[1]
        },
        view.motion[2] * 0.5 + z / len * strength,
    ])
}

fn wave(world: World<'_>, pos: Pos, progress: f64) {
    let Ok(es) = entities::require() else { return };
    // The Java AABB is centered on the integer block position, not its center.
    let [x, y, z] = [f64::from(pos.x), f64::from(pos.y), f64::from(pos.z)];
    for id in es.entities_in(
        world,
        [x - 4., y - 0.25, z - 4.],
        [x + 4., y + 0.25, z + 4.],
        -1,
    ) {
        es.with_entity(world, id, |entity| {
            let Some(view) = entity.view() else { return };
            if view.kind & entities::ENTITY_LIVING == 0 {
                return;
            }
            let dx = view.position[0] - x;
            let dz = view.position[2] - z;
            if !in_wave(0.5 + dx.hypot(dz), progress)
                || is_occluded(world, center(pos), view.position)
            {
                return;
            }
            entity.hurt("minecraft:magic", 6. + super::random(3) as f32);
            let resistance = entity
                .attribute_value("minecraft:knockback_resistance")
                .unwrap_or(0.);
            if let Some(motion) = knockback(&view, dx, dz, resistance) {
                entity.change(&EntityChange {
                    mask: entities::SET_MOTION,
                    motion,
                    ..Default::default()
                });
            }
        });
    }
}

static BOOMER_STATES: std::sync::OnceLock<[[Option<u32>; 2]; 2]> = std::sync::OnceLock::new();

fn boomer_states(c: content::Content) -> &'static [[Option<u32>; 2]; 2] {
    BOOMER_STATES.get_or_init(|| {
        [
            [
                c.state(&format!("{ID}[{}]", properties(false, false))),
                c.state(&format!("{ID}[{}]", properties(false, true))),
            ],
            [
                c.state(&format!("{ID}[{}]", properties(true, false))),
                c.state(&format!("{ID}[{}]", properties(true, true))),
            ],
        ]
    })
}

fn boomer_flags(c: content::Content, state: u32) -> Option<(bool, bool)> {
    let table = boomer_states(c);
    for (o, row) in table.iter().enumerate() {
        for (p, &id) in row.iter().enumerate() {
            if id == Some(state) {
                return Some((o == 1, p == 1));
            }
        }
    }
    None
}

pub fn tick(world: World<'_>, now: u64, events: &[ContentEvent]) {
    let mut positions = {
        let mut loaded = LOADED.lock().unwrap_or_else(|e| e.into_inner());
        if events.is_empty() && !loaded.contains_key(&world.id()) {
            return;
        }
        loaded.remove(&world.id()).unwrap_or_default()
    };
    let Ok(c) = content::require() else { return };
    for event in events {
        if event.reason != content::UNLOADED && boomer_flags(c, event.state).is_some() {
            positions.entry(event.position).or_default();
            if event.reason == content::LOADED {
                BoomerPower::tick(world, event.position, event.state);
            }
        } else {
            positions.remove(&event.position);
        }
    }
    positions.retain(|&pos, boomer| {
        let mut state = [0];
        if !world.read(&[pos], &mut state) {
            return false;
        }
        let Some((was_open, powered)) = boomer_flags(c, state[0]) else {
            return false;
        };
        let mut scream: Scream = world
            .entity(pos)
            .and_then(|raw| fastnbt::from_bytes(&raw).ok())
            .unwrap_or_default();
        let before = scream.time;
        if now.is_multiple_of(SCAN_INTERVAL) && scan(world, pos, c, boomer) {
            scream.trigger();
        }
        let (open, progress) = scream.step(powered, was_open);
        if before != scream.time
            && !fastnbt::to_bytes(&scream).is_ok_and(|raw| world.set_entity(pos, &raw))
        {
            return true;
        }
        if let Some(next) = boomer_states(c)[usize::from(open)][usize::from(powered)]
            && next != state[0]
        {
            world.compare_state(pos, state[0], next);
        }
        if !was_open
            && open
            && let Ok(fx) = effects::require()
        {
            let at = center(pos);
            let rare = super::random(100) == 0;
            let pitch = 0.9 + super::random(201) as f32 / 1000.;
            // shortcut: source sound and particle assets are not packaged yet.
            fx.play_sound(
                world,
                at,
                if rare {
                    "minecraft:entity.generic.explode"
                } else {
                    "minecraft:entity.warden.sonic_boom"
                },
                effects::SOUND_BLOCKS,
                4.,
                pitch,
            );
            fx.particles(world, "minecraft:sonic_boom", at, [0.; 3], 0., 1);
        }
        if let Some(progress) = progress {
            wave(world, pos, progress);
        }
        true
    });
    if !positions.is_empty() {
        LOADED
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(world.id(), positions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scream_pauses_on_redstone_and_cools_down_even_when_powered() {
        let mut scream = Scream::default();
        scream.trigger();
        assert_eq!(scream.step(true, false), (false, None));
        assert_eq!(scream.time, -20);
        let (open, progress) = scream.step(false, false);
        assert!(open);
        assert!((progress.unwrap() - 0.05).abs() < 1e-9);
        assert_eq!(scream.step(true, true), (true, None));
        assert_eq!(scream.time, -19);
        for _ in 0..18 {
            assert!(scream.step(false, true).0);
        }
        assert_eq!(scream.step(false, true), (false, None));
        assert_eq!(scream.time, 99);
        scream.trigger();
        assert_eq!(scream.time, 99);
        for _ in 0..99 {
            scream.step(true, false);
        }
        assert_eq!(scream.time, 0);
        scream.trigger();
        assert_eq!(scream.time, -20);
    }

    #[test]
    fn wave_is_a_strict_annulus_and_knockback_is_outward() {
        assert!(!in_wave(1.75, 0.5));
        assert!(in_wave(1.9, 0.5));
        assert!(!in_wave(2., 0.5));
        let view = EntityView {
            on_ground: true,
            ..Default::default()
        };
        assert_eq!(knockback(&view, 1., 0., 0.), Some([0.4, 0.4, 0.]));
        assert_eq!(knockback(&view, 1., 0., 1.), None);
    }

    #[test]
    fn release_recipe_and_cooldown_persistence() {
        let scream = Scream { time: -13 };
        let raw = fastnbt::to_bytes(&scream).unwrap();
        assert_eq!(fastnbt::from_bytes::<Scream>(&raw).unwrap().time, -13);
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/sculk_boomer.json"
        ))
        .unwrap();
        assert_eq!(recipe["pattern"], serde_json::json!(["FFF", "SSS", "BBB"]));
        assert_eq!(recipe["key"]["S"]["item"], "alexsmobs:skreecher_soul");
        assert_eq!(recipe["result"]["id"], ID);
        assert!(OFFSETS.len() < 4096);
        assert!(OFFSETS.contains(&Pos { x: 8, y: 0, z: 0 }));
        assert!(!OFFSETS.contains(&Pos { x: 8, y: 8, z: 0 }));
    }
}
