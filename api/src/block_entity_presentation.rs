//! Public visual snapshots for live mod block entities.

use crate::{InterfaceUnavailable, Pos, abi, content::World, require_interface};

#[derive(Clone, Copy)]
pub struct Presentation(&'static abi::BlockEntityPresentationV1);

pub fn require() -> Result<Presentation, InterfaceUnavailable> {
    // SAFETY: this is the size-prefixed v1 table for the named interface.
    unsafe { require_interface(abi::BLOCK_ENTITY_PRESENTATION, 1) }.map(Presentation)
}

impl Presentation {
    /// Publish public JSON or an empty string to clear the snapshot.
    pub fn publish(self, world: World<'_>, pos: Pos, distance: u16, snapshot: &str) -> bool {
        // SAFETY: the world and snapshot bytes are borrowed for this call.
        unsafe {
            (self.0.publish)(
                world.raw(),
                pos,
                distance,
                abi::Str::new(snapshot.as_bytes()),
            )
        }
    }
}

#[derive(Clone, Copy)]
pub struct Variants(&'static abi::BlockEntityPresentationV1Variants);

pub fn require_variants() -> Result<Variants, InterfaceUnavailable> {
    // SAFETY: require the complete appended table.
    unsafe { require_interface(abi::BLOCK_ENTITY_PRESENTATION, 1) }.map(Variants)
}

type Viewer = fn(crate::entities::Entity<'_>, u8) -> Option<[u8; 16]>;
static VIEWER: std::sync::OnceLock<Viewer> = std::sync::OnceLock::new();

unsafe extern "C" fn viewer(raw: abi::EntityRef, mode: u8, out: *mut [u8; 16]) -> bool {
    crate::guard("block entity presentation viewer", false, || {
        let (Some(resolve), Some(entity)) = (VIEWER.get(), crate::entities::Entity::borrowed(raw))
        else {
            return false;
        };
        let Some(id) = resolve(entity, mode) else {
            return false;
        };
        // SAFETY: the host lends one output slot for this callback.
        unsafe { out.write(id) };
        true
    })
}

impl Variants {
    /// Register a pure, read-only resolver. It must not call the presentation interface.
    pub fn set_viewer(self, resolve: Viewer) -> bool {
        VIEWER.set(resolve).is_ok()
    }

    /// Publish two snapshots. Only the selected JSON is sent to each tracking viewer.
    pub fn publish(
        self,
        world: World<'_>,
        pos: Pos,
        distance: u16,
        snapshots: [&str; 2],
        audience: &[[u8; 16]],
        mode: u8,
    ) -> bool {
        // SAFETY: the world and input slices are borrowed and the resolver remains loaded.
        unsafe {
            (self.0.publish_variants)(
                world.raw(),
                pos,
                distance,
                snapshots[0].into(),
                snapshots[1].into(),
                audience.as_ptr(),
                audience.len(),
                mode,
                viewer,
            )
        }
    }

    /// Send a transient overlay to a single viewer within reach of the live position.
    pub fn send(
        self,
        world: World<'_>,
        pos: Pos,
        player: crate::entities::Entity<'_>,
        snapshot: &str,
    ) -> bool {
        // SAFETY: the world, entity and descriptor are borrowed for the call.
        unsafe { (self.0.send_viewer)(world.raw(), pos, player.raw(), snapshot.into()) }
    }
}
