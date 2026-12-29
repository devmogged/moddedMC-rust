//! Create 6.0.10 sliding and folding door states and shapes.

use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock, PoisonError},
};

use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_physics::BlockPhysics,
    content::{Block, BlockMaterial, CollisionBox, Content, ShapeBox, State, VanillaDoorSelectors},
    services::create_doors::Door,
};

use crate::{
    StateIds,
    collider::Collider,
    contraption::PaletteEntry,
    kinetics::offset,
    sliding_door_visual::{DoorPose, StationaryState},
};

struct Family {
    path: &'static str,
    name: &'static str,
    map_color: &'static str,
    sound: &'static str,
    folds: bool,
}

struct AddonDoor {
    display_models: String,
    folds: bool,
}

static REGISTERING: Mutex<Option<Vec<(String, AddonDoor)>>> = Mutex::new(Some(Vec::new()));
static ADDONS: OnceLock<HashMap<String, AddonDoor>> = OnceLock::new();

fn addons() -> &'static HashMap<String, AddonDoor> {
    ADDONS.get_or_init(|| {
        REGISTERING
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_default()
            .into_iter()
            .collect()
    })
}

const DOORS: [Family; 5] = [
    Family {
        path: "andesite_door",
        name: "Andesite Door",
        map_color: "stone",
        sound: "minecraft:stone",
        folds: true,
    },
    Family {
        path: "brass_door",
        name: "Brass Door",
        map_color: "terracotta_yellow",
        sound: "minecraft:stone",
        folds: false,
    },
    Family {
        path: "copper_door",
        name: "Copper Door",
        map_color: "color_orange",
        sound: "minecraft:stone",
        folds: true,
    },
    Family {
        path: "train_door",
        name: "Train Door",
        map_color: "terracotta_cyan",
        sound: "minecraft:netherite_block",
        folds: false,
    },
    Family {
        path: "framed_glass_door",
        name: "Framed Glass Door",
        map_color: "none",
        sound: "minecraft:glass",
        folds: false,
    },
];

#[derive(Clone, Copy)]
struct Variant {
    direction: usize,
    right: bool,
    upper: bool,
    open: bool,
    powered: bool,
    visible: bool,
}

impl Variant {
    fn at(index: usize) -> Self {
        Self {
            direction: index / 32,
            right: index & 16 != 0,
            upper: index & 8 != 0,
            open: index & 4 != 0,
            powered: index & 2 != 0,
            visible: index & 1 == 0,
        }
    }

    fn selectors(self) -> VanillaDoorSelectors {
        VanillaDoorSelectors::for_state(
            self.direction,
            self.upper,
            self.right,
            self.open,
            self.powered,
        )
    }

    fn properties(self, physical: &str) -> String {
        format!("{physical},visible={}", self.visible)
    }

    fn special_model(self) -> bool {
        self.open || !self.visible
    }
}

pub(crate) fn visual_model(id: &str) -> Option<(&'static str, bool, bool)> {
    if let Some(family) = family(id) {
        return Some((family.path, family.folds, false));
    }
    let addon = addons().get(id)?;
    Some((&addon.display_models, addon.folds, true))
}

pub(crate) fn add_states(content: Content, states: &mut StateIds) {
    for family in &DOORS {
        let block = format!("create:{}", family.path);
        add_block_states(content, states, &block, family.path, family.folds, false);
    }
    for (block, door) in addons() {
        add_block_states(
            content,
            states,
            block,
            &door.display_models,
            door.folds,
            true,
        );
    }
}

fn add_block_states(
    content: Content,
    states: &mut StateIds,
    block: &str,
    models: &'static str,
    folds: bool,
    addon: bool,
) {
    for (state, windowed) in variants(addon).filter(|(state, _)| !state.upper) {
        let props = properties(state, state.selectors().properties, windowed);
        if let Some(id) = content.state(&format!("{block}[{props}]")) {
            states.sliding_doors.insert(
                id,
                StationaryState {
                    pose: DoorPose::new(models, folds, state.direction, state.right)
                        .with_addon_model(windowed),
                    open: state.open,
                    special_model: state.special_model(),
                },
            );
        }
    }
}

fn variants(windows: bool) -> impl Iterator<Item = (Variant, Option<bool>)> {
    let per_state = 1 + usize::from(windows);
    (0..128 * per_state).map(move |i| {
        (
            Variant::at(i / per_state),
            windows.then_some(i % per_state != 0),
        )
    })
}

