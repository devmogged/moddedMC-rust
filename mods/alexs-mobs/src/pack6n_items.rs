//! The dictionary and inventory icon from Alex's Mobs 1.22.9.
use crate::release_book::BOOK;
use fastnbt::Value;
use moddedmc_api::{
    Player, RegistrationError, Registry,
    content::World,
    entities::Entity,
    guide::{Entry, Visibility},
    interaction::{self, UseItem, UseMob, UseResult},
    items::{self, Item},
    lifecycle, mobs, player_transactions, saved_data, tags,
};

use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock},
};

pub(super) const DICTIONARY: &str = "alexsmobs:animal_dictionary";
static GIFT: OnceLock<saved_data::Key> = OnceLock::new();
static GIFT_LOCK: Mutex<()> = Mutex::new(());
const TAB_ICON: &str = "alexsmobs:tab_icon";

fn tab_icon() -> Item<'static> {
    Item {
        id: TAB_ICON,
        display_name: "Alex's Mobs",
        carrier: "minecraft:paper",
        model: "minecraft:item/paper",
    }
}

fn dictionary_defaults() -> Result<Vec<u8>, RegistrationError> {
    fastnbt::to_bytes(&super::MobNbt::from([
        ("id".into(), Value::String("minecraft:book".into())),
        (
            "components".into(),
            Value::Compound(super::MobNbt::from([
                ("minecraft:max_stack_size".into(), Value::Int(1)),
                (
                    "minecraft:lore".into(),
                    Value::List(vec![Value::String("By Professor Alex Khaan".into())]),
                ),
            ])),
        ),
    ]))
    .map_err(|_| RegistrationError::InvalidDefinition)
}

pub(super) fn register(reg: &mut Registry<'_>) -> Result<(), RegistrationError> {
    let missing = |_| RegistrationError::InvalidDefinition;
    player_transactions::require_durable_overflow_give().map_err(missing)?;
    moddedmc_api::equipment::require()
        .and_then(|equipment| equipment.require_held_item_use_recording())
        .map_err(missing)?;
    let gift = saved_data::require()
        .map_err(missing)?
        .register(reg, "dictionary_recipients")?;
    GIFT.set(gift).map_err(|_| RegistrationError::DuplicateId)?;
    lifecycle::require()
        .map_err(missing)?
        .require_player_join()
        .map_err(missing)?
        .on_player_join(reg, player_join)?;
    let interaction = interaction::require().map_err(missing)?;
    interaction.on_use_living(reg, use_living)?;
    items::require_defaults()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(
            reg,
            &Item {
                id: DICTIONARY,
                display_name: "Animal Dictionary",
                carrier: "minecraft:book",
                model: "minecraft:item/book",
            },
            &dictionary_defaults()?,
        )?;
    // Retain the render-only icon for future Companion presentation.
    let items = items::require().map_err(missing)?;
    items.add_item(reg, &tab_icon())?;
    if items.require_hide_from_creative().is_ok() {
        items.hide_from_creative(reg, TAB_ICON)?;
    }
    Ok(())
}

