//! Synchronous access to a loaded dimension by its canonical ID.

use std::{ffi::c_void, marker::PhantomData};

use crate::{InterfacePrefix, InterfaceUnavailable, abi, guard, require_interface};

use super::{EntitySnapshot, Pos, World, WorldExtension};

#[derive(Clone, Copy)]
pub struct LoadedWorlds {
    lookup: &'static abi::LoadedWorldsV1,
    blocks: InterfacePrefix<abi::BlockWorldV1>,
}

/// Owned exact preimage bound to the dimension and position where it was read.
#[derive(Clone, Debug)]
pub struct ScopedEntitySnapshot {
    dimension: String,
    position: Pos,
    entity: EntitySnapshot,
}

impl ScopedEntitySnapshot {
    pub fn dimension(&self) -> &str {
        &self.dimension
    }

    pub fn position(&self) -> Pos {
        self.position
    }

    pub fn entity(&self) -> &EntitySnapshot {
        &self.entity
    }
}

pub fn require() -> Result<LoadedWorlds, InterfaceUnavailable> {
    // SAFETY: both table types are published for these names and versions.
    unsafe {
        Ok(LoadedWorlds {
            lookup: require_interface(abi::LOADED_WORLDS, 1)?,
            blocks: InterfacePrefix::require(abi::BLOCK_WORLD, 1, abi::BLOCK_WORLD_V1_BASE_SIZE)?,
        })
    }
}

struct Visit<F, R> {
    blocks: InterfacePrefix<abi::BlockWorldV1>,
    callback: Option<F>,
    result: Option<R>,
}

impl LoadedWorlds {
    /// Check the block-world extensions needed by a scoped operation at startup.
    pub fn require_extension(self, extension: WorldExtension) -> Result<(), InterfaceUnavailable> {
        if extension.available(self.blocks) {
            Ok(())
        } else {
            Err(InterfaceUnavailable {
                name: extension.field().1,
                version: 1,
            })
        }
    }

    /// Copy the exact preimage of a loaded custom entity in the named dimension.
    pub fn entity_snapshot(self, dimension: &str, position: Pos) -> Option<ScopedEntitySnapshot> {
        let entity = self.with_world(dimension, |world| world.entity_snapshot(position))??;
        Some(ScopedEntitySnapshot {
            dimension: dimension.to_owned(),
            position,
            entity,
        })
    }

    /// Resolve the original dimension again and replace custom fields only if its
    /// loaded cell still matches the exact snapshot. Never loads a missing chunk.
    pub fn compare_entity(self, expected: &ScopedEntitySnapshot, replacement: &[u8]) -> bool {
        self.with_world(&expected.dimension, |world| {
            world.compare_entity(expected.position, &expected.entity, replacement)
        })
        .unwrap_or(false)
    }

    /// Guarded no-drop replacement at the original dimension and position.
    pub fn compare_replace_entity(
        self,
        expected: &ScopedEntitySnapshot,
        destination: u32,
        replacement: Option<&[u8]>,
    ) -> bool {
        self.with_world(&expected.dimension, |world| {
            world.compare_replace_entity(
                expected.position,
                &expected.entity,
                destination,
                replacement,
            )
        })
        .unwrap_or(false)
    }

    /// Run `callback` inline with the dimension's world, without loading chunks.
    ///
    /// Returns `None` for an invalid ID, an unavailable world, or a panicking callback.
    /// Return owned data from the callback. The borrowed world cannot escape it.
    ///
    /// ```compile_fail
    /// use moddedmc_api::content::{World, loaded_worlds::LoadedWorlds};
    ///
    /// fn retain(worlds: LoadedWorlds) -> Option<World<'static>> {
    ///     worlds.with_world("minecraft:the_nether", |world| world)
    /// }
    /// ```
    pub fn with_world<R, F>(self, dimension: &str, callback: F) -> Option<R>
    where
        F: for<'world> FnOnce(World<'world>) -> R,
    {
        let mut ctx = Visit {
            blocks: self.blocks,
            callback: Some(callback),
            result: None,
        };
        // SAFETY: the ID and context are borrowed until this synchronous call returns.
        if unsafe {
            (self.lookup.with_world)(
                abi::Str::from(dimension),
                (&raw mut ctx).cast(),
                visit::<F, R>,
            )
        } {
            ctx.result
        } else {
            None
        }
    }
}

unsafe extern "C" fn visit<F, R>(ctx: *mut c_void, raw: abi::WorldRef)
where
    F: for<'world> FnOnce(World<'world>) -> R,
{
    guard("loaded world visitor", (), || {
        // SAFETY: the SDK passed this live context to the host for the synchronous visit.
        let ctx = unsafe { &mut *ctx.cast::<Visit<F, R>>() };
        if !raw.is_null()
            && let Some(callback) = ctx.callback.take()
        {
            ctx.result = Some(callback(World {
                raw,
                api: ctx.blocks,
                scope: PhantomData,
            }));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    static WORLD: u8 = 0;
    static LOOKUP: abi::LoadedWorldsV1 = abi::LoadedWorldsV1 {
        size: size_of::<abi::LoadedWorldsV1>(),
        with_world: lookup,
    };

    unsafe extern "C" fn lookup(
        id: abi::Str,
        ctx: *mut c_void,
        visit: abi::LoadedWorldVisit,
    ) -> bool {
        // SAFETY: the ID and context are borrowed for this call, as is the supplied handle.
        unsafe {
            if id.str() != "minecraft:the_nether" {
                return false;
            }
            visit(ctx, (&raw const WORLD).cast());
        }
        true
    }

    #[test]
    fn visitor_returns_owned_data_only_when_a_world_is_found() {
        let worlds = LoadedWorlds {
            lookup: &LOOKUP,
            // This mock only checks the opaque handle. It never calls a block-world operation.
            blocks: InterfacePrefix {
                ptr: std::ptr::null(),
                size: 0,
            },
        };
        let mut calls = 0;
        let mut matched = false;
        let result = worlds.with_world("minecraft:the_nether", |world| {
            calls += 1;
            matched = world.as_raw() == (&raw const WORLD).cast();
            String::from("visited")
        });
        assert_eq!(result.as_deref(), Some("visited"));
        assert!(matched);
        assert_eq!(worlds.with_world("minecraft:the_end", |_| calls += 1), None);
        assert_eq!(calls, 1);
    }
}
