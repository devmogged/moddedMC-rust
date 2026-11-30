//! Device settings saved in a block entity's NBT under their own key.

use fastnbt::Value;
use moddedmc_api::{Pos, content::World};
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
    let Some(snapshot) = world.entity_snapshot(site) else {
        return false;
    };
    let Ok(mut root) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return false;
    };
    let Some(mut settings) = T::decode(&root) else {
        return false;
    };
    if !change(&mut settings) || settings.encode(&mut root).is_none() {
        return false;
    }
    let Ok(bytes) = fastnbt::to_bytes(&root) else {
        return false;
    };
    world.compare_entity(site, &snapshot, &bytes)
}
