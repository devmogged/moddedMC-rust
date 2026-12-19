//! The release hull's neutral pose on a stock-client display. The loaded
//! native actor remains the helm, collision box and saved identity.
use std::{
    collections::BTreeMap,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    abi::{EntityView, ItemDisplay},
    content::World,
    items::{self, Item},
    stacks::{self, Displays},
};

const BODY: [&str; 4] = ["new", "exposed", "weathered", "oxidized"];
const GLOW: &str = "glow";
static DISPLAYS: OnceLock<Displays> = OnceLock::new();
static LIVE: Mutex<BTreeMap<[u8; 16], Rig>> = Mutex::new(BTreeMap::new());

#[derive(Default)]
struct Rig {
    body: Option<i32>,
    lamps: Option<i32>,
    pose: Option<ItemDisplay>,
    patina: Option<u8>,
}

pub(crate) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = DISPLAYS.set(stacks::require_displays()?);
    Ok(())
}

pub(crate) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let items = items::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for variant in BODY.into_iter().chain([GLOW]) {
        items.add_item(
            registry,
            &Item {
                id: &format!("alexscaves:submarine_display_{variant}"),
                display_name: "Submarine presentation",
                carrier: "minecraft:paper",
                model: &format!("alexscaves:item/submarine/{variant}"),
            },
        )?;
    }
    Ok(())
}

fn stack(variant: &str) -> Vec<u8> {
    fastnbt::to_bytes(&fastnbt::nbt!({
        "id": format!("alexscaves:submarine_display_{variant}"),
        "count": 1,
    }))
    .expect("fixed submarine presentation fields")
}

pub(crate) fn draw(world: World<'_>, uuid: [u8; 16], view: EntityView, patina: u8, lit: bool) {
    let Some(displays) = DISPLAYS.get() else {
        return;
    };
    let Some(&texture) = BODY.get(usize::from(patina)) else {
        return;
    };
    let mut rig = LIVE.lock().unwrap().remove(&uuid).unwrap_or_default();
    let [x, y, z] = view.position;
    let (sin, cos) = (-view.yaw.to_radians() * 0.5).sin_cos();
    // Mesh is 2/5 release scale to stay within stock item-model coordinates.
    let pose = ItemDisplay {
        position: [x, y + 1.5, z],
        rotation: [0.0, sin, 0.0, cos],
        scale: 2.5,
        context: 0,
        interpolation: 2,
    };
    if let Some(id) = rig.body
        && ((rig.pose != Some(pose) && !displays.update(world, id, &pose))
            || (rig.patina != Some(patina) && !displays.set_item(world, id, &stack(texture))))
    {
        displays.remove(world, id);
        rig.body = None;
    }
    if rig.body.is_none() {
        rig.body = displays.spawn_item(world, &stack(texture), &pose);
    }
    if lit {
        let lamps = ItemDisplay {
            scale: 2.503,
            ..pose
        };
        if let Some(id) = rig.lamps
            && rig.pose != Some(pose)
            && !displays.update(world, id, &lamps)
        {
            displays.remove(world, id);
            rig.lamps = None;
        }
        if rig.lamps.is_none() {
            rig.lamps = displays.spawn_item(world, &stack(GLOW), &lamps);
        }
    } else if let Some(id) = rig.lamps.take() {
        displays.remove(world, id);
    }
    rig.pose = Some(pose);
    rig.patina = Some(patina);
    LIVE.lock().unwrap().insert(uuid, rig);
}

pub(crate) fn unload(world: World<'_>, uuid: [u8; 16]) {
    let rig = LIVE.lock().unwrap().remove(&uuid);
    if let (Some(displays), Some(rig)) = (DISPLAYS.get(), rig) {
        for id in [rig.body, rig.lamps].into_iter().flatten() {
            displays.remove(world, id);
        }
    }
}
