//! Named, versioned C tables shared among separately loaded native mods.

use std::{
    collections::HashMap,
    ffi::c_void,
    ptr,
    sync::{LazyLock, PoisonError, RwLock},
};

use moddedmc_api::abi::{self, Reg, Str, code};

use crate::{HOST, native};

pub struct Registration {
    pub name: String,
    pub version: u32,
    pub table: usize,
}

static TABLES: LazyLock<RwLock<HashMap<u32, HashMap<String, usize>>>> =
    LazyLock::new(RwLock::default);

fn read_tables() -> std::sync::RwLockReadGuard<'static, HashMap<u32, HashMap<String, usize>>> {
    TABLES.read().unwrap_or_else(PoisonError::into_inner)
}

fn write_tables() -> std::sync::RwLockWriteGuard<'static, HashMap<u32, HashMap<String, usize>>> {
    TABLES.write().unwrap_or_else(PoisonError::into_inner)
}

pub static SERVICES: abi::ServicesV1 = abi::ServicesV1 {
    size: size_of::<abi::ServicesV1>(),
    publish,
};

fn valid_service_name(name: &str, owner: &str) -> bool {
    let Some((namespace, path)) = name.split_once(':') else {
        return false;
    };
    // A mod may publish under its registry namespace, which drops the dashes of its id
    // (Small Ships: `small-ships` publishes `smallships:*`).
    (namespace == owner || namespace.bytes().eq(owner.bytes().filter(|&b| b != b'-')))
        && !path.is_empty()
        && path.len() <= 128
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

unsafe extern "C" fn publish(reg: Reg, name: Str, version: u32, table: *const c_void) -> i32 {
    if version == 0 || table.is_null() || !(table as usize).is_multiple_of(align_of::<usize>()) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: the registration is valid only for a current mod registration.
    let staging = unsafe { native::staging(reg) };
    let owner = {
        let mods = super::lock(&HOST.mods);
        let Some(entry) = mods.get(staging.mod_idx) else {
            return code::INVALID_DEFINITION;
        };
        entry.module.id
    };
    // SAFETY: mods promise the borrowed service name stays alive for this call.
    let name = unsafe { name.str() };
    if !valid_service_name(name, owner) {
        return code::INVALID_DEFINITION;
    }
    // SAFETY: native mods are trusted to hand the host a readable, permanently
    // allocated repr(C) table starting with its byte length.
    let size = unsafe { table.cast::<usize>().read() };
    if !(size_of::<usize>()..=(1 << 20)).contains(&size) {
        return code::INVALID_DEFINITION;
    }
    if staging
        .services
        .iter()
        .any(|entry| entry.name == name && entry.version == version)
        || read_tables()
            .get(&version)
            .is_some_and(|entries| entries.contains_key(name))
    {
        return code::DUPLICATE_ID;
    }
    staging.services.push(Registration {
        name: name.to_owned(),
        version,
        table: table as usize,
    });
    code::OK
}

pub fn commit(staged: Vec<Registration>) {
    let mut registry = write_tables();
    for entry in staged {
        registry
            .entry(entry.version)
            .or_default()
            .insert(entry.name, entry.table);
    }
}

pub fn available(staged: &[Registration]) -> bool {
    let registry = read_tables();
    staged.iter().all(|entry| {
        !registry
            .get(&entry.version)
            .is_some_and(|entries| entries.contains_key(&entry.name))
    })
}

pub fn named(path: &str, version: u32) -> Vec<(String, usize)> {
    let tables = read_tables();
    let mut entries = tables
        .get(&version)
        .into_iter()
        .flat_map(|names| names.iter())
        .filter_map(|(name, address)| {
            let (namespace, candidate) = name.split_once(':')?;
            (candidate == path).then(|| (namespace.to_owned(), *address))
        })
        .collect::<Vec<_>>();
    entries.sort_unstable_by(|left, right| left.0.cmp(&right.0));
    entries
}

pub fn lookup(name: &str, version: u32) -> *const c_void {
    read_tables()
        .get(&version)
        .and_then(|entries| entries.get(name))
        .copied()
        .map_or(ptr::null(), |address| address as *const c_void)
}