fn title(name: &str) -> String {
    name.split('_')
        .map(|part| {
            let mut chars = part.chars();
            chars.next().map_or_else(String::new, |first| {
                first.to_uppercase().chain(chars).collect()
            })
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn fallback(entry: &Entry, target: Option<Entity<'_>>) -> String {
    let name = entry.path;
    if name == "root" {
        return "Use the dictionary on a creature to open its entry.".into();
    }
    let mut lines = Vec::new();
    if let Some((health, max)) = target.and_then(|target| mobs::require().ok()?.health(target)) {
        lines.push(format!("Health {health} / {max}"));
    }
    if let Ok(tags) = tags::require() {
        for (suffix, label) in [
            ("foodstuffs", "Food"),
            ("breedables", "Breeding"),
            ("tameables", "Taming"),
        ] {
            if let Some(items) = tags.values("item", &format!("alexsmobs:{name}_{suffix}"))
                && !items.is_empty()
            {
                let items = items
                    .iter()
                    .map(|item| title(item.split_once(':').map_or(item.as_str(), |(_, path)| path)))
                    .collect::<Vec<_>>()
                    .join(", ");
                lines.push(format!("{label}: {items}"));
            }
        }
    }
    if lines.is_empty() {
        lines.push(format!("alexsmobs:{name}"));
    }
    lines.join("\n")
}

fn illustrated_content(
    key: &str,
    locale: Option<&str>,
    read: &impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<serde_json::Value> {
    use moddedmc_api::guide::locale_key;
    use serde_json::Value as Json;

    BOOK.entries.iter().find(|entry| entry.path == key)?;
    let load = |language: &str| -> Option<Json> {
        let raw = read(&format!("{}/illustrated/{language}/{key}.bin", BOOK.id))?;
        if raw.is_empty() || raw.len() > 65_536 {
            return None;
        }
        let content: Json = serde_json::from_slice(&raw).ok()?;
        let last = content.get("last")?.as_u64()?;
        let lines = content.get("lines")?.as_array()?;
        if content.get("version")?.as_u64()? != 1
            || content.get("key")?.as_str()? != key
            || last > 63
            || lines.len() > 2048
        {
            return None;
        }
        for line in lines {
            let row = line.as_array()?;
            if row.len() != 4
                || row.first()?.as_u64()? > last
                || row.get(1)?.as_u64()? > 389
                || row.get(2)?.as_u64()? > 511
                || row.get(3)?.as_str()?.len() > 65_536
            {
                return None;
            }
        }
        for (field, max) in [("entities", 32), ("items", 16), ("recipes", 16)] {
            let rows = content.get(field)?.as_array()?;
            if rows.len() > max {
                return None;
            }
            for row in rows {
                let scale = row.get("scale")?.as_f64()?;
                if row.get("page")?.as_u64()? > last
                    || row.get("x")?.as_u64()? > 389
                    || row.get("y")?.as_u64()? > 193
                    || !scale.is_finite()
                    || scale <= 0.0
                    || scale > 16.0
                {
                    return None;
                }
                match field {
                    "entities" => {
                        row.get("entity")?.as_str()?;
                        row.get("follow")?.as_bool()?;
                        for axis in ["pitch", "yaw", "roll"] {
                            if row.get(axis)?.as_f64()?.abs() > 360.0 {
                                return None;
                            }
                        }
                    }
                    "items" => {
                        row.get("item")?.as_str()?;
                        let cycle = row.get("cycle")?.as_array()?;
                        if cycle.is_empty()
                            || cycle.len() > 256
                            || !(1..=1200).contains(&row.get("period")?.as_u64()?)
                        {
                            return None;
                        }
                    }
                    _ => {
                        row.get("id")?.as_str()?;
                        row.get("shapeless")?.as_bool()?;
                        if !(1..=9).contains(&row.get("cells")?.as_array()?.len()) {
                            return None;
                        }
                        row.get("result")?.get("item")?.as_str()?;
                    }
                }
            }
        }
        Some(content)
    };
    locale
        .and_then(locale_key)
        .filter(|language| language != "en_us")
        .and_then(|language| load(&language))
        .or_else(|| load("en_us"))
}

fn illustrated(
    action: &str,
    locale: Option<&str>,
    menu: &moddedmc_api::Menu,
    read: impl Fn(&str) -> Option<Vec<u8>>,
) -> Option<moddedmc_api::MenuButton> {
    use serde_json::{Map, Value as Json, json};

    let rest = action.strip_prefix(BOOK.id)?.strip_prefix('/')?;
    let index = rest.starts_with("index/");
    let key = if index {
        "root"
    } else {
        rest.strip_prefix("entry/")?
    };
    if read(&format!("{}/illustrated.bin", BOOK.id))?.as_slice() != b"2" {
        return None;
    }
    let content = illustrated_content(key, locale, &read)?;
    let mut state = json!({"title": menu.title, "key": key, "content": content});
    let mut actions = Map::new();
    if index {
        let prefix = format!("{}/entry/", BOOK.id);
        let mut links = Map::new();
        for n in 0..BOOK.entries.len() {
            let Some(part) = BOOK.menu_localized(
                &format!("{}/index/{n}", BOOK.id),
                locale,
                |_| Visibility::Hidden,
                |_| String::new(),
            ) else {
                break;
            };
            for button in part.buttons {
                let Some(path) = button.action.strip_prefix(&prefix) else {
                    continue;
                };
                if path == "root" {
                    continue;
                }
                links.insert(
                    path.to_owned(),
                    json!({"title": button.label, "action": button.action}),
                );
                actions.insert(button.action, Json::Bool(false));
            }
        }
        if links.is_empty() || links.len() > 512 {
            return None;
        }
        state["links"] = Json::Object(links);
    } else {
        let prefix = format!("{}/index/", BOOK.id);
        let back = menu
            .buttons
            .iter()
            .find(|button| button.action.starts_with(&prefix))?;
        state["back"] = json!(back.action);
        actions.insert(back.action.clone(), Json::Bool(false));
    }
    let tooltip = json!({
        "book_v2": {"id": BOOK.id, "state": state, "actions": actions}
    })
    .to_string();
    (tooltip.len() <= 250 * 1024).then(|| moddedmc_api::MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip,
    })
}

fn show(player: &Player<'_>, action: &str, target: Option<Entity<'_>>) {
    let locale = player.locale();
    if let Some(mut menu) = BOOK.menu_localized(
        action,
        locale.as_deref(),
        |_| Visibility::Hidden,
        |entry| fallback(entry, target),
    ) {
        if let Ok(files) = moddedmc_api::resources::require()
            && let Some(marker) =
                illustrated(action, locale.as_deref(), &menu, |path| files.read(path))
        {
            menu.buttons.push(marker);
        }
        player.show_menu(&menu);
    }
}

fn index(player: &Player<'_>) {
    show(player, &format!("{}/index/0", BOOK.id), None);
}

pub(super) fn use_item(click: &mut UseItem<'_>) -> UseResult {
    if let Some(entity) = click.player
        && let Some(player) = entity.as_player()
    {
        if let Ok(equipment) = moddedmc_api::equipment::require() {
            equipment.record_held_item_use(entity, DICTIONARY, false);
        }
        index(&player);
        UseResult::Consume
    } else {
        UseResult::Pass
    }
}

fn use_living(click: &mut UseMob<'_>) -> UseResult {
    if click
        .stack
        .read()
        .as_deref()
        .and_then(super::pack2_items::item)
        .as_deref()
        != Some(DICTIONARY)
    {
        return UseResult::Pass;
    }
    let (Some(entity), Some(target), Ok(mobs)) = (click.player, click.mob, mobs::require()) else {
        return UseResult::Consume;
    };
    let Some(player) = entity.as_player() else {
        return UseResult::Consume;
    };
    if let Ok(equipment) = moddedmc_api::equipment::require() {
        equipment.record_held_item_use(entity, DICTIONARY, true);
    }
    if let Some(name) = mobs
        .kind(target)
        .and_then(|id| id.strip_prefix("alexsmobs:"))
    {
        let name = match name {
            "bone_serpent_part" => "bone_serpent",
            "centipede_head" | "centipede_body" | "centipede_tail" => "cave_centipede",
            "void_worm_part" => "void_worm",
            "anaconda_part" => "anaconda",
            "murmur_head" => "murmur",
            other => other,
        };
        if BOOK.entries.iter().any(|entry| entry.path == name) {
            show(&player, &format!("{}/entry/{name}", BOOK.id), Some(target));
        } else {
            index(&player);
        }
    }
    UseResult::Consume
}

pub(super) fn menu_click(player: &Player<'_>, action: &str) {
    show(player, action, None);
}

fn player_join(world: World<'_>, player: Player<'_>, uuid: [u8; 16]) {
    if !super::config::give_book_on_startup() {
        return;
    }
    let (Some(&key), Ok(data), Ok(transfer), Ok(overflow)) = (
        GIFT.get(),
        saved_data::require(),
        player_transactions::require_archive_transfers(),
        player_transactions::require_durable_overflow_give(),
    ) else {
        return;
    };
    let _guard = GIFT_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(existing) = transfer.read(world, key) else {
        return;
    };
    let existing = if let Some(existing) = existing {
        existing
    } else {
        if data.commit(&world, key, b"[]") != Some(true) {
            return;
        }
        b"[]".to_vec()
    };
    let Ok(mut recipients) = serde_json::from_slice::<BTreeSet<[u8; 16]>>(&existing) else {
        return;
    };
    if !recipients.insert(uuid) {
        return;
    }
    let stack = super::MobNbt::from([
        ("id".into(), Value::String(DICTIONARY.into())),
        ("count".into(), Value::Int(1)),
    ]);
    let (Ok(replacement), Ok(stack)) = (serde_json::to_vec(&recipients), fastnbt::to_bytes(&stack))
    else {
        return;
    };
    player.with_entity_context(|world, entity| {
        overflow.give_archive(world, entity, &stack, key, &existing, &replacement)
    });
}

#[cfg(test)]
mod illustrated_tests {
    use super::*;
    use serde_json::{Value as Json, json};

    fn page(key: &str, text: &str) -> Vec<u8> {
        json!({
            "version":1,"key":key,"last":2,
            "lines":[[0,10,34,text]],"entities":[],"items":[],"recipes":[]
        })
        .to_string()
        .into_bytes()
    }

    #[test]
    fn locale_fallback_is_per_request_and_never_reads_an_unlisted_path() {
        let read = |path: &str| match path {
            "alexsmobs:dictionary/illustrated/es_es/lobster.bin" => Some(page("lobster", "es")),
            "alexsmobs:dictionary/illustrated/fr_fr/lobster.bin" => Some(page("wrong", "fr")),
            "alexsmobs:dictionary/illustrated/en_us/lobster.bin" => Some(page("lobster", "en")),
            _ => None,
        };
        for (language, expected) in [
            ("ES-es", "es"),
            ("fr_fr", "en"),
            ("../es_es", "en"),
            ("en_us", "en"),
        ] {
            let Some(value) = illustrated_content("lobster", Some(language), &read) else {
                panic!("expected validated localized content");
            };
            assert_eq!(value["lines"][0][3], expected);
        }
        assert!(illustrated_content("../lobster", None, &|_| panic!("unsafe read")).is_none());
        assert!(illustrated_content("lobster", None, &|_| Some(vec![0; 65_537])).is_none());
        assert!(illustrated_content("lobster", None, &|_| Some(b"{}".to_vec())).is_none());
    }

    #[test]
    fn marker_is_opt_in_and_only_index_links_are_authorized() {
        let action = "alexsmobs:dictionary/index/0";
        let Some(menu) =
            BOOK.menu_localized(action, None, |_| Visibility::Hidden, |_| String::new())
        else {
            panic!("expected guide index");
        };
        assert!(illustrated(action, None, &menu, |_| None).is_none());
        assert!(illustrated(action, None, &menu, |_| Some(b"1".to_vec())).is_none());
        let Some(marker) = illustrated(action, None, &menu, |path| match path {
            "alexsmobs:dictionary/illustrated.bin" => Some(b"2".to_vec()),
            "alexsmobs:dictionary/illustrated/en_us/root.bin" => Some(page("root", "intro")),
            _ => None,
        }) else {
            panic!("expected illustrated menu");
        };
        assert_eq!(marker.action, "moddedmc:pack_screen");
        let Ok(value) = serde_json::from_str::<Json>(&marker.tooltip) else {
            panic!("expected JSON marker");
        };
        let definition = &value["book_v2"];
        assert_eq!(definition["id"], BOOK.id);
        assert_eq!(definition["actions"].as_object().map(|v| v.len()), Some(89));
        assert_eq!(definition["state"]["links"]["triops"]["title"], "Triops");
        assert!(definition["state"]["links"].get("sea_bear").is_none());
        assert_eq!(
            definition["actions"]["alexsmobs:dictionary/entry/lobster"],
            false
        );
        assert!(menu.buttons.iter().any(|button| button.label == "About"));
    }

    #[test]
    fn direct_only_entry_keeps_its_sdk_back_action() {
        let menu = moddedmc_api::Menu {
            title: "Sea Bear".into(),
            body: "fallback".into(),
            buttons: vec![moddedmc_api::MenuButton {
                label: "Index".into(),
                action: "alexsmobs:dictionary/index/0".into(),
                tooltip: String::new(),
            }],
        };
        let read = |path: &str| match path {
            "alexsmobs:dictionary/illustrated.bin" => Some(b"2".to_vec()),
            "alexsmobs:dictionary/illustrated/en_us/sea_bear.bin" => Some(page("sea_bear", "sea")),
            _ => None,
        };
        let Some(marker) = illustrated("alexsmobs:dictionary/entry/sea_bear", None, &menu, read)
        else {
            panic!("expected direct-only entry");
        };
        let Ok(value) = serde_json::from_str::<Json>(&marker.tooltip) else {
            panic!("expected JSON marker");
        };
        assert_eq!(value["book_v2"]["state"]["back"], menu.buttons[0].action);
        assert!(illustrated("alexsmobs:dictionary/page/1/sea_bear", None, &menu, read).is_none());
    }
}
