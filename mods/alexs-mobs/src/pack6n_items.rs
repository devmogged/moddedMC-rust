//! The dictionary and inventory icon from Alex's Mobs 1.22.9.
use fastnbt::Value;
use moddedmc_api::{
    Menu, MenuButton, Player, RegistrationError, Registry,
    content::World,
    entities::Entity,
    interaction::{self, UseItem, UseMob, UseResult},
    items::{self, Item},
    lifecycle, mobs, player_transactions, resources, saved_data, tags,
};

use std::{
    collections::BTreeSet,
    sync::{Mutex, OnceLock},
};

pub(super) const DICTIONARY: &str = "alexsmobs:animal_dictionary";
const ACTION: &str = "alexsmobs:dictionary/";
const PAGE: usize = 12;
const TEXT_PAGE: usize = 700;
static GIFT: OnceLock<saved_data::Key> = OnceLock::new();
static GIFT_LOCK: Mutex<()> = Mutex::new(());
const TAB_ICON: &str = "alexsmobs:tab_icon";

const ENTRIES: &[&str] = &[
    "alligator_snapping_turtle",
    "anaconda",
    "anteater",
    "bald_eagle",
    "banana_slug",
    "bison",
    "blobfish",
    "blue_jay",
    "bone_serpent",
    "bunfungus",
    "cachalot_whale",
    "caiman",
    "capuchin_monkey",
    "catfish",
    "cave_centipede",
    "cockroach",
    "comb_jelly",
    "cosmaw",
    "cosmic_cod",
    "crimson_mosquito",
    "crocodile",
    "crow",
    "devils_hole_pupfish",
    "dropbear",
    "elephant",
    "emu",
    "endergrade",
    "enderiophage",
    "farseer",
    "flutter",
    "fly",
    "flying_fish",
    "frilled_shark",
    "froststalker",
    "gazelle",
    "gelada_monkey",
    "giant_squid",
    "gorilla",
    "grizzly_bear",
    "guster",
    "hammerhead_shark",
    "hummingbird",
    "jerboa",
    "kangaroo",
    "komodo_dragon",
    "laviathan",
    "leafcutter_ant",
    "lobster",
    "maned_wolf",
    "mantis_shrimp",
    "mimic_octopus",
    "mimicube",
    "moose",
    "mudskipper",
    "mungus",
    "murmur",
    "orca",
    "platypus",
    "potoo",
    "raccoon",
    "rain_frog",
    "rattlesnake",
    "rhinoceros",
    "roadrunner",
    "rocky_roller",
    "sea_bear",
    "seagull",
    "seal",
    "shoebill",
    "skelewag",
    "skreecher",
    "skunk",
    "snow_leopard",
    "soul_vulture",
    "spectre",
    "straddler",
    "stradpole",
    "sugar_glider",
    "sunbird",
    "tarantula_hawk",
    "tasmanian_devil",
    "terrapin",
    "tiger",
    "toucan",
    "triops",
    "tusklin",
    "underminer",
    "void_worm",
    "warped_mosco",
    "warped_toad",
];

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
    // shortcut: the renderer-only icon and exclusion from the creative
    // inventory need companion rendering and creative-tab registration support.
    items::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .add_item(reg, &tab_icon())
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

fn button(label: impl Into<String>, action: &str) -> MenuButton {
    MenuButton {
        label: label.into(),
        tooltip: String::new(),
        action: format!("{ACTION}{action}"),
    }
}

fn index(player: &Player<'_>, page: usize) {
    let pages = ENTRIES.len().div_ceil(PAGE);
    let page = page.min(pages - 1);
    let start = page * PAGE;
    let mut buttons: Vec<_> = ENTRIES
        .iter()
        .skip(start)
        .take(PAGE)
        .map(|entry| button(title(entry), &format!("entry/{entry}")))
        .collect();
    if page == 0 && release_pages("root").is_some() {
        buttons.push(button("About", "entry/root"));
    }
    if page > 0 {
        buttons.push(button("Previous", &format!("index/{}", page - 1)));
    }
    if page + 1 < pages {
        buttons.push(button("Next", &format!("index/{}", page + 1)));
    }
    player.show_menu(&Menu {
        title: "Animal Dictionary".into(),
        body: format!(
            "Species {}?{} of {}",
            start + 1,
            (start + PAGE).min(ENTRIES.len()),
            ENTRIES.len()
        ),
        buttons,
    });
}

