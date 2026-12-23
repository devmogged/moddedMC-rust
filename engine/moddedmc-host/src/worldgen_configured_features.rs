use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    ffi::c_void,
    sync::{Mutex, OnceLock},
};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_data::{
    BlockDirection,
    fluid::Fluid,
    structure_registry::full_id,
    tag::{RegistryKey, get_tag_ids},
};
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::generation::{
    feature::features::spring_feature::install_spring_filter,
    install_placement_filters,
    native_features::{
        MAX_RADIUS,
        configured::{self, FeatureType, Handler, Placement},
    },
};

pub struct Registrations {
    types: BTreeMap<String, FeatureType>,
    filters: BTreeMap<String, bool>,
    springs: BTreeSet<(String, bool)>,
}

impl Registrations {
    pub const fn new() -> Self {
        Self {
            types: BTreeMap::new(),
            filters: BTreeMap::new(),
            springs: BTreeSet::new(),
        }
    }
}

static PENDING: Mutex<Registrations> = Mutex::new(Registrations::new());

pub static TABLE: abi::WorldgenConfiguredFeaturesV1Entities =
    abi::WorldgenConfiguredFeaturesV1Entities {
        base: abi::WorldgenConfiguredFeaturesV1Collision {
            base: abi::WorldgenConfiguredFeaturesV1Queries {
                base: abi::WorldgenConfiguredFeaturesV1PlacementFilters {
                    base: abi::WorldgenConfiguredFeaturesV1 {
                        size: size_of::<abi::WorldgenConfiguredFeaturesV1Entities>(),
                        register,
                        read,
                        replace,
                        replaceable,
                        has_water,
                        face_sturdy,
                        ocean_floor_height,
                        next_int,
                        next_float,
                    },
                    register_placement_filter,
                },
                fluid_at,
                block_solid,
            },
            collision_full,
        },
        replace_with_block_entity,
        next_i64,
    };

pub static SPRINGS: abi::WorldgenSpringFiltersV1 = abi::WorldgenSpringFiltersV1 {
    size: size_of::<abi::WorldgenSpringFiltersV1>(),
    exclude: exclude_spring,
};

static SPRING_RULES: OnceLock<BTreeSet<(String, bool)>> = OnceLock::new();

