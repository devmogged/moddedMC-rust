//! Short-lived, private textured geometry rendered by the companion.

use crate::{InterfaceUnavailable, abi, content::World, require_interface};

pub use abi::PrivateMeshQuad as Quad;

#[derive(Clone, Copy)]
pub struct PrivateMeshes(&'static abi::PrivateMeshV1);

pub fn require() -> Result<PrivateMeshes, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:private_mesh v1.
    unsafe { require_interface(abi::PRIVATE_MESH, 1) }.map(PrivateMeshes)
}

/// The origin is in world coordinates; quad positions are relative to it.
pub struct Mesh<'a> {
    pub texture: &'a str,
    pub origin: [f64; 3],
    /// ARGB, with alpha in the high byte.
    pub color: u32,
    pub ttl: u8,
    pub first_person_only: bool,
    pub quads: &'a [Quad],
}

impl PrivateMeshes {
    /// Replace a named lease for a single loaded player. No world entity is created.
    pub fn show(self, world: World<'_>, player: i32, key: &str, mesh: &Mesh<'_>) -> bool {
        // SAFETY: all arguments are borrowed for this synchronous call.
        unsafe {
            (self.0.show)(
                world.raw(),
                player,
                key.into(),
                mesh.texture.into(),
                abi::Vec3(mesh.origin),
                mesh.color,
                mesh.ttl,
                mesh.first_person_only,
                mesh.quads.as_ptr(),
                mesh.quads.len(),
            )
        }
    }

    pub fn clear(self, world: World<'_>, player: i32, key: &str) -> bool {
        self.show(
            world,
            player,
            key,
            &Mesh {
                texture: "",
                origin: [0.; 3],
                color: 0,
                ttl: 0,
                first_person_only: false,
                quads: &[],
            },
        )
    }
}
