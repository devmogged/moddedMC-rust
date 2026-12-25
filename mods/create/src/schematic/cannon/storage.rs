use fastnbt::{ByteArray, Value, nbt};
use moddedmc_api::{
    Pos, RegistrationError, Registry,
    block_output::ArchiveEdit,
    content::{EntitySnapshot, World},
    saved_data::{self, Key},
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashMap},
    sync::{LazyLock, OnceLock},
};

use super::{BLANK, checklist, flight::Flight, is_cannon, plan::Replace};
const KEY: &str = "Schematicannon";
static SAVE: OnceLock<Key> = OnceLock::new();

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let key = saved_data::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .register(registry, "schematicannon_feed")?;
    SAVE.set(key).map_err(|_| RegistrationError::DuplicateId)
}

#[derive(Deserialize)]
#[serde(default)]
pub(super) struct Settings {
    #[serde(rename = "schematicannonDelay")]
    pub delay: u32,
    #[serde(rename = "schematicannonShotsPerGunpowder")]
    pub shots: u32,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            delay: 10,
            shots: 400,
        }
    }
}

pub(super) fn settings() -> &'static Settings {
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Server {
        schematics: Section,
    }
    #[derive(Deserialize, Default)]
    #[serde(default)]
    struct Section {
        schematicannon: Settings,
    }
    static SETTINGS: LazyLock<Settings> = LazyLock::new(|| {
        let mut config = toml::from_str::<Server>(crate::server_settings::source())
            .unwrap_or_default()
            .schematics
            .schematicannon;
        config.delay = config.delay.clamp(1, i32::MAX as u32);
        config.shots = config.shots.clamp(1, i32::MAX as u32);
        config
    });
    &SETTINGS
}

#[derive(Default, Serialize, Deserialize)]
#[serde(default, rename_all = "PascalCase")]
pub(super) struct MachineData {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub schematic: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub powder: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checklist_in: Option<Value>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub checklist_out: Option<Value>,
    pub checklist_due: i64,
    pub default_yaw: f32,
    pub empty_schematics: u32,
    pub running: bool,
    pub finished: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub expired: bool,
    pub replace: Replace,
    pub skip_missing: bool,
}

impl MachineData {
    pub(super) fn contents(&self) -> Option<Vec<Vec<u8>>> {
        let mut drops = Vec::with_capacity(5);
        for stack in [
            self.schematic.as_ref(),
            self.powder.as_ref(),
            self.checklist_in.as_ref(),
        ]
        .into_iter()
        .flatten()
        {
            drops.push(fastnbt::to_bytes(stack).ok()?);
        }
        if let Some(output) = self.checklist_out.as_ref() {
            drops.extend(checklist::physical_output(output)?);
        }
        if self.empty_schematics > 0 {
            drops.push(blank(self.empty_schematics)?);
        }
        Some(drops)
    }
}

pub(super) fn blank(count: u32) -> Option<Vec<u8>> {
    // The native saved ItemStack codec always writes the component patch, even
    // when it is empty. A finished Cannon's returned blank must roundtrip
    // exactly through the same strict physical-drop settlement as its books.
    fastnbt::to_bytes(&nbt!({
        "id": BLANK, "count": i32::try_from(count).ok()?, "components": {}
    }))
    .ok()
}

