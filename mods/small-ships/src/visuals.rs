//! Optional release hull and canvas displays, driven by authoritative ship state.
use crate::{
    RegistrationError, Registry, cargo,
    ship::{Ship, TYPES, WOODS},
};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable,
    abi::ItemDisplay,
    content::World,
    items::{Item, Items},
    resources::{self, Resources},
    stacks::{self, Displays},
};
use std::{collections::HashMap, sync::OnceLock};

static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static RESOURCES: OnceLock<Resources> = OnceLock::new();
static ASSETS: OnceLock<Option<bool>> = OnceLock::new();
const MANIFEST: &str = "smallships:client_rigs/manifest.0.bin";
const CAMERA_ANCHOR: &str = "smallships:camera_anchor";

#[derive(Default)]
pub struct LiveRig {
    ids: [Option<i32>; 2],
    appearance: Option<Appearance>,
    camera: Option<(i32, Mount, [f64; 3])>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Appearance {
    kind: usize,
    wood: usize,
    sail: u8,
    sail_color: u8,
    sail_condition: crate::damage::SailCondition,
    cargo: u8,
    mount: Mount,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mount {
    pub id: i32,
    pub uuid: [u8; 16],
    pub helm: Option<i32>,
}

impl Mount {
    fn camera_data(self) -> HashMap<String, Value> {
        let uuid: String = self.uuid.iter().map(|byte| format!("{byte:02x}")).collect();
        let driver = self.helm.unwrap_or(-1);
        HashMap::from([
            ("moddedmc:rig_mount".into(), Value::Int(self.id)),
            ("smallships:mount_uuid".into(), Value::String(uuid.clone())),
            ("smallships:helm".into(), Value::Int(driver)),
            (
                "moddedmc:mounted_camera".into(),
                Value::Compound(HashMap::from([
                    ("version".into(), Value::Int(1)),
                    ("mount_uuid".into(), Value::String(uuid)),
                    ("driver".into(), Value::Int(driver)),
                    ("min_zoom".into(), Value::Float(5.)),
                    ("initial_zoom".into(), Value::Float(6.)),
                    ("max_zoom".into(), Value::Float(20.)),
                ])),
            ),
        ])
    }
}

fn display_stack(id: &str, data: HashMap<String, Value>) -> Vec<u8> {
    fastnbt::to_bytes(&HashMap::from([
        ("id", Value::String(id.to_owned())),
        ("count", Value::Int(1)),
        (
            "components",
            Value::Compound(HashMap::from([(
                "minecraft:custom_data".to_owned(),
                Value::Compound(data),
            )])),
        ),
    ]))
    .expect("fixed ship display stack fields")
}

impl Appearance {
    fn new(ship: &Ship, fills: &[f64], mount: Mount) -> Self {
        let fill = cargo::fill_fraction(fills);
        Self {
            kind: ship.kind,
            wood: ship.wood,
            sail: ship.sail,
            sail_color: ship.sail_color,
            sail_condition: crate::damage::sail_condition(ship),
            mount,
            cargo: [0.15, 0.30, 0.60, 0.90]
                .into_iter()
                .filter(|limit| fill >= *limit)
                .count() as u8,
        }
    }

    fn stack(self, sail: bool) -> Vec<u8> {
        let (part, stage, texture) = if sail {
            let color = crate::ship::SAIL_COLORS[usize::from(self.sail_color)];
            let texture = if self.sail_condition == crate::damage::SailCondition::Torn {
                format!("{color}_damaged")
            } else {
                color.to_owned()
            };
            ("sail", self.sail, texture)
        } else {
            ("hull", self.cargo, WOODS[self.wood].to_owned())
        };
        let mut data = HashMap::from([
            (
                "moddedmc:rig_clip".to_owned(),
                Value::String(format!("animation.smallships.stage_{stage}")),
            ),
            ("moddedmc:rig_texture".to_owned(), Value::String(texture)),
            ("moddedmc:rig_mount".to_owned(), Value::Int(self.mount.id)),
        ]);
        if !sail {
            data.extend(self.mount.camera_data());
        }
        display_stack(&format!("smallships:rig_{}_{part}", TYPES[self.kind]), data)
    }
}

pub fn start() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    if cfg!(feature = "original-rigs") {
        let _ = RESOURCES.set(resources::require()?);
    }
    Ok(())
}

pub fn register(items: Items, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    items.add_item(
        registry,
        &Item {
            id: CAMERA_ANCHOR,
            model: "smallships:item/camera_anchor",
            carrier: "minecraft:paper",
            display_name: "Ship camera",
        },
    )?;
    if cfg!(feature = "original-rigs") {
        let sail = crate::item_model("smallships:cotton_sails", "paper");
        for kind in TYPES {
            for (part, model) in [("hull", "minecraft:item/oak_boat"), ("sail", sail.as_str())] {
                items.add_item(
                    registry,
                    &Item {
                        id: &format!("smallships:rig_{kind}_{part}"),
                        model,
                        carrier: "minecraft:paper",
                        display_name: "Ship presentation",
                    },
                )?;
            }
        }
    }
    Ok(())
}

fn release_manifest(bytes: &[u8]) -> Option<bool> {
    let manifest: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let hulls = manifest["hulls"].as_array()?;
    if manifest["release"] != "2.0.2"
        || hulls.len() != TYPES.len()
        || !hulls.iter().zip(TYPES).all(|(a, b)| a == b)
    {
        return None;
    }
    Some(manifest["cloth"] == 1)
}

fn release_assets() -> Option<bool> {
    let resources = RESOURCES.get().filter(|r| r.generation() != 0)?;
    *ASSETS.get_or_init(|| {
        resources
            .read(MANIFEST)
            .and_then(|bytes| release_manifest(&bytes))
    })
}

pub(crate) fn release_cloth() -> bool {
    release_assets() == Some(true)
}

// ShipRenderer.java:374-383 rotates about the model origin in Y, X, -Z order.
// Compose that local pose after the existing hull heading.
pub(crate) fn rig_rotation(yaw: f32, wreck: crate::damage::Wreck) -> [f32; 4] {
    let [pitch, roll, slew] = wreck.sinking_angles();
    let (sy, cy) = ((slew - yaw).to_radians() / 2.).sin_cos();
    let (sx, cx) = (pitch.to_radians() / 2.).sin_cos();
    let (sz, cz) = (-roll.to_radians() / 2.).sin_cos();
    [
        cy * sx * cz + sy * cx * sz,
        sy * cx * cz - cy * sx * sz,
        cy * cx * sz - sy * sx * cz,
        cy * cx * cz + sy * sx * sz,
    ]
}

impl LiveRig {
    pub fn remove(&mut self, world: World<'_>) {
        self.remove_camera(world);
        if let Some(displays) = DISPLAYS.get() {
            for id in self.ids.iter_mut().filter_map(Option::take) {
                displays.remove(world, id);
            }
        }
        self.appearance = None;
    }

