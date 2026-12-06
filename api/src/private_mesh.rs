//! Short-lived, private textured geometry rendered by the companion.

use crate::{InterfaceUnavailable, abi, content::World, require_interface};

pub use abi::PrivateMeshQuad as Quad;
pub use abi::{
    PRIVATE_MESH_FIRST_PERSON as FIRST_PERSON, PRIVATE_MESH_INTERPOLATE as INTERPOLATE,
    PRIVATE_MESH_STRIP_LIGHT as STRIP_LIGHT, PRIVATE_MESH_WORLD_LIGHT as WORLD_LIGHT,
};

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

#[derive(Clone, Copy)]
pub struct PrivateMeshesV2(&'static abi::PrivateMeshV2);

pub fn require_v2() -> Result<PrivateMeshesV2, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:private_mesh v2.
    unsafe { require_interface(abi::PRIVATE_MESH, 2) }.map(PrivateMeshesV2)
}

impl PrivateMeshesV2 {
    /// Set an explicitly world-lit and/or interpolated lease. The caller
    /// supplies INTERPOLATE only for continuous updates with stable topology.
    /// Omit it for discontinuous snaps. FIRST_PERSON is derived from mesh.
    pub fn show(
        self,
        world: World<'_>,
        player: i32,
        key: &str,
        mesh: &Mesh<'_>,
        flags: u8,
    ) -> bool {
        let flags = (flags & !FIRST_PERSON) | u8::from(mesh.first_person_only);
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
                flags,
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
            0,
        )
    }
}

#[derive(Clone, Copy)]
pub struct PrivateMeshesV3(&'static abi::PrivateMeshV3);

pub fn require_v3() -> Result<PrivateMeshesV3, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:private_mesh v3.
    unsafe { require_interface(abi::PRIVATE_MESH, 3) }.map(PrivateMeshesV3)
}

impl PrivateMeshesV3 {
    /// Replace a mesh lease with one origin-relative light position per quad.
    pub fn show(
        self,
        world: World<'_>,
        player: i32,
        key: &str,
        mesh: &Mesh<'_>,
        light_samples: &[[f64; 3]],
        interpolate: bool,
    ) -> bool {
        if light_samples.len() != mesh.quads.len() {
            return false;
        }
        let flags = u8::from(mesh.first_person_only) | (u8::from(interpolate) * INTERPOLATE);
        // SAFETY: both arrays contain exactly count elements and are borrowed synchronously.
        unsafe {
            (self.0.show)(
                world.raw(),
                player,
                key.into(),
                mesh.texture.into(),
                abi::Vec3(mesh.origin),
                mesh.color,
                mesh.ttl,
                flags,
                mesh.quads.as_ptr(),
                light_samples.as_ptr(),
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
            &[],
            false,
        )
    }
}
