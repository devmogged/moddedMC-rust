use std::{
    collections::{BTreeMap, HashMap},
    fs::File,
    io::Read,
    sync::{Mutex, OnceLock},
};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    effects::{self, Effects, SOUND_PLAYERS},
    interaction::{ItemUse, ItemUseResult, ItemUseStagePhase},
    lifecycle::{self, Lifecycle},
    mobs::{self, Mobs, MobsExtension},
    player_swing::{self, PlayerSwing},
    player_transactions::{
        self, ArchiveEdit, ArchiveTransfers, EquippedArchiveTransactions, SlotEdit,
    },
    saved_data::{self, Key, SavedData},
};
use serde::Deserialize;
use serde_json::json;

use super::{CODEX, cave_biome};

#[derive(Default, Deserialize)]
struct Config {
    #[serde(default, rename = "item-behavior")]
    items: ItemBehavior,
}

#[derive(Default, Deserialize)]
#[serde(default)]
struct ItemBehavior {
    only_one_research_needed: bool,
}

fn one_research() -> bool {
    let Ok(file) = File::open("config/alexscaves-general.toml") else {
        return false;
    };
    let mut text = String::new();
    if file.take(64 * 1024).read_to_string(&mut text).is_err() {
        return false;
    }
    match toml::from_str::<Config>(&text) {
        Ok(config) => config.items.only_one_research_needed,
        Err(error) => {
            moddedmc_api::warn(&format!("Could not load alexscaves-general.toml: {error}"));
            false
        }
    }
}

struct Host {
    mobs: Mobs,
    saved: SavedData,
    archive: ArchiveTransfers,
    transactions: EquippedArchiveTransactions,
    messages: Lifecycle,
    swing: PlayerSwing,
    effects: Effects,
    one_research: bool,
}

static HOST: OnceLock<Host> = OnceLock::new();
static PROGRESS: OnceLock<Key> = OnceLock::new();
// Creative and survival share the same save-wide record across dimensions.
static COMMIT: Mutex<()> = Mutex::new(());
type Progress = BTreeMap<String, BTreeMap<String, u8>>;

pub(super) fn require() -> Result<(), InterfaceUnavailable> {
    let mobs = mobs::require()?;
    mobs.require_extension(MobsExtension::Taming)?;
    let _ = HOST.set(Host {
        mobs,
        saved: saved_data::require()?,
        archive: player_transactions::require_archive_transfers()?,
        transactions: player_transactions::require_equipped_archive_transactions()?
            .require_item_use()?,
        messages: lifecycle::require()?.require_components()?,
        swing: player_swing::require()?,
        effects: effects::require()?,
        one_research: one_research(),
    });
    Ok(())
}

pub(super) fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let host = HOST.get().ok_or(RegistrationError::InvalidDefinition)?;
    let key = host.saved.register(registry, "cave_book_progress")?;
    PROGRESS
        .set(key)
        .map_err(|_| RegistrationError::InvalidDefinition)
}

const CATEGORIES: [&str; 6] = [
    "empty",
    "general",
    "resources",
    "mobs",
    "utilities",
    "secrets",
];

fn unlock_next(biome: &str, current: u8, all: bool) -> Option<u8> {
    let last = match biome {
        "alexscaves:primordial_caves" | "alexscaves:toxic_caves" => 5,
        _ => 4,
    };
    (current < last).then(|| if all { last } else { current + 1 })
}

fn biome_id(value: &str) -> Option<String> {
    let (namespace, path) = value.split_once(':').unwrap_or(("minecraft", value));
    let valid = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit() || b"_.-".contains(&c);
    if path.is_empty()
        || !namespace.bytes().all(valid)
        || !path.bytes().all(|c| valid(c) || c == b'/')
    {
        return None;
    }
    let namespace = if namespace.is_empty() {
        "minecraft"
    } else {
        namespace
    };
    Some(format!("{namespace}:{path}"))
}

fn debit(mut stack: HashMap<String, Value>) -> Option<Vec<u8>> {
    let Value::Int(count) = stack.get_mut("count")? else {
        return None;
    };
    match *count {
        1 => Some(Vec::new()),
        2.. => {
            *count -= 1;
            fastnbt::to_bytes(&stack).ok()
        }
        _ => None,
    }
}