    fn remove_camera(&mut self, world: World<'_>) {
        if let Some((id, _, _)) = self.camera.take()
            && let Some(displays) = DISPLAYS.get()
        {
            displays.remove(world, id);
        }
    }

    pub fn fallback_camera(&mut self, world: World<'_>, mount: Option<Mount>, position: [f64; 3]) {
        let Some(mount) = mount else {
            self.remove_camera(world);
            return;
        };
        let Some(displays) = DISPLAYS.get() else {
            return;
        };
        let frame = ItemDisplay {
            position,
            rotation: [0., 0., 0., 1.],
            scale: 1.,
            context: 0,
            interpolation: 0,
        };
        if let Some((id, last_mount, last_position)) = self.camera {
            if (last_position == position || displays.update(world, id, &frame))
                && (last_mount == mount
                    || displays.set_item(
                        world,
                        id,
                        &display_stack(CAMERA_ANCHOR, mount.camera_data()),
                    ))
            {
                self.camera = Some((id, mount, position));
                return;
            }
            self.remove_camera(world);
        }
        self.camera = displays
            .spawn_item(
                world,
                &display_stack(CAMERA_ANCHOR, mount.camera_data()),
                &frame,
            )
            .map(|id| (id, mount, position));
    }

    pub fn draw(
        &mut self,
        world: World<'_>,
        mount: Mount,
        ship: &Ship,
        position: [f64; 3],
        fills: &[f64],
    ) -> bool {
        let Some(displays) = DISPLAYS.get().filter(|_| release_assets().is_some()) else {
            return false;
        };
        self.remove_camera(world);
        let appearance = Appearance::new(ship, fills, mount);
        let frame = ItemDisplay {
            position,
            rotation: rig_rotation(ship.yaw, ship.wreck),
            scale: 1.,
            context: 0,
            interpolation: 2,
        };
        for index in 0..2 {
            let is_sail = index == 1;
            if is_sail && appearance.sail_condition == crate::damage::SailCondition::Destroyed {
                if let Some(id) = self.ids[index].take() {
                    displays.remove(world, id);
                }
                continue;
            }
            if let Some(id) = self.ids[index].filter(|&id| displays.update(world, id, &frame)) {
                if self.appearance != Some(appearance)
                    && !displays.set_item(world, id, &appearance.stack(is_sail))
                {
                    self.remove(world);
                    return false;
                }
            } else {
                self.ids[index] = displays.spawn_item(world, &appearance.stack(is_sail), &frame);
                if self.ids[index].is_none() {
                    self.remove(world);
                    return false;
                }
            }
        }
        self.appearance = Some(appearance);
        true
    }
}