unsafe extern "C" fn exclude_spring(reg: Reg, tag: Str, requires_block_below: bool) -> i32 {
    if crate::native::SERVER.get().is_some() || tag.len > 256 {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the tag and staging registration are live for this synchronous call.
    let (staging, tag) = unsafe { (crate::native::staging(reg), tag.str()) };
    if !crate::valid_resource_id(tag) {
        return code::INVALID_DEFINITION;
    }
    staging
        .configured_features
        .springs
        .insert((tag.to_owned(), requires_block_below));
    code::OK
}

#[derive(Default)]
struct ResolvedSprings {
    generation: Option<u64>,
    excluded: BTreeSet<(u16, bool)>,
}

thread_local! {
    static SPRING_CACHE: RefCell<ResolvedSprings> = RefCell::default();
}

fn allow_spring(fluid: &'static Fluid, requires_block_below: bool) -> bool {
    let Some(rules) = SPRING_RULES.get() else {
        return true;
    };
    let Some(server) = crate::native::SERVER.get() else {
        // Spawn generation can start before the server is attached.
        return !rules.iter().any(|(tag, below)| {
            *below == requires_block_below
                && get_tag_ids(RegistryKey::Fluid, tag).is_some_and(|ids| ids.contains(&fluid.id))
        });
    };
    let manager = &server.datapack_manager;
    let generation = manager.generation();
    SPRING_CACHE.with_borrow_mut(|cache| {
        if cache.generation != Some(generation) {
            cache.excluded.clear();
            for (tag, below) in rules {
                if let Some(ids) = crate::tags::resolve_with_manager(manager, "fluid", tag) {
                    cache.excluded.extend(
                        ids.iter().filter_map(|name| {
                            Fluid::from_registry_key(name).map(|f| (f.id, *below))
                        }),
                    );
                }
            }
            cache.generation = Some(generation);
        }
        !cache.excluded.contains(&(fluid.id, requires_block_below))
    })
}

struct Callback {
    tag: u64,
    place: abi::PlaceConfiguredFeatureFn,
}

impl Handler for Callback {
    fn place(&self, placement: &mut Placement<'_>, config: &str) -> bool {
        let at = placement.origin();
        let context = abi::ConfiguredFeaturePlacement {
            origin: Pos {
                x: at.x,
                y: at.y,
                z: at.z,
            },
            bottom_y: placement.bottom_y(),
            tag: self.tag,
            config: Str::from(config),
        };
        // SAFETY: the registered library remains loaded and the placement
        // and config are borrowed for the synchronous callback.
        unsafe { (self.place)(std::ptr::from_mut(placement).cast(), context) }
    }
}

unsafe extern "C" fn register(
    reg: Reg,
    id: Str,
    radius: u16,
    tag: u64,
    place: abi::PlaceConfiguredFeatureFn,
) -> i32 {
    if crate::native::SERVER.get().is_some() || radius > MAX_RADIUS {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and id are borrowed from the mod's registration.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    if !owns_id(staging.mod_idx, id) {
        return code::INVALID_DEFINITION;
    }
    if staging.configured_features.types.contains_key(id)
        || crate::lock(&PENDING).types.contains_key(id)
    {
        return code::DUPLICATE_ID;
    }
    staging.configured_features.types.insert(
        id.to_owned(),
        FeatureType {
            radius,
            handler: Box::new(Callback { tag, place }),
        },
    );
    code::OK
}

fn owns_id(mod_idx: usize, id: &str) -> bool {
    id.len() <= 256
        && crate::valid_id(id)
        && id.split_once(':').is_some_and(|(ns, _)| {
            ns != "minecraft" && crate::module(mod_idx).is_some_and(|module| module.id == ns)
        })
}

unsafe extern "C" fn register_placement_filter(reg: Reg, id: Str, allowed: bool) -> i32 {
    if crate::native::SERVER.get().is_some() {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registrar and id are borrowed from the mod's registration.
    let (staging, id) = unsafe { (crate::native::staging(reg), id.str()) };
    if !owns_id(staging.mod_idx, id) {
        return code::INVALID_DEFINITION;
    }
    let filters = &mut staging.configured_features.filters;
    if filters.contains_key(id) || crate::lock(&PENDING).filters.contains_key(id) {
        return code::DUPLICATE_ID;
    }
    filters.insert(id.to_owned(), allowed);
    code::OK
}

pub fn commit(registrations: Registrations) {
    let mut pending = crate::lock(&PENDING);
    pending.types.extend(registrations.types);
    pending.filters.extend(registrations.filters);
    pending.springs.extend(registrations.springs);
}

pub fn install() {
    let registrations = std::mem::replace(&mut *crate::lock(&PENDING), Registrations::new());
    if !registrations.springs.is_empty() {
        SPRING_RULES.get_or_init(|| registrations.springs);
        if let Err(error) = install_spring_filter(allow_spring) {
            tracing::error!("moddedmc: could not install spring filter: {error}");
        }
    }
    if let Err(error) = configured::install(registrations.types) {
        tracing::error!("moddedmc: could not install configured feature types: {error}");
    }
    if let Err(error) = install_placement_filters(registrations.filters) {
        tracing::error!("moddedmc: could not install placement filters: {error}");
    }
}

const fn vector(pos: Pos) -> Vector3<i32> {
    Vector3::new(pos.x, pos.y, pos.z)
}

unsafe extern "C" fn read(raw: *mut c_void, pos: Pos) -> u32 {
    // SAFETY: these functions borrow the placement passed to the callback.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .and_then(|placement| placement.read(vector(pos)))
        .map_or(abi::UNLOADED_STATE, pumpkin_data::BlockStateId::as_u32)
}

unsafe extern "C" fn replace(raw: *mut c_void, pos: Pos, expected: u32, next: u32) -> bool {
    // SAFETY: caller has the exclusive placement borrow for this callback.
    unsafe { raw.cast::<Placement<'_>>().as_mut() }
        .is_some_and(|placement| placement.replace(vector(pos), expected, next))
}

unsafe extern "C" fn replace_with_block_entity(
    raw: *mut c_void,
    pos: Pos,
    expected: u32,
    next: u32,
    payload: Str,
) -> bool {
    // SAFETY: the native callback owns this placement borrow, and read_payload bounds its bytes.
    let Some((placement, data)) = (unsafe {
        raw.cast::<Placement<'_>>()
            .as_mut()
            .zip(crate::worldgen_block_entities::read_payload(payload))
    }) else {
        return false;
    };
    placement.replace_with_block_entity(vector(pos), expected, next, data)
}

unsafe extern "C" fn replaceable(raw: *mut c_void, pos: Pos) -> bool {
    // SAFETY: caller borrows the placement passed to its callback.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .is_some_and(|placement| placement.replaceable(vector(pos)))
}

unsafe extern "C" fn has_water(raw: *mut c_void, pos: Pos) -> bool {
    // SAFETY: caller borrows the placement passed to its callback.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .is_some_and(|placement| placement.has_water(vector(pos)))
}

unsafe extern "C" fn fluid_at(
    raw: *mut c_void,
    pos: Pos,
    out_id: abi::Sink,
    out_state: *mut abi::WorldgenFluidState,
) -> bool {
    // SAFETY: the region, sink and state output are borrowed for this synchronous call.
    let Some((placement, result)) =
        (unsafe { raw.cast::<Placement<'_>>().as_ref().zip(out_state.as_mut()) })
    else {
        return false;
    };
    let Some((fluid, state)) = placement.fluid_at(vector(pos)) else {
        return false;
    };
    *result = abi::WorldgenFluidState {
        level: state.level,
        is_source: state.is_source,
        falling: state.falling,
    };
    let id = full_id(fluid.name);
    // SAFETY: the sink copies the borrowed fluid identifier before returning.
    unsafe { (out_id.put)(out_id.ctx, 0, Str::from(id.as_str())) };
    true
}

unsafe extern "C" fn block_solid(raw: *mut c_void, pos: Pos) -> i32 {
    // SAFETY: the region is borrowed for the synchronous call.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .and_then(|placement| placement.read(vector(pos)))
        .map_or(-1, |state| i32::from(state.to_state().is_solid()))
}

unsafe extern "C" fn collision_full(raw: *mut c_void, pos: Pos) -> i32 {
    // SAFETY: the region is borrowed for this synchronous bounded read.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .and_then(|placement| placement.read(vector(pos)))
        .map_or(-1, |state| i32::from(state.to_state().is_full_cube()))
}

unsafe extern "C" fn face_sturdy(raw: *mut c_void, pos: Pos, face: u8) -> bool {
    let Ok(face) = BlockDirection::try_from(i32::from(face)) else {
        return false;
    };
    // SAFETY: caller borrows the placement passed to its callback.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .is_some_and(|placement| placement.face_sturdy(vector(pos), face))
}

unsafe extern "C" fn ocean_floor_height(raw: *mut c_void, x: i32, z: i32) -> i32 {
    // SAFETY: caller borrows the placement passed to its callback.
    unsafe { raw.cast::<Placement<'_>>().as_ref() }
        .and_then(|placement| placement.ocean_floor_height(x, z))
        .unwrap_or(i32::MIN)
}

unsafe extern "C" fn next_int(raw: *mut c_void, exclusive: i32) -> i32 {
    // SAFETY: caller has the exclusive placement borrow for this callback.
    unsafe { raw.cast::<Placement<'_>>().as_mut() }
        .and_then(|placement| placement.next_int(exclusive))
        .unwrap_or(-1)
}

unsafe extern "C" fn next_i64(raw: *mut c_void, value: *mut i64) -> bool {
    // SAFETY: the region and the output slot are borrowed for this synchronous call.
    let Some((placement, value)) =
        (unsafe { raw.cast::<Placement<'_>>().as_mut().zip(value.as_mut()) })
    else {
        return false;
    };
    *value = placement.next_i64();
    true
}

unsafe extern "C" fn next_float(raw: *mut c_void) -> f32 {
    // SAFETY: caller has the exclusive placement borrow for this callback.
    unsafe { raw.cast::<Placement<'_>>().as_mut() }.map_or(0.0, Placement::next_float)
}
