//! Device settings saved in a block entity's NBT under their own key.

use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::{EntitySnapshot, World},
};
use std::collections::HashMap;

pub type Compound = HashMap<String, Value>;

pub trait Settings: Sized {
    /// Defaults when the key is absent, `None` when it is malformed.
    fn decode(root: &Compound) -> Option<Self>;
    fn encode(&self, root: &mut Compound) -> Option<()>;
}

pub fn load<T: Settings>(world: World<'_>, site: Pos) -> Option<T> {
    let snapshot = world.entity_snapshot(site)?;
    T::decode(&fastnbt::from_bytes(&snapshot.nbt).ok()?)
}

/// Applies `change` and saves it unless the block changed meanwhile.
pub fn update<T: Settings>(
    world: World<'_>,
    site: Pos,
    change: impl FnOnce(&mut T) -> bool,
) -> bool {
    prepare::<T, _>(world, site, |state| change(state).then_some(()))
        .is_some_and(|(snapshot, bytes, ())| world.compare_entity(site, &snapshot, &bytes))
}

/// Prepare an exact entity edit for a transaction with another owner.
pub fn prepare<T: Settings, R>(
    world: World<'_>,
    site: Pos,
    change: impl FnOnce(&mut T) -> Option<R>,
) -> Option<(EntitySnapshot, Vec<u8>, R)> {
    let snapshot = world.entity_snapshot(site)?;
    let mut root = fastnbt::from_bytes::<Compound>(&snapshot.nbt).ok()?;
    let result = edit_image::<T, _>(&mut root, change)?;
    Some((snapshot, fastnbt::to_bytes(&root).ok()?, result))
}

/// Apply a settings edit to a staged image without publishing a second owner.
pub fn edit_image<T: Settings, R>(
    root: &mut Compound,
    change: impl FnOnce(&mut T) -> Option<R>,
) -> Option<R> {
    let mut settings = T::decode(root)?;
    let result = change(&mut settings)?;
    settings.encode(root)?;
    Some(result)
}