/// The release wraps its prose into fixed-width lines for its own renderer.
/// Explicit NEWLINE markers, rather than those physical lines, delimit paragraphs.
fn text_pages(text: &str) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    for paragraph in text.split("<NEWLINE>") {
        let mut first = true;
        for word in paragraph.split_whitespace() {
            let separator = if page.is_empty() {
                ""
            } else if first {
                "\n\n"
            } else {
                " "
            };
            if !page.is_empty() && page.len() + separator.len() + word.len() > TEXT_PAGE {
                pages.push(std::mem::take(&mut page));
            } else {
                page.push_str(separator);
            }
            page.push_str(word);
            first = false;
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

fn release_pages(name: &str) -> Option<Vec<String>> {
    let bytes = resources::require()
        .ok()?
        .read(&format!("alexsmobs:dictionary/{name}.0.bin"))?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let pages = text_pages(text);
    (!pages.is_empty()).then_some(pages)
}

fn entry(player: &Player<'_>, name: &str, target: Option<Entity<'_>>, page: usize) {
    let place = if name == "root" {
        0
    } else if let Ok(place) = ENTRIES.binary_search(&name) {
        place
    } else {
        index(player, 0);
        return;
    };
    if let Some(pages) = release_pages(name) {
        let page = page.min(pages.len() - 1);
        let mut buttons = vec![button("Index", &format!("index/{}", place / PAGE))];
        if page > 0 {
            buttons.push(button("Previous", &format!("entry/{name}/{}", page - 1)));
        }
        if page + 1 < pages.len() {
            buttons.push(button("Next", &format!("entry/{name}/{}", page + 1)));
        }
        let heading = if name == "root" {
            "Animal Dictionary".into()
        } else {
            title(name)
        };
        player.show_menu(&Menu {
            title: heading,
            body: format!("{} / {}\n\n{}", page + 1, pages.len(), pages[page]),
            buttons,
        });
        return;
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
                lines.push(format!("{label} ? {items}"));
            }
        }
    }
    if lines.is_empty() {
        lines.push(format!("alexsmobs:{name}"));
    }
    player.show_menu(&Menu {
        title: title(name),
        body: lines.join("\n"),
        buttons: vec![button("Index", &format!("index/{}", place / PAGE))],
    });
}

pub(super) fn use_item(click: &mut UseItem<'_>) -> UseResult {
    if let Some(entity) = click.player
        && let Some(player) = entity.as_player()
    {
        if let Ok(equipment) = moddedmc_api::equipment::require() {
            equipment.record_held_item_use(entity, DICTIONARY, false);
        }
        index(&player, 0);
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
        entry(&player, name, Some(target), 0);
    }
    UseResult::Consume
}

pub(super) fn menu_click(player: &Player<'_>, action: &str) {
    let Some(action) = action.strip_prefix(ACTION) else {
        return;
    };
    if let Some(name) = action.strip_prefix("entry/") {
        let (name, page) = name
            .split_once('/')
            .map_or((name, Some(0)), |(name, page)| (name, page.parse().ok()));
        if let Some(page) = page {
            entry(player, name, None, page);
        }
    } else if let Some(page) = action
        .strip_prefix("index/")
        .and_then(|value| value.parse().ok())
    {
        index(player, page);
    }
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
mod tests {
    use super::*;

    #[test]
    fn release_text_preserves_paragraphs_and_reflows_lines() {
        assert_eq!(
            text_pages("<NEWLINE>\r\nA wrapped\n line.<NEWLINE>\nSecond paragraph."),
            ["A wrapped line.\n\nSecond paragraph."]
        );
        assert!(text_pages("<NEWLINE>\n").is_empty());
    }

    #[test]
    fn release_text_paginates_without_losing_words() {
        let text = "élan ".repeat(400);
        let pages = text_pages(&text);
        assert!(pages.len() > 1);
        assert!(pages.iter().all(|page| page.len() <= TEXT_PAGE));
        assert_eq!(
            pages.join(" ").split_whitespace().collect::<Vec<_>>(),
            text.split_whitespace().collect::<Vec<_>>()
        );
    }

    #[test]
    fn dictionary_is_unstackable_and_uses_source_recipe() {
        let nbt: super::super::MobNbt =
            fastnbt::from_bytes(&dictionary_defaults().unwrap()).unwrap();
        let Value::Compound(components) = &nbt["components"] else {
            panic!("components")
        };
        assert_eq!(components["minecraft:max_stack_size"], Value::Int(1));
        assert_eq!(
            components["minecraft:lore"],
            Value::List(vec![Value::String("By Professor Alex Khaan".into())])
        );
        let recipe: serde_json::Value = serde_json::from_str(include_str!(
            "../resources/data/alexsmobs/recipe/animal_dictionary.json"
        ))
        .unwrap();
        assert_eq!(
            recipe["ingredients"],
            serde_json::json!([
                {"item":"minecraft:book"}, {"tag":"alexsmobs:animal_dictionary_ingredient"}, {"tag":"c:dyes/green"}
            ])
        );
        assert_eq!(recipe["result"]["id"], DICTIONARY);
    }

    #[test]
    fn tab_icon_keeps_its_inventory_item_identity() {
        let icon = tab_icon();
        assert_eq!(icon.id, "alexsmobs:tab_icon");
        assert_eq!(icon.display_name, "Alex's Mobs");
    }
}
