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

fn show(player: &Player<'_>, action: &str, target: Option<Entity<'_>>) {
    if let Some(menu) = BOOK.menu_localized(
        action,
        player.locale().as_deref(),
        |_| Visibility::Hidden,
        |e| fallback(e, target),
    ) {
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
