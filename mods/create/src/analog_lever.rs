//! Create 6.0.10's face-attached Analog Lever.
use std::{
    collections::{HashMap, HashSet},
    sync::{Mutex, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    content::{self, Block, Content, ContentEvent, Placement, State, World},
    effects::{ParticleOption, SOUND_BLOCKS},
    interaction::{BlockUseResult, RedstoneQuery, UseBlock},
    stacks::ItemDisplay,
};
use serde::{Deserialize, Serialize};

use crate::{
    DIRECTIONS, EFFECTS, StateIds,
    belt_tunnel::{read, shift},
    display_model::ModelDisplay,
    kinetics::FACES,
    steam_engine::{compose, rotate_vector, spin},
};

const ID: &str = "create:analog_lever";
const HANDLE: &str = "create:moddedmc/parts/analog_lever/handle";
const INDICATOR: &str = "create:moddedmc/parts/analog_lever/indicator";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Mount {
    facing: u8,
    /// Direction from the lever toward the supporting block.
    support: u8,
}

impl Mount {
    fn all() -> impl Iterator<Item = Self> {
        (2..6).flat_map(|facing| [0, 1, facing ^ 1].map(|support| Self { facing, support }))
    }

    fn properties(self) -> String {
        let face = match self.support {
            0 => "floor",
            1 => "ceiling",
            _ => "wall",
        };
        format!(
            "face={face},facing={}",
            DIRECTIONS[usize::from(self.facing)]
        )
    }

    fn rotations(self) -> (i16, i16) {
        let yaw = match self.facing {
            2 => 0,
            3 => 180,
            4 => 270,
            _ => 90,
        };
        match self.support {
            0 => (0, yaw),
            1 => (180, (yaw + 180) % 360),
            _ => (90, yaw),
        }
    }

    fn supported(self, world: World<'_>, pos: Pos) -> bool {
        world.face_sturdy(shift(pos, self.support), self.support ^ 1)
    }

    fn id(self, content: Content) -> Option<u32> {
        content.state(&format!("{ID}[{}]", self.properties()))
    }

    fn direct(self, side: u8) -> bool {
        side == self.support ^ 1
    }

    fn display_rotation(self) -> [f32; 4] {
        let yaw: f32 = [180.0, 0.0, 90.0, -90.0][usize::from(self.facing - 2)];
        let pitch: f32 = match self.support {
            0 => 0.0,
            1 => 180.0,
            _ => 90.0,
        };
        compose(spin(1, yaw.to_radians()), spin(0, pitch.to_radians()))
    }

    fn indicator(self, pos: Pos) -> ItemDisplay {
        ItemDisplay {
            position: [pos.x, pos.y, pos.z].map(|coordinate| f64::from(coordinate) + 0.5),
            rotation: self.display_rotation(),
            scale: 1.0,
            context: 0,
            interpolation: 0,
        }
    }

    fn handle(self, pos: Pos, value: f32) -> ItemDisplay {
        let mut display = self.indicator(pos);
        let base = display.rotation;
        let angle = spin(
            0,
            value.clamp(0.0, 15.0) / 15.0 * std::f32::consts::FRAC_PI_2,
        );
        let pivot = [0.0, -7.0 / 16.0, 0.0];
        let rotated = rotate_vector(angle, pivot);
        let translation = rotate_vector(
            base,
            [
                pivot[0] - rotated[0],
                pivot[1] - rotated[1],
                pivot[2] - rotated[2],
            ],
        );
        for (coordinate, delta) in display.position.iter_mut().zip(translation) {
            *coordinate += f64::from(delta);
        }
        display.rotation = compose(base, angle);
        display.interpolation = 1;
        display
    }

    fn particles(self, world: World<'_>, pos: Pos, scale: f32) {
        let Some(effects) = EFFECTS.get() else {
            return;
        };
        let facing = FACES[usize::from(self.facing ^ 1)];
        let support = FACES[usize::from(self.support)];
        let coords = [pos.x, pos.y, pos.z];
        let position = std::array::from_fn(|i| {
            f64::from(coords[i]) + 0.5 + 0.1 * f64::from(facing[i]) + 0.2 * f64::from(support[i])
        });
        effects.particles_with_options(
            world,
            "minecraft:dust",
            position,
            [0.0; 3],
            0.0,
            1,
            ParticleOption::Dust {
                rgb: [255, 0, 0],
                scale,
            },
            None,
        );
    }
}

#[derive(Default)]
pub(crate) struct Visual {
    handle: ModelDisplay,
    indicator: ModelDisplay,
    value: f32,
    last: Option<(Mount, i32)>,
}

impl Visual {
    fn clear(&mut self, world: World<'_>) {
        self.handle.clear(world);
        self.indicator.clear(world);
    }

    fn tick(&mut self, world: World<'_>, pos: Pos, mount: Mount, strength: i32, time: u64) {
        let previous = self.value;
        self.value += (strength as f32 - self.value) * 0.2;
        if (self.value - strength as f32).abs() < 0.01 {
            self.value = strength as f32;
        }
        if previous != self.value || self.last != Some((mount, strength)) || time.is_multiple_of(20)
        {
            self.handle
                .show_interpolated(world, HANDLE, &mount.handle(pos, self.value), 1);
            let progress = self.value / 15.0;
            let red = (44.0 + 161.0 * progress) as i32;
            let green = (3.0 * (1.0 - progress)) as i32;
            let rgb = (red << 16) | (green << 8);
            let item = fastnbt::nbt!({
                "id": "minecraft:paper",
                "count": 1i32,
                "components": {
                    "minecraft:item_model": INDICATOR,
                    "minecraft:custom_model_data": {"colors": [rgb]}
                }
            });
            if let Ok(bytes) = fastnbt::to_bytes(&item) {
                let key = format!("{INDICATOR}/{rgb}");
                self.indicator
                    .show_stack(world, &key, &bytes, &mount.indicator(pos));
            }
            self.last = Some((mount, strength));
        }
    }
}

pub(crate) fn register(
    content: Content,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    let rows: Vec<_> = Mount::all()
        .map(|mount| {
            let props = mount.properties();
            let physical = format!("minecraft:lever[{props},powered=false]");
            (mount, props, physical)
        })
        .collect();
    let states: Vec<_> = rows
        .iter()
        .map(|(mount, properties, physical)| {
            let (x, y) = mount.rotations();
            State {
                properties,
                physical,
                model: "",
                rotating_model: "create:block/analog_lever/block",
                x: 0,
                y: 0,
                orientation: crate::directed_detector::orientation(x, y),
                shape: &[],
            }
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: ID,
            display_name: "Analog Lever",
            entity: ID,
            item_model: "create:item/analog_lever",
            states: &states,
        },
        Some(crate::placed_state),
    )
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for mount in Mount::all() {
        states.add(content, ID, &mount.properties(), None);
        if let Some(id) = mount.id(content) {
            states.analog_levers.insert(id, mount);
        }
    }
}

/// FaceAttachedHorizontalDirectionalBlock tries every nearest looking direction until it
/// finds a sturdy attachment face.
pub(crate) fn place(args: Placement<'_>) -> Option<u32> {
    let content = *crate::CONTENT.get()?;
    let (sy, cy) = args.yaw.to_radians().sin_cos();
    let (sp, cp) = args.pitch.to_radians().sin_cos();
    let (x, y, z) = (-sy * cp, -sp, cy * cp);
    let mut nearest = [
        (if x > 0.0 { 5 } else { 4 }, x.abs()),
        (if z > 0.0 { 3 } else { 2 }, z.abs()),
        (if y > 0.0 { 1 } else { 0 }, y.abs()),
    ];
    nearest.sort_by(|a, b| b.1.total_cmp(&a.1));
    let faces = nearest.map(|(face, _)| face);
    faces
        .into_iter()
        .chain(faces.into_iter().rev().map(|face| face ^ 1))
        .map(|support| Mount {
            support,
            facing: if support < 2 {
                crate::nearest_looking_direction(args.yaw, 0.0)
            } else {
                support ^ 1
            },
        })
        .find(|mount| mount.supported(args.world, args.position))?
        .id(content)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct LeverData {
    #[serde(rename = "State")]
    strength: i32,
    #[serde(rename = "ChangeTimer")]
    timer: i32,
}

impl LeverData {
    fn load(world: World<'_>, pos: Pos) -> Self {
        let mut data: Self = world
            .entity(pos)
            .and_then(|bytes| fastnbt::from_bytes(&bytes).ok())
            .unwrap_or_default();
        data.strength = data.strength.clamp(0, 15);
        data.timer = data.timer.clamp(0, 15);
        data
    }

    fn save(self, world: World<'_>, pos: Pos) -> bool {
        fastnbt::to_bytes(&self).is_ok_and(|bytes| world.set_entity(pos, &bytes))
    }

    fn change(&mut self, back: bool) {
        let next = (self.strength + if back { -1 } else { 1 }).clamp(0, 15);
        if next != self.strength {
            self.strength = next;
            self.timer = 15;
        }
    }

    /// Java exposes the new strength immediately, but delays neighbor notification for
    /// fifteen ticks after the last actual change.
    fn tick(&mut self) -> bool {
        if self.timer == 0 {
            return false;
        }
        self.timer -= 1;
        self.timer == 0
    }
}

#[derive(Default)]
struct Loaded {
    levers: HashMap<Pos, LeverData>,
    pending: HashSet<Pos>,
}

static LOADED: Mutex<Option<HashMap<usize, Loaded>>> = Mutex::new(None);

fn cached(world: World<'_>, pos: Pos) -> Option<LeverData> {
    LOADED
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .as_ref()?
        .get(&world.id())?
        .levers
        .get(&pos)
        .copied()
}

fn remember(world: World<'_>, pos: Pos, data: LeverData) {
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let level = loaded
        .get_or_insert_with(HashMap::new)
        .entry(world.id())
        .or_default();
    level.levers.insert(pos, data);
    if data.timer > 0 {
        level.pending.insert(pos);
    } else {
        level.pending.remove(&pos);
    }
}

fn forget(world: World<'_>, pos: Pos) -> Option<LeverData> {
    let mut loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
    let level = loaded.as_mut()?.get_mut(&world.id())?;
    level.pending.remove(&pos);
    level.levers.remove(&pos)
}

fn notify(world: World<'_>, pos: Pos, mount: Mount) {
    world.update_neighbors(pos);
    world.update_neighbors(shift(pos, mount.support));
}

pub(crate) fn signal(mount: Mount, query: &RedstoneQuery<'_>) -> u8 {
    if query.direct && !mount.direct(query.direction) {
        return 0;
    }
    cached(query.world, query.position).map_or(0, |data| data.strength as u8)
}

pub(crate) fn event(
    world: World<'_>,
    states: &StateIds,
    visuals: &mut HashMap<Pos, Visual>,
    event: &ContentEvent,
) {
    let pos = event.position;
    let mount = (event.reason != content::UNLOADED)
        .then(|| states.analog_levers.get(&read(world, pos)).copied())
        .flatten();
    if let Some(mount) = mount {
        visuals.entry(pos).or_default();
        if cached(world, pos).is_none() {
            let data = LeverData::load(world, pos);
            remember(world, pos, data);
            // Restore the signal cache before notifying dependent neighbors on chunk load.
            if data.strength != 0 && data.timer == 0 {
                notify(world, pos, mount);
            }
        }
        if event.reason == content::NEIGHBOR_CHANGED
            && read(world, shift(pos, mount.support)) != content::UNLOADED_STATE
            && !mount.supported(world, pos)
        {
            world.destroy(pos, true);
        }
    } else {
        if let Some(mut visual) = visuals.remove(&pos) {
            visual.clear(world);
        }
        if let Some(data) = forget(world, pos)
            && event.reason != content::UNLOADED
            && data.strength != 0
            && let Some(&mount) = states.analog_levers.get(&event.previous)
        {
            notify(world, pos, mount);
        }
    }
}

pub(crate) fn tick(
    world: World<'_>,
    states: &StateIds,
    visuals: &mut HashMap<Pos, Visual>,
    time: u64,
) {
    let positions: Vec<_> = {
        let loaded = LOADED.lock().unwrap_or_else(PoisonError::into_inner);
        loaded
            .as_ref()
            .and_then(|levels| levels.get(&world.id()))
            .map(|level| level.pending.iter().copied().collect())
            .unwrap_or_default()
    };
    for pos in positions {
        let Some(&mount) = states.analog_levers.get(&read(world, pos)) else {
            forget(world, pos);
            continue;
        };
        let Some(mut data) = cached(world, pos) else {
            continue;
        };
        let notify_neighbors = data.tick();
        if data.save(world, pos) {
            remember(world, pos, data);
            if notify_neighbors {
                notify(world, pos, mount);
            }
        }
    }
    visuals.retain(|&pos, visual| {
        let Some(&mount) = states.analog_levers.get(&read(world, pos)) else {
            visual.clear(world);
            return false;
        };
        let strength = cached(world, pos).map_or(0, |data| data.strength);
        visual.tick(world, pos, mount, strength, time);
        true
    });
}

pub(crate) fn use_block(context: &UseBlock<'_>) -> BlockUseResult {
    if context.with_item {
        return BlockUseResult::TryEmptyHand;
    }
    let pos = context.position;
    let world = context.world;
    let mut data = cached(world, pos).unwrap_or_else(|| LeverData::load(world, pos));
    data.change(context.sneaking);
    if !data.save(world, pos) {
        return BlockUseResult::Fail;
    }
    remember(world, pos, data);
    if let Some(&mount) =
        crate::states().and_then(|states| states.analog_levers.get(&context.state))
    {
        mount.particles(world, pos, 1.0);
    }
    if let Some(effects) = EFFECTS.get() {
        effects.play_sound(
            world,
            [pos.x, pos.y, pos.z].map(|n| f64::from(n) + 0.5),
            "minecraft:block.lever.click",
            SOUND_BLOCKS,
            0.2,
            0.25 + ((data.strength + 5) as f32 / 15.0) * 0.5,
        );
    }
    BlockUseResult::Success
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn release_states_and_strong_output() {
        let mounts: Vec<_> = Mount::all().collect();
        assert_eq!(mounts.len(), 12);
        let properties: HashSet<_> = mounts.iter().map(|mount| mount.properties()).collect();
        assert_eq!(properties.len(), 12);
        for mount in mounts {
            assert_eq!((0..6).filter(|&side| mount.direct(side)).count(), 1);
            assert!(mount.direct(mount.support ^ 1));
        }
    }

    #[test]
    fn clamped_clicks_delay_notification_from_last_change() {
        let mut data = LeverData::default();
        data.change(true);
        assert_eq!(data, LeverData::default());
        data.change(false);
        assert_eq!(data.strength, 1);
        for _ in 0..7 {
            assert!(!data.tick());
        }
        data.change(false);
        assert_eq!(data.strength, 2);
        for _ in 0..14 {
            assert!(!data.tick());
        }
        assert!(data.tick());
        assert!(!data.tick());
        for _ in 0..30 {
            data.change(false);
        }
        assert_eq!(data.strength, 15);
        assert!(!data.tick());
        data.change(false);
        assert_eq!(data.timer, 14);
    }

    #[test]
    fn saved_pending_change_uses_original_nbt_keys() {
        let mut data = LeverData::default();
        data.change(false);
        for _ in 0..4 {
            assert!(!data.tick());
        }
        let bytes = fastnbt::to_bytes(&data).unwrap();
        let fields: HashMap<String, i32> = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(fields.get("State"), Some(&1));
        assert_eq!(fields.get("ChangeTimer"), Some(&11));
        let mut restored: LeverData = fastnbt::from_bytes(&bytes).unwrap();
        for _ in 0..10 {
            assert!(!restored.tick());
        }
        assert!(restored.tick());
        assert_eq!(restored.strength, 1);
    }
}
