//! Authoritative, viewer-private Quill corner/range snapshots. The companion
//! chases these accepted corners and computes the released local hover preview.
//! Older companions see transparent carriers, not an approximate selection.

use std::sync::OnceLock;

use moddedmc_api::{
    Pos,
    content::World,
    private_mesh::{self, Mesh, PrivateMeshes, Quad},
};

static MESHES: OnceLock<PrivateMeshes> = OnceLock::new();
const TEXTURE: &str = "moddedmc:textures/misc/quill_outline_white.png";
const TTL: u8 = 40;
const KEY: &str = "create:schematic_quill/snapshot";

pub(super) fn init() {
    if let Ok(meshes) = private_mesh::require() {
        let _ = MESHES.set(meshes);
    }
}

pub(super) fn available() -> bool {
    MESHES.get().is_some()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
enum Stage {
    Range = 1,
    First = 2,
    Volume = 3,
}

#[derive(Clone, Copy)]
pub(super) struct Frame {
    stage: Stage,
    range: u8,
    origin: [f64; 3],
    size: [f32; 3],
}

impl Frame {
    /// One stable private lease. Its zero alpha hides the transport from
    /// old companions; only the owned snapshot key decodes these RGB bits.
    fn color(self) -> u32 {
        (u32::from(self.stage as u8) << 8) | u32::from(self.range)
    }
}

fn coordinates(pos: Pos) -> [i32; 3] {
    [pos.x, pos.y, pos.z]
}

pub(super) fn frame(
    first: Option<Pos>,
    second: Option<Pos>,
    range: i32,
    air: Option<Pos>,
) -> Option<Frame> {
    if !(1..=100).contains(&range) {
        return None;
    }
    let (stage, a, b) = match (first, second) {
        (Some(a), Some(b)) => (Stage::Volume, a, b),
        (Some(a), None) => (Stage::First, a, a),
        (None, None) => {
            let air = air?;
            (Stage::Range, air, air)
        }
        (None, Some(_)) => return None,
    };
    let (a, b) = (coordinates(a), coordinates(b));
    let min: [i32; 3] = std::array::from_fn(|axis| a[axis].min(b[axis]));
    let max: [i32; 3] = std::array::from_fn(|axis| a[axis].max(b[axis]));
    let size = std::array::from_fn::<_, 3, _>(|axis| {
        f64::from(max[axis]) - f64::from(min[axis]) + 1.0
    });
    // The existing private mesh table bounds every local coordinate at 256.
    // This includes all of the port's ordinary supported local export sides.
    if size.iter().any(|&side| !(1.0..=256.0).contains(&side)) {
        return None;
    }
    Some(Frame {
        stage,
        range: u8::try_from(range).ok()?,
        origin: min.map(f64::from),
        size: size.map(|n| n as f32),
    })
}

fn quad(points: [[f32; 3]; 4]) -> Quad {
    let uv = [[0.0, 0.0], [0.0, 1.0], [1.0, 1.0], [1.0, 0.0]];
    let vertices = std::array::from_fn(|i| {
        let [x, y, z] = points[i];
        let [u, v] = uv[i];
        [x, y, z, u, v]
    });
    Quad { vertices }
}

fn faces([x, y, z]: [f32; 3]) -> [Quad; 6] {
    [
        quad([[0., 0., z], [0., 0., 0.], [x, 0., 0.], [x, 0., z]]),
        quad([[0., y, 0.], [0., y, z], [x, y, z], [x, y, 0.]]),
        quad([[x, y, 0.], [x, 0., 0.], [0., 0., 0.], [0., y, 0.]]),
        quad([[0., y, z], [0., 0., z], [x, 0., z], [x, y, z]]),
        quad([[0., y, 0.], [0., 0., 0.], [0., 0., z], [0., y, z]]),
        quad([[x, y, z], [x, 0., z], [x, 0., 0.], [x, y, 0.]]),
    ]
}

pub(super) fn publish(world: World<'_>, actor: i32, frame: Option<Frame>) {
    let Some(meshes) = MESHES.get() else { return };
    if frame.is_some_and(|frame| {
        meshes.show(
            world,
            actor,
            KEY,
            &Mesh {
                texture: TEXTURE,
                origin: frame.origin,
                color: frame.color(),
                ttl: TTL,
                first_person_only: false,
                quads: &faces(frame.size),
            },
        )
    }) {
        return;
    }
    // No valid current image (including the Host's real proximity refusal).
    meshes.clear(world, actor, KEY);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snapshots_keep_exact_real_corners_range_and_bounded_box() -> Result<(), &'static str> {
        let a = Pos { x: -3, y: 90, z: 7 };
        let b = Pos { x: 2, y: 88, z: 7 };
        let first = frame(Some(a), None, 10, None).ok_or("first")?;
        assert_eq!(first.color(), 0x020a);
        assert_eq!(first.origin, [-3., 90., 7.]);
        assert_eq!(first.size, [1.; 3]);
        let complete = frame(Some(a), Some(b), 12, None).ok_or("complete")?;
        assert_eq!(complete.color(), 0x030c);
        assert_eq!(complete.origin, [-3., 88., 7.]);
        assert_eq!(complete.size, [6., 3., 1.]);
        let range = frame(None, None, 20, Some(b)).ok_or("range")?;
        assert_eq!(range.color(), 0x0114);
        assert_eq!(KEY, "create:schematic_quill/snapshot");
        assert_eq!(range.size, [1.; 3]);
        assert!(frame(None, Some(a), 10, None).is_none());
        assert!(frame(Some(a), None, 101, None).is_none());
        assert!(frame(Some(a), Some(Pos { x: 400, ..a }), 10, None).is_none());
        assert_eq!(faces(complete.size).len(), 6);
        Ok(())
    }
}
