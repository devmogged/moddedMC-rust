//! Public, tracked geometry without display entities or per-player leases.
use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

pub use abi::{
    WORLD_MESH_ANCHOR_LIGHT as ANCHOR_LIGHT, WORLD_MESH_BLOCK_FULLBRIGHT as BLOCK_FULLBRIGHT,
    WORLD_MESH_FULLBRIGHT as FULLBRIGHT, WORLD_MESH_VERTEX_LIGHT as VERTEX_LIGHT,
    WorldMeshQuad as Quad,
};

#[derive(Clone, Copy)]
pub struct WorldMeshes(&'static abi::WorldMeshV1);

pub fn require() -> Result<WorldMeshes, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:world_mesh v1.
    unsafe { require_interface(abi::WORLD_MESH, 1) }.map(WorldMeshes)
}

pub struct Mesh<'a> {
    pub anchors: [Pos; 2],
    pub distance: u16,
    pub texture: &'a str,
    pub origin: [f64; 3],
    pub color: u32,
    pub lighting: u8,
    pub quads: &'a [Quad],
}

impl WorldMeshes {
    /// Identical updates are coalesced. Republish when an unloaded anchor returns.
    pub fn publish(self, world: World<'_>, key: &str, mesh: &Mesh<'_>) -> bool {
        // SAFETY: all input buffers are borrowed synchronously.
        unsafe {
            (self.0.publish)(
                world.raw(),
                key.into(),
                mesh.anchors[0],
                mesh.anchors[1],
                mesh.distance,
                mesh.texture.into(),
                abi::Vec3(mesh.origin),
                mesh.color,
                mesh.lighting,
                mesh.quads.as_ptr(),
                mesh.quads.len(),
            )
        }
    }

    pub fn clear(self, world: World<'_>, key: &str) -> bool {
        // SAFETY: the world and key are borrowed synchronously.
        unsafe { (self.0.clear)(world.raw(), key.into()) }
    }
}

#[derive(Clone, Copy)]
pub struct WorldMeshesV2(&'static abi::WorldMeshV2);

pub fn require_v2() -> Result<WorldMeshesV2, InterfaceUnavailable> {
    // SAFETY: this is the published table for moddedmc:world_mesh v2.
    unsafe { require_interface(abi::WORLD_MESH, 2) }.map(WorldMeshesV2)
}

pub struct SampledMesh<'a> {
    pub anchors: [Pos; 2],
    pub distance: u16,
    pub texture: &'a str,
    pub origin: [f64; 3],
    pub color: u32,
    pub quads: &'a [abi::PrivateMeshQuad],
    /// One origin-relative position per quad, shared by all four vertices.
    pub light_samples: &'a [[f64; 3]],
}

impl WorldMeshesV2 {
    /// Identical updates are coalesced. Republish when an unloaded anchor returns.
    pub fn publish(self, world: World<'_>, key: &str, mesh: &SampledMesh<'_>) -> bool {
        if mesh.quads.len() != mesh.light_samples.len() {
            return false;
        }
        // SAFETY: both buffers have exactly count elements and are borrowed synchronously.
        unsafe {
            (self.0.publish)(
                world.raw(),
                key.into(),
                mesh.anchors[0],
                mesh.anchors[1],
                mesh.distance,
                mesh.texture.into(),
                abi::Vec3(mesh.origin),
                mesh.color,
                mesh.quads.as_ptr(),
                mesh.light_samples.as_ptr(),
                mesh.quads.len(),
            )
        }
    }

    pub fn clear(self, world: World<'_>, key: &str) -> bool {
        // SAFETY: the world and key are borrowed synchronously.
        unsafe { (self.0.clear)(world.raw(), key.into()) }
    }
}
