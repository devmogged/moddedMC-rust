//! Save-global replacement for the source client's Grid configuration.
//! Separate UUID keys keep different players' choices independent.
use crate::stack::{Direction, Sort, ViewType};
use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, Player, RegistrationError, Registry,
    content::World,
    mobs::{self, Mobs, MobsExtension},
    saved_data::{self, Key, SavedData},
};
use std::{
    collections::HashMap,
    sync::{Mutex, OnceLock},
};

type Compound = HashMap<String, Value>;
static SAVED: OnceLock<SavedData> = OnceLock::new();
static KEY: OnceLock<Key> = OnceLock::new();
static MOBS: OnceLock<Mobs> = OnceLock::new();
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Preferences {
    pub view: ViewType,
    pub sort: Sort,
    pub direction: Direction,
    pub(crate) manager_view: crate::manager::View,
    pub(crate) manager_search: crate::manager::SearchMode,
}

pub fn require() -> Result<(), InterfaceUnavailable> {
    let _ = SAVED.set(saved_data::require()?);
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = MOBS.set(mobs);
    Ok(())
}

pub fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = SAVED
        .get()
        .ok_or(RegistrationError::InvalidDefinition)?
        .register(reg, "grid_preferences")?;
    KEY.set(key).map_err(|_| RegistrationError::DuplicateId)
}

fn player_key(player: &Player<'_>) -> Option<String> {
    let mobs = *MOBS.get()?;
    let uuid = player
        .with_entity_context(|_, entity| mobs.uuid(entity))
        .flatten()?;
    Some(format!("{:032x}", u128::from_be_bytes(uuid)))
}

impl Preferences {
    fn decode(value: Option<&Value>) -> Option<Self> {
        let Some(value) = value else {
            return Some(Self::default());
        };
        let Value::Compound(fields) = value else {
            return None;
        };
        Some(Self {
            manager_view: crate::manager::View::decode(fields.get("manager_view"))?,
            manager_search: crate::manager::SearchMode::decode(fields.get("manager_search"))?,
            view: match fields.get("view")? {
                Value::Byte(0) => ViewType::All,
                Value::Byte(1) => ViewType::Autocraftable,
                Value::Byte(2) => ViewType::NonAutocraftable,
                _ => return None,
            },
            sort: match fields.get("sort")? {
                Value::Byte(0) => Sort::Quantity,
                Value::Byte(1) => Sort::Name,
                Value::Byte(2) => Sort::LastModified,
                Value::Byte(3) => Sort::Id,
                _ => return None,
            },
            direction: match fields.get("direction")? {
                Value::Byte(0) => Direction::Ascending,
                Value::Byte(1) => Direction::Descending,
                _ => return None,
            },
        })
    }

    fn encode(self) -> Value {
        Value::Compound(Compound::from([
            ("manager_view".into(), Value::Byte(self.manager_view as i8)),
            (
                "manager_search".into(),
                Value::Byte(self.manager_search as i8),
            ),
            (
                "view".into(),
                Value::Byte(match self.view {
                    ViewType::All => 0,
                    ViewType::Autocraftable => 1,
                    ViewType::NonAutocraftable => 2,
                }),
            ),
            (
                "sort".into(),
                Value::Byte(match self.sort {
                    Sort::Quantity => 0,
                    Sort::Name => 1,
                    Sort::LastModified => 2,
                    Sort::Id => 3,
                }),
            ),
            (
                "direction".into(),
                Value::Byte(match self.direction {
                    Direction::Ascending => 0,
                    Direction::Descending => 1,
                }),
            ),
        ]))
    }
}

fn read(world: World<'_>) -> Option<Compound> {
    let saved = SAVED.get()?;
    let key = *KEY.get()?;
    match saved.read(&world, key) {
        Some(bytes) => fastnbt::from_bytes(&bytes).ok(),
        None => Some(Compound::new()),
    }
}

pub fn get(world: World<'_>, player: &Player<'_>) -> Preferences {
    player_key(player)
        .and_then(|id| Preferences::decode(read(world)?.get(&id)))
        .unwrap_or_default()
}

pub fn update(
    world: World<'_>,
    player: &Player<'_>,
    change: impl FnOnce(&mut Preferences),
) -> bool {
    let Ok(_guard) = WRITE.lock() else {
        return false;
    };
    let Some(id) = player_key(player) else {
        return false;
    };
    let Some(mut root) = read(world) else {
        return false;
    };
    let Some(mut prefs) = Preferences::decode(root.get(&id)) else {
        return false;
    };
    change(&mut prefs);
    root.insert(id, prefs.encode());
    let Ok(bytes) = fastnbt::to_bytes(&root) else {
        return false;
    };
    SAVED
        .get()
        .zip(KEY.get())
        .is_some_and(|(saved, key)| saved.write(&world, *key, &bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn independent_preferences_survive_serialization_and_invalid_records_fail_closed() {
        let a = Preferences {
            view: ViewType::Autocraftable,
            sort: Sort::Name,
            direction: Direction::Descending,
            manager_view: crate::manager::View::All,
            manager_search: crate::manager::SearchMode::PatternOutputs,
        };
        let b = Preferences {
            view: ViewType::NonAutocraftable,
            sort: Sort::Id,
            ..Preferences::default()
        };
        let root = Compound::from([("a".into(), a.encode()), ("b".into(), b.encode())]);
        let saved: Compound = fastnbt::from_bytes(&fastnbt::to_bytes(&root).unwrap()).unwrap();
        assert_eq!(Preferences::decode(saved.get("a")), Some(a));
        assert_eq!(Preferences::decode(saved.get("b")), Some(b));
        assert_eq!(
            Preferences::decode(saved.get("missing")),
            Some(Preferences::default())
        );
        assert_eq!(Preferences::decode(Some(&Value::Int(99))), None);
    }
}
