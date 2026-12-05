use std::sync::Arc;

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{server::Server, world::World};

use crate::{lock, native};

pub static TABLE: abi::DimensionDestinationsV1 = abi::DimensionDestinationsV1 {
    size: size_of::<abi::DimensionDestinationsV1>(),
    destination,
    personal_respawn,
};

fn exact_active_world(server: &Server, dimension: &str) -> Option<Arc<World>> {
    let worlds = server.worlds.load();
    let mut matches = worlds
        .iter()
        .filter(|world| world.dimension.minecraft_name == dimension);
    let world = matches.next()?;
    (matches.next().is_none()
        && !server.stop_token.is_cancelled()
        && !world.level.cancel_token.is_cancelled())
    .then(|| Arc::clone(world))
}

unsafe extern "C" fn destination(dimension: Str, out: *mut abi::DimensionDestinationInfo) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the identifier is borrowed for the call.
    let dimension = unsafe { dimension.str() };
    let Some(world) = native::SERVER
        .get()
        .and_then(|server| exact_active_world(server, dimension))
    else {
        return false;
    };
    let level = world.level_info.load();
    let border = lock(&world.worldborder);
    let half = border.new_diameter / 2.0;
    let bounds = [
        border.center_x - half,
        border.center_z - half,
        border.center_x + half,
        border.center_z + half,
    ];
    let [west, north, east, south] = bounds;
    if !(bounds.into_iter().all(f64::is_finite) && west < east && north < south) {
        return false;
    }
    // SAFETY: the caller provides writable output for the call.
    unsafe {
        *out = abi::DimensionDestinationInfo {
            shared_spawn: abi::Pos {
                x: level.spawn_x,
                y: level.spawn_y,
                z: level.spawn_z,
            },
            min_y: world.dimension.min_y,
            max_y: world.dimension.min_y + world.dimension.height,
            border: bounds,
        };
        true
    }
}

unsafe extern "C" fn personal_respawn(
    raw: abi::PlayerRef,
    out: *mut abi::Pos,
    sink: abi::Sink,
) -> bool {
    if out.is_null() {
        return false;
    }
    // SAFETY: the online player is borrowed for the call.
    let Some(player) = (unsafe { native::player(raw) }) else {
        return false;
    };
    let Some(point) = lock(&player.respawn_point).clone() else {
        return false;
    };
    let dimension = point.dimension.minecraft_name;
    if player
        .world()
        .server
        .upgrade()
        .and_then(|server| exact_active_world(&server, dimension))
        .is_none()
    {
        return false;
    }
    // SAFETY: the output and sink are borrowed for this synchronous call.
    unsafe {
        *out = abi::Pos {
            x: point.position.0.x,
            y: point.position.0.y,
            z: point.position.0.z,
        };
        (sink.put)(sink.ctx, 0, Str::from(dimension));
        true
    }
}
