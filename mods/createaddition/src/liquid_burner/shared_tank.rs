//! NeoForge exposes the same burner tank through every sided fluid capability.
use super::{Burner, Tag, snapshot};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Pos, RegistrationError, Registry, abi,
    services::{self, Services, fluid_handlers},
};
use std::{ffi::c_void, sync::OnceLock};

static HOST: OnceLock<Services> = OnceLock::new();
static TABLE: fluid_handlers::Table = fluid_handlers::Table {
    size: std::mem::size_of::<fluid_handlers::Table>(),
    query,
    transfer,
};

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let _ = HOST.set(services::require_host()?);
    Ok(())
}

pub(super) fn publish(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    // SAFETY: the static table is immutable and implements fluid_handlers v1.
    unsafe {
        host.publish(
            reg,
            "createaddition:fluid_handlers",
            fluid_handlers::VERSION,
            (&raw const TABLE).cast(),
        )
    }
}

fn plain(burner: &Burner) -> bool {
    burner
        .fluid
        .as_ref()
        .is_none_or(|fluid| match fluid.get("components") {
            None => true,
            Some(Value::Compound(components)) => components.is_empty(),
            _ => false,
        })
}

fn valid_id(id: &str) -> bool {
    id != "minecraft:empty"
        && id.split_once(':').is_some_and(|(namespace, path)| {
            !namespace.is_empty()
                && !path.is_empty()
                && namespace
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-.".contains(&c))
                && path
                    .bytes()
                    .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_-./".contains(&c))
        })
}

fn exchange(burner: &mut Burner, id: &str, requested: u32, capacity: u32, insert: bool) -> u32 {
    if requested == 0 || !valid_id(id) || !plain(burner) {
        return 0;
    }
    let amount = burner.amount() as u32;
    if burner.fluid_id().is_some_and(|current| current != id) {
        return 0;
    }
    let moved = if insert {
        requested.min(capacity.saturating_sub(amount))
    } else {
        requested.min(amount)
    };
    if moved == 0 {
        return 0;
    }
    let next = if insert {
        amount + moved
    } else {
        amount - moved
    };
    if next == 0 {
        burner.fluid = None;
    } else {
        let fluid = burner
            .fluid
            .get_or_insert_with(|| Tag::from([("id".into(), Value::String(id.into()))]));
        fluid.insert("amount".into(), Value::Int(next as i32));
    }
    moved
}

unsafe extern "C" fn query(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    ctx: *mut c_void,
    visit: fluid_handlers::TankVisit,
) -> bool {
    std::panic::catch_unwind(|| {
        if face >= 6 {
            return false;
        }
        // SAFETY: the caller lends the world and visitor for this synchronous call.
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some((_, _, _, burner)) = snapshot(world, pos) else {
                    return false;
                };
                if !plain(&burner) {
                    return false;
                }
                let amount = burner.amount() as u32;
                // A lowered capacity must not hide saved excess from extraction.
                let capacity = (crate::config::get().burner_capacity as u32).max(amount);
                visit(
                    ctx,
                    abi::Str::from(burner.fluid_id().unwrap_or("")),
                    amount,
                    capacity,
                );
                true
            })
        }
        .unwrap_or(false)
    })
    .unwrap_or(false)
}

unsafe extern "C" fn transfer(
    raw: abi::WorldRef,
    pos: Pos,
    face: u8,
    id: abi::Str,
    requested: u32,
    insert: bool,
    simulate: bool,
) -> u32 {
    std::panic::catch_unwind(|| {
        if face >= 6 || id.len == 0 || id.len > 1024 {
            return 0;
        }
        // SAFETY: the caller lends the string and world for this synchronous call.
        let id = unsafe { id.str() };
        unsafe {
            services::with_borrowed_world(raw, |world| {
                let Some((old, _, mut data, mut burner)) = snapshot(world, pos) else {
                    return 0;
                };
                let moved = exchange(
                    &mut burner,
                    id,
                    requested,
                    crate::config::get().burner_capacity as u32,
                    insert,
                );
                if moved == 0 || simulate {
                    return moved;
                }
                // Preserve every other block entity field, including creative fuel and goggles.
                let tank = burner.fluid.map_or_else(Tag::new, |fluid| {
                    Tag::from([("Fluid".into(), Value::Compound(fluid))])
                });
                data.insert("TankContent".into(), Value::Compound(tank));
                let Ok(bytes) = fastnbt::to_bytes(&data) else {
                    return 0;
                };
                if world.compare_entity(pos, &old, &bytes) {
                    moved
                } else {
                    0
                }
            })
        }
        .unwrap_or(0)
    })
    .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn partial_fill_and_drain_respect_capacity_and_fluid_identity() {
        let mut burner = Burner::default();
        assert_eq!(
            exchange(&mut burner, "minecraft:water", 350, 1000, true),
            350
        );
        assert_eq!(exchange(&mut burner, "minecraft:lava", 100, 1000, true), 0);
        assert_eq!(
            exchange(&mut burner, "minecraft:water", 900, 1000, true),
            650
        );
        assert_eq!(exchange(&mut burner, "minecraft:water", 1, 500, true), 0);
        assert_eq!(
            exchange(&mut burner, "minecraft:water", 750, 500, false),
            750
        );
        assert_eq!(burner.amount(), 250);
        assert_eq!(
            exchange(&mut burner, "minecraft:water", 1000, 500, false),
            250
        );
        assert!(burner.fluid.is_none());
        assert_eq!(exchange(&mut burner, "minecraft:empty", 1, 1000, true), 0);
    }

    #[test]
    fn id_only_handler_cannot_strip_fluid_components() {
        let mut burner = Burner::default();
        exchange(&mut burner, "minecraft:water", 350, 1000, true);
        burner.fluid.as_mut().unwrap().insert(
            "components".into(),
            Value::Compound(Tag::from([("test:marker".into(), Value::Int(1))])),
        );
        let before = burner.clone();
        assert_eq!(exchange(&mut burner, "minecraft:water", 1, 1000, false), 0);
        assert_eq!(exchange(&mut burner, "minecraft:water", 1, 1000, true), 0);
        assert_eq!(burner, before);
    }
}