fn message(biome: &str, category: u8, all: bool) -> serde_json::Value {
    let name = json!({"translate": format!("biome.{}", biome.replace(':', "."))});
    if all {
        return json!({"translate":"item.alexscaves.cave_codex.add_all","with":[name]});
    }
    let page = CATEGORIES[usize::from(category)];
    let mut component = json!({
        "translate":"item.alexscaves.cave_codex.add",
        "with":[name, {"translate":format!("item.alexscaves.cave_book.{page}")}]
    });
    if page == "secrets" {
        component["color"] = json!("light_purple");
    }
    component
}

pub(crate) fn use_codex(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> ItemUseResult {
    if ctx.item != CODEX {
        return ItemUseResult::Pass;
    }
    research(ctx).unwrap_or(ItemUseResult::Pass)
}

fn research(ctx: &mut ItemUse<'_, ItemUseStagePhase>) -> Option<ItemUseResult> {
    let host = HOST.get()?;
    let key = *PROGRESS.get()?;
    let entity = ctx.player?;
    let player = entity.as_player()?;
    let uuid = u128::from_be_bytes(host.mobs.uuid(entity)?);
    let before = ctx.stack.read()?;
    let stack = fastnbt::from_bytes(&before).ok()?;
    let biome = biome_id(cave_biome(&stack)?)?;
    let guard = COMMIT.lock().ok()?;
    let expected = host.archive.read(ctx.world, key)?;
    let mut progress: Progress = match &expected {
        None => Progress::new(),
        Some(bytes) => serde_json::from_slice(bytes).ok()?,
    };
    let page = progress
        .entry(format!("{uuid:032x}"))
        .or_default()
        .entry(biome.clone())
        .or_default();
    let Some(next) = unlock_next(&biome, *page, host.one_research) else {
        drop(guard);
        host.messages.send_component(
            player,
            r#"{"translate":"item.alexscaves.cave_codex.end","color":"red"}"#,
            true,
        );
        return Some(ItemUseResult::Pass);
    };
    *page = next;
    let replacement = serde_json::to_vec(&progress).ok()?;
    let committed = if ctx.creative {
        host.saved.commit(&ctx.world, key, &replacement)?
    } else {
        let selected = entity.player_selected_slot()?;
        let slot = if ctx.main_hand { selected } else { 40 };
        let after = debit(stack)?;
        host.transactions.compare_item_use(
            ctx.world,
            entity,
            ArchiveEdit {
                key,
                expected: expected.as_deref(),
                replacement: &replacement,
                slots: &[SlotEdit {
                    slot,
                    expected: &before,
                    replacement: &after,
                }],
                selected: Some(u8::try_from(selected).ok()?),
                selected_after: None,
                cursor: None,
                item: None,
            },
        )
    };
    drop(guard);
    if !committed {
        return None;
    }
    host.swing.swing(player, ctx.main_hand);
    host.messages.send_component(
        player,
        &message(&biome, next, host.one_research).to_string(),
        true,
    );
    let pos = player.position();
    host.effects.play_sound(
        ctx.world,
        [pos.x, pos.y, pos.z],
        "minecraft:entity.experience_orb.pickup",
        SOUND_PLAYERS,
        1.0,
        1.0,
    );
    Some(ItemUseResult::Handled)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_primordial_and_toxic_caves_have_a_fifth_page() {
        for biome in ["alexscaves:primordial_caves", "alexscaves:toxic_caves"] {
            assert_eq!(unlock_next(biome, 4, false), Some(5));
            assert_eq!(unlock_next(biome, 0, true), Some(5));
            assert_eq!(unlock_next(biome, 5, true), None);
            assert_eq!(message(biome, 5, false)["color"], "light_purple");
            assert!(message(biome, 5, true).get("color").is_none());
        }
        assert_eq!(unlock_next("alexscaves:candy_cavity", 1, true), Some(4));
        assert_eq!(unlock_next("alexscaves:candy_cavity", 4, false), None);
    }
}