pub(super) struct Machine {
    pub before: EntitySnapshot,
    nbt: HashMap<String, Value>,
    pub data: MachineData,
}
impl Machine {
    pub(super) fn read(world: World<'_>, pos: Pos) -> Option<Self> {
        let before = world.entity_snapshot(pos)?;
        if !is_cannon(before.state) {
            return None;
        }
        let nbt = fastnbt::from_bytes::<HashMap<String, Value>>(&before.nbt).ok()?;
        let data = nbt.get(KEY).map_or_else(
            || Some(MachineData::default()),
            |value| fastnbt::from_value(value).ok(),
        )?;
        Some(Self { before, nbt, data })
    }
    pub(super) fn bytes(&mut self) -> Option<Vec<u8>> {
        self.nbt
            .insert(KEY.into(), fastnbt::to_value(&self.data).ok()?);
        fastnbt::to_bytes(&self.nbt).ok()
    }
    pub(super) fn write(&mut self, world: World<'_>, pos: Pos) -> Option<bool> {
        let bytes = self.bytes()?;
        Some(world.compare_entity(pos, &self.before, &bytes))
    }
    pub(super) fn with_feed(
        &mut self,
        world: World<'_>,
        pos: Pos,
        save: &SavedFeed,
    ) -> Option<bool> {
        let nbt = self.bytes()?;
        let bytes = save.bytes()?;
        Some(if save.changed(&bytes) {
            world.compare_entity_archive(pos, &self.before, &nbt, save.edit(&bytes))
        } else {
            world.compare_entity(pos, &self.before, &nbt)
        })
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Feed {
    pub index: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub aim: Option<[i32; 3]>,
    pub finishing: bool,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub printing_entities: bool,
    pub fuel: u32,
    pub pending: Vec<ByteArray>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub flights: Vec<Flight>,
}

impl Feed {
    pub(super) fn in_progress(&self) -> bool {
        self.finishing || self.printing_entities || self.index != 0
    }

    pub(super) fn start_entities(&mut self) {
        self.index = 0;
        self.finishing = false;
        self.printing_entities = true;
    }

    pub(super) fn start_finishing(&mut self) {
        self.index = 0;
        self.finishing = true;
    }

    pub(super) fn finish(&mut self) {
        self.index = 0;
        self.finishing = false;
        self.printing_entities = false;
        self.aim = None;
    }

    pub(super) fn aim_at(&mut self, at: Pos) {
        self.aim = Some([at.x, at.y, at.z]);
    }

    pub(super) fn reserved(&self, item: &str) -> Option<u32> {
        self.pending.iter().try_fold(0u32, |total, stack| {
            let bytes: Vec<u8> = stack.iter().copied().map(i8::cast_unsigned).collect();
            let saved: Value = fastnbt::from_bytes(&bytes).ok()?;
            if crate::processing_recipes::item_id(&saved)? != item {
                return Some(total);
            }
            let count = u32::try_from(crate::belt_inventory::count(&saved)).ok()?;
            total.checked_add(count)
        })
    }
    pub(super) fn reserve(&mut self, stack: &[u8]) {
        self.pending.push(ByteArray::new(
            stack.iter().copied().map(u8::cast_signed).collect(),
        ));
    }
}

pub(super) struct SavedFeed {
    id: String,
    key: Key,
    expected: Option<Vec<u8>>,
    values: BTreeMap<String, Feed>,
}
impl SavedFeed {
    pub(super) fn read(world: World<'_>, pos: Pos) -> Option<Self> {
        let dimension = world.dimension_id()?;
        let id = format!("{dimension}/{}/{}/{}", pos.x, pos.y, pos.z);
        let key = *SAVE.get()?;
        let expected = saved_data::require().ok()?.read(&world, key);
        let values = match expected.as_deref() {
            Some(bytes) => fastnbt::from_bytes(bytes).ok()?,
            None => BTreeMap::new(),
        };
        Some(Self {
            id,
            key,
            expected,
            values,
        })
    }
    pub(super) fn contains(&self) -> bool {
        self.values.contains_key(&self.id)
    }
    pub(super) fn feed(&self) -> Feed {
        self.values.get(&self.id).cloned().unwrap_or_default()
    }
    pub(super) fn set(&mut self, feed: Feed) {
        if !feed.in_progress()
            && feed.fuel == 0
            && feed.pending.is_empty()
            && feed.flights.is_empty()
        {
            self.values.remove(&self.id);
        } else {
            self.values.insert(self.id.clone(), feed);
        }
    }
    pub(super) fn erase(&mut self) {
        self.values.remove(&self.id);
    }
    pub(super) fn parts(&self) -> Vec<Vec<u8>> {
        self.feed()
            .pending
            .iter()
            .map(|stack| stack.iter().copied().map(i8::cast_unsigned).collect())
            .collect()
    }
    pub(super) fn bytes(&self) -> Option<Vec<u8>> {
        fastnbt::to_bytes(&self.values).ok()
    }
    pub(super) fn changed(&self, next: &[u8]) -> bool {
        self.expected
            .as_deref()
            .map_or(!self.values.is_empty(), |original| original != next)
    }
    pub(super) fn advance(&mut self, bytes: Vec<u8>) {
        self.expected = Some(bytes);
    }
    pub(super) fn edit<'a>(&'a self, replacement: &'a [u8]) -> ArchiveEdit<'a> {
        ArchiveEdit {
            key: self.key,
            expected: self.expected.as_deref(),
            replacement,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finished_cannon_blank_has_canonical_empty_component_patch() {
        let image: Value = fastnbt::from_bytes(&blank(1).unwrap()).unwrap();
        assert_eq!(image, nbt!({"id": BLANK, "count": 1_i32, "components": {}}));
    }
}
