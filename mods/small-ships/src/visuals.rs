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
        for kind in TYPES {
            for (part, carrier) in [("hull", "oak_boat"), ("sail", "white_banner")] {
                items.add_item(
                    registry,
                    &Item {
                        id: &format!("smallships:rig_{kind}_{part}"),
                        model: &format!("minecraft:item/{carrier}"),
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sinking_rig_retains_heading_and_final_release_pose() {
        use crate::damage::Wreck;

        let close = |actual: [f32; 4], expected: [f32; 4]| {
            for (a, b) in actual.into_iter().zip(expected) {
                assert!((a - b).abs() < 1e-5, "{actual:?} != {expected:?}");
            }
        };
        let (s, c) = (-45_f32).to_radians().sin_cos();
        close(rig_rotation(90., Wreck::Afloat), [0., s, 0., c]);
        for (animation, angle, axis) in [(0, -36_f32, 0), (1, 36., 0), (2, -52., 2), (3, 20., 1)] {
            let (s, c) = (angle.to_radians() / 2.).sin_cos();
            let mut expected = [0., 0., 0., c];
            expected[axis] = s;
            close(rig_rotation(0., Wreck::Sunken { animation }), expected);
            close(
                rig_rotation(
                    90.,
                    Wreck::Sinking {
                        animation,
                        ticks: 0,
                    },
                ),
                rig_rotation(90., Wreck::Afloat),
            );
        }
        let [pitch, roll, slew] = (Wreck::Sinking {
            animation: 0,
            ticks: 130,
        })
        .sinking_angles();
        assert!((pitch + 9.).abs() < 1e-5);
        assert!((roll - 6.).abs() < 1e-5);
        assert!(slew.abs() < 1e-5);
    }

    #[test]
    fn appearance_uses_release_stages_and_rig_identity() {
        let mut ship = Ship::new(1, 0, 0.).unwrap();
        ship.sail = 3;
        let appearance = Appearance::new(
            &ship,
            &[0.6, 0.6],
            Mount {
                id: 42,
                uuid: [0x12; 16],
                helm: Some(17),
            },
        );
        assert_eq!(appearance.cargo, 3);
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&appearance.stack(true)).unwrap();
        assert_eq!(stack["id"], Value::String("smallships:rig_cog_sail".into()));
        let Value::Compound(components) = &stack["components"] else {
            panic!("missing components")
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!("missing rig data")
        };
        assert_eq!(
            data["moddedmc:rig_clip"],
            Value::String("animation.smallships.stage_3".into())
        );
        assert_eq!(data["moddedmc:rig_mount"], Value::Int(42));
        assert!(!data.contains_key("moddedmc:mounted_camera"));
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&appearance.stack(false)).unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("missing components")
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!("missing rig data")
        };
        let Value::Compound(camera) = &data["moddedmc:mounted_camera"] else {
            panic!("missing camera profile")
        };
        assert_eq!(camera["version"], Value::Int(1));
        assert_eq!(camera["driver"], Value::Int(17));
        assert_eq!(camera["mount_uuid"], Value::String("12".repeat(16)));
        assert_eq!(camera["initial_zoom"], Value::Float(6.));
        // Sailable.java:104-110 and SailDamage.java:82-86.
        ship.sail_color = 14;
        ship.sail_health = Some(25.);
        let dyed = Appearance::new(&ship, &[0.; 2], appearance.mount);
        assert!(dyed != appearance);
        let stack: HashMap<String, Value> = fastnbt::from_bytes(&dyed.stack(true)).unwrap();
        let Value::Compound(components) = &stack["components"] else {
            panic!("missing components")
        };
        let Value::Compound(data) = &components["minecraft:custom_data"] else {
            panic!("missing rig data")
        };
        assert_eq!(
            data["moddedmc:rig_texture"],
            Value::String("red_damaged".into())
        );
    }

    #[test]
    fn manifest_requires_all_seven_release_hulls() {
        for cloth in [None, Some(1)] {
            let mut manifest = serde_json::json!({"release":"2.0.2","hulls":TYPES});
            if let Some(version) = cloth {
                manifest["cloth"] = version.into();
            }
            assert_eq!(
                release_manifest(&serde_json::to_vec(&manifest).unwrap()),
                Some(cloth.is_some())
            );
        }
        assert_eq!(
            release_manifest(br#"{"release":"2.0.2","hulls":["cog"]}"#),
            None
        );
    }
}