fn properties(state: Variant, physical: &str, windowed: Option<bool>) -> String {
    let mut props = state.properties(physical);
    if let Some(windowed) = windowed {
        props.push_str(if windowed {
            ",windowed=true"
        } else {
            ",windowed=false"
        });
    }
    props
}

fn family(id: &str) -> Option<&'static Family> {
    let path = id.strip_prefix("create:")?;
    DOORS.iter().find(|family| family.path == path)
}

pub fn is_door(id: &str) -> bool {
    visual_model(id).is_some()
}

pub fn attaches_to(entry: &PaletteEntry, face: usize) -> bool {
    is_door(&entry.name)
        && (face == 1
            || face == 0
                && entry
                    .properties
                    .get("half")
                    .is_some_and(|half| half == "lower"))
}

pub fn counterpart(entry: &PaletteEntry, pos: Pos) -> Option<Pos> {
    let dy = match entry.properties.get("half")?.as_str() {
        "lower" => 1,
        "upper" => -1,
        _ => return None,
    };
    Some(offset(pos, [0, dy, 0]))
}

pub fn pair_position(entry: &PaletteEntry, pos: Pos) -> Option<Pos> {
    let clockwise = match entry.properties.get("facing")?.as_str() {
        "north" => [1, 0, 0],
        "east" => [0, 0, 1],
        "south" => [-1, 0, 0],
        "west" => [0, 0, -1],
        _ => return None,
    };
    let side = match entry.properties.get("hinge")?.as_str() {
        "left" => clockwise,
        "right" => clockwise.map(|component| -component),
        _ => return None,
    };
    Some(offset(pos, side))
}

pub fn is_pair(entry: &PaletteEntry, neighbor: &PaletteEntry) -> bool {
    entry.name == neighbor.name
        && entry.properties.get("half") == neighbor.properties.get("half")
        && entry.properties.get("hinge") != neighbor.properties.get("hinge")
        && entry.properties.get("facing") == neighbor.properties.get("facing")
        && entry.properties.get("open") == neighbor.properties.get("open")
}

pub fn set_moving_state(entry: &mut PaletteEntry, open: bool) {
    entry.properties.insert("open".into(), open.to_string());
    entry.properties.insert("visible".into(), "false".into());
}

pub fn display_state(entry: &PaletteEntry) -> Option<u32> {
    let mut display = entry.clone();
    display
        .properties
        .insert("visible".into(), (!is_open(entry)?).to_string());
    display.state()
}

pub fn is_open(entry: &PaletteEntry) -> Option<bool> {
    entry.properties.get("open")?.parse().ok()
}

pub fn collider(entry: &PaletteEntry) -> Option<Collider> {
    let (_, folds, _) = visual_model(&entry.name)?;
    let facing = entry.properties.get("facing")?;
    let direction = ["north", "east", "south", "west"]
        .iter()
        .position(|key| key == facing)?;
    let shape = if is_open(entry)? {
        opened_shape(direction, entry.properties.get("hinge")? == "right", folds)
    } else {
        let (min, max) = match direction {
            0 => ([0, 0, 13], [16, 16, 16]),
            1 => ([0, 0, 0], [3, 16, 16]),
            2 => ([0, 0, 0], [16, 16, 3]),
            _ => ([13, 0, 0], [16, 16, 16]),
        };
        ShapeBox { min, max }
    };
    Some(Collider::from_shape(CollisionBox {
        min: shape.min.map(|coordinate| f64::from(coordinate) / 16.0),
        max: shape.max.map(|coordinate| f64::from(coordinate) / 16.0),
    }))
}

fn opened_shape(facing: usize, right: bool, folds: bool) -> ShapeBox {
    // North-facing boxes from SlidingDoorShapes, rotated around the block center.
    let (mut x0, mut z0, mut x1, mut z1) = match (folds, right) {
        (false, false) => (-13, 13, 3, 16),
        (false, true) => (13, 13, 29, 16),
        (true, false) => (-3, 7, 3, 16),
        (true, true) => (13, 7, 19, 16),
    };
    for _ in 0..facing {
        (x0, z0, x1, z1) = (16 - z1, x0, 16 - z0, x1);
    }
    ShapeBox {
        min: [x0, 0, z0],
        max: [x1, 16, z1],
    }
}

