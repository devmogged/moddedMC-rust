use std::{collections::BTreeMap, ffi::c_void, sync::Mutex};

use moddedmc_api::abi::{self, Pos, Reg, Str, code};
use pumpkin_data::BlockDirection;
use pumpkin_util::math::vector3::Vector3;
use pumpkin_world::generation::native_features::{
    MAX_RADIUS,
    configured::{self, FeatureType, Handler, Placement},
};

pub type Types = BTreeMap<String, FeatureType>;
static PENDING: Mutex<Types> = Mutex::new(BTreeMap::new());

pub static TABLE: abi::WorldgenConfiguredFeaturesV1 = abi::WorldgenConfiguredFeaturesV1 {
    size: size_of::<abi::WorldgenConfiguredFeaturesV1>(),
    register,
    read,
    replace,
    replaceable,
    has_water,
    face_sturdy,
    ocean_floor_height,
    next_int,
    next_float,
};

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
    if id.len() > 256
        || !crate::valid_id(id)
        || !id.split_once(':').is_some_and(|(ns, _)| {
            ns != "minecraft"
                && crate::module(staging.mod_idx).is_some_and(|module| module.id == ns)
        })
    {
        return code::INVALID_DEFINITION;
    }
    if staging.configured_features.contains_key(id) || crate::lock(&PENDING).contains_key(id) {
        return code::DUPLICATE_ID;
    }
    staging.configured_features.insert(
        id.to_owned(),
        FeatureType {
            radius,
            handler: Box::new(Callback { tag, place }),
        },
    );
    code::OK
}

pub fn commit(types: Types) {
    crate::lock(&PENDING).extend(types);
}

pub fn install() {
    let types = std::mem::take(&mut *crate::lock(&PENDING));
    if let Err(error) = configured::install(types) {
        tracing::error!("moddedmc: could not install configured feature types: {error}");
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

unsafe extern "C" fn next_float(raw: *mut c_void) -> f32 {
    // SAFETY: caller has the exclusive placement borrow for this callback.
    unsafe { raw.cast::<Placement<'_>>().as_mut() }.map_or(0.0, Placement::next_float)
}