pub fn register(
    content: Content,
    physics: BlockPhysics,
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    for family in DOORS {
        let path = family.path;
        let id = format!("create:{path}");
        register_block(
            content,
            registry,
            &Door {
                id: &id,
                display_name: family.name,
                block_models: &format!("create:block/{path}/"),
                item_model: &format!("create:item/{path}"),
                display_models: "",
                folding: family.folds,
            },
            false,
        )?;
        content.set_block_material(
            registry,
            &id,
            &BlockMaterial {
                template: "minecraft:iron_door",
                hardness: None,
                map_color: Some(family.map_color),
            },
        )?;
        physics.set(registry, &id, 3.0, 6.0, true, family.sound)?;
    }
    Ok(())
}

pub(crate) fn register_addon(
    content: Content,
    registry: &mut Registry<'_>,
    door: &Door<'_>,
) -> Result<(), RegistrationError> {
    if !door.block_models.ends_with('/') || !door.display_models.ends_with('/') {
        return Err(RegistrationError::InvalidDefinition);
    }
    if family(door.id).is_some() {
        return Err(RegistrationError::InvalidDefinition);
    }
    let mut pending = REGISTERING.lock().unwrap_or_else(PoisonError::into_inner);
    let pending = pending
        .as_mut()
        .ok_or(RegistrationError::InvalidDefinition)?;
    if pending.iter().any(|(id, _)| id == door.id) {
        return Err(RegistrationError::DuplicateId);
    }
    register_block(content, registry, door, true)?;
    pending.push((
        door.id.to_owned(),
        AddonDoor {
            display_models: door.display_models.to_owned(),
            folds: door.folding,
        },
    ));
    Ok(())
}

fn register_block(
    content: Content,
    registry: &mut Registry<'_>,
    door: &Door<'_>,
    windows: bool,
) -> Result<(), RegistrationError> {
    let models: Vec<_> = variants(windows)
        .map(|(state, windowed)| {
            let selectors = state.selectors();
            let props = properties(state, selectors.properties, windowed);
            let physical = selectors.iron_physical;
            let model_half = if state.upper { "top" } else { "bottom" };
            let model = if state.special_model() {
                "moddedmc:block/empty".to_owned()
            } else {
                let suffix = if windowed == Some(true) {
                    "_windowed"
                } else {
                    ""
                };
                format!("{}block_{model_half}{suffix}", door.block_models)
            };
            let rotation = ((state.direction as i16 + 3) * 90) % 360;
            let shape = state
                .special_model()
                .then(|| opened_shape(state.direction, state.right, door.folding));
            (props, physical, model, rotation, shape)
        })
        .collect();
    let states: Vec<_> = models
        .iter()
        .map(|(props, physical, model, y, shape)| State {
            properties: props,
            physical,
            model,
            rotating_model: "",
            x: 0,
            y: *y,
            orientation: [0.0, 0.0, 0.0, 1.0],
            shape: shape.as_slice(),
        })
        .collect();
    content.add_block(
        registry,
        &Block {
            id: door.id,
            display_name: door.display_name,
            entity: "",
            item_model: door.item_model,
            states: &states,
        },
        None,
    )
}

#[cfg(test)]
mod tests {
    use super::{properties, variants};

    #[test]
    fn sliding_and_addon_door_selectors_keep_visible_and_windowed_ordinals() {
        for windows in [false, true] {
            let per_state = 1 + usize::from(windows);
            for (ordinal, (state, windowed)) in variants(windows).enumerate() {
                let index = ordinal / per_state;
                let facing = ["north", "east", "south", "west"][index / 32];
                let half = if index & 8 != 0 { "upper" } else { "lower" };
                let hinge = if index & 16 != 0 { "right" } else { "left" };
                let open = index & 4 != 0;
                let powered = index & 2 != 0;
                let visible = index & 1 == 0;
                let physical = format!(
                    "facing={facing},half={half},hinge={hinge},open={open},powered={powered}"
                );
                let mut expected = format!("{physical},visible={visible}");
                if windows {
                    expected.push_str(if ordinal % per_state != 0 {
                        ",windowed=true"
                    } else {
                        ",windowed=false"
                    });
                }
                let selectors = state.selectors();
                assert_eq!(selectors.properties, physical);
                assert_eq!(
                    selectors.iron_physical,
                    format!("minecraft:iron_door[{physical}]")
                );
                assert_eq!(properties(state, selectors.properties, windowed), expected);
            }
        }
    }
}
