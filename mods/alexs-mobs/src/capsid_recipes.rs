//! Reviewed single-slot declarative Capsid recipes from the pinned Forge release.
use moddedmc_api::{resources, tags};
use serde::{Deserialize, Serialize};
use std::sync::{Arc, Mutex, PoisonError};

const DIRECTORY: &str = "capsid_recipes";
const MAX_FILES: usize = 4096;
const MAX_FILE_BYTES: usize = 16 * 1024;

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Recipe {
    input: String,
    tag: bool,
    pub(super) result: String,
    pub(super) count: i32,
    pub(super) duration: u16,
}

/// None is a selected no-match, distinct from an older cell without a selection yet.
#[derive(Clone, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
pub(super) struct Binding {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) recipe: Option<Recipe>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Item {
    item: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Tag {
    tag: String,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Input {
    Item(Item),
    Tag(Tag),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Output {
    item: String,
    #[serde(default = "one")]
    count: i32,
}

const fn one() -> i32 {
    1
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Document {
    ingredients: Vec<Input>,
    result: Output,
    time: u16,
}

fn identifier(id: &str) -> Option<String> {
    let (namespace, path) = id.split_once(':').unwrap_or(("minecraft", id));
    let plain = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b);
    (!matches!(namespace, "" | "." | "..")
        && namespace.bytes().all(plain)
        && !path.is_empty()
        && path
            .split('/')
            .all(|part| !matches!(part, "" | "." | "..") && part.bytes().all(plain)))
    .then(|| format!("{namespace}:{path}"))
}

impl Recipe {
    fn parse(bytes: &[u8]) -> Option<Self> {
        if bytes.len() > MAX_FILE_BYTES {
            return None;
        }
        let raw: Document = serde_json::from_slice(bytes).ok()?;
        let [ingredient]: [Input; 1] = raw.ingredients.try_into().ok()?;
        let (input, tag) = match ingredient {
            Input::Item(item) => (identifier(&item.item)?, false),
            Input::Tag(tag) => (identifier(&tag.tag)?, true),
        };
        let result = identifier(&raw.result.item)?;
        // The reviewed release shape pays one result. Multi-unit recipes may amplify
        // on automatic re-entry and stay review-only. The counter needs duration + 1.
        (raw.result.count == 1
            && (1..i16::MAX as u16).contains(&raw.time)
            && result != "minecraft:air")
            .then_some(Self {
                input,
                tag,
                result,
                count: raw.result.count,
                duration: raw.time,
            })
    }

    fn matches_with(&self, item: &str, in_tag: impl Fn(&str, &str) -> bool) -> bool {
        if self.tag {
            in_tag(&self.input, item)
        } else {
            self.input == item
        }
    }

    pub(super) fn still_matches(&self, item: &str) -> bool {
        self.matches_with(item, in_tag)
    }
}

fn in_tag(tag: &str, item: &str) -> bool {
    tags::require().is_ok_and(|t| t.contains("item", tag, item))
}

#[derive(Default)]
struct Book(Vec<Recipe>);

impl Book {
    fn select(&self, item: &str, in_tag: impl Fn(&str, &str) -> bool) -> Binding {
        let mut candidates = self.0.iter().filter(|row| row.matches_with(item, &in_tag));
        let first = candidates.next();
        // Resource replacement by the same path is normal. Distinct intersecting
        // pathways are not reviewed; don't pretend to know Java map iteration order.
        Binding {
            recipe: if candidates.next().is_none() {
                first.cloned()
            } else {
                None
            },
        }
    }
}

static BOOK: Mutex<Option<(u64, Arc<Book>)>> = Mutex::new(None);

fn current() -> Option<Arc<Book>> {
    let resources = resources::require().ok()?;
    let generation = resources.generation();
    if generation == 0 {
        return None;
    }
    let mut cache = BOOK.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some((old, book)) = &*cache
        && *old == generation
    {
        return Some(Arc::clone(book));
    }

    let entries = resources.list(DIRECTORY)?;
    if entries.len() > MAX_FILES {
        return None;
    }
    let records = entries
        .iter()
        .filter(|path| path.ends_with(".json"))
        .filter_map(|path| Recipe::parse(&resources.read(path)?))
        .collect();
    if generation != resources.generation() {
        return None;
    }
    let book = Arc::new(Book(records));
    *cache = Some((generation, Arc::clone(&book)));
    Some(book)
}

pub(super) fn bind(item: &str) -> Option<Binding> {
    Some(current()?.select(item, in_tag))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn doc(input: serde_json::Value, result: &str, count: i32, time: u32) -> Vec<u8> {
        serde_json::to_vec(
            &json!({"ingredients": [input], "result":{"item":result,"count": count}, "time":time}),
        )
        .unwrap()
    }

    fn row(item: &str, result: &str, count: i32, time: u32) -> Recipe {
        Recipe::parse(&doc(json!({"item":item}), result, count, time)).unwrap()
    }

    #[test]
    fn selected_slot_keeps_old_recipe_and_new_insert_sees_reloaded_declaration() {
        let stock = Book(vec![row("cod", "alexsmobs:cosmic_cod", 1, 120)]);
        let new = Book(vec![row("minecraft:cod", "minecraft:salmon", 1, 40)]);
        let none = |_: &str, _: &str| false;
        let selected = stock.select("minecraft:cod", none);
        let bytes = fastnbt::to_bytes(&selected).unwrap();
        let retained: Binding = fastnbt::from_bytes(&bytes).unwrap();
        assert_eq!(retained, selected);
        let initial = retained.recipe.unwrap();
        assert_eq!(
            (&*initial.result, initial.count, initial.duration),
            ("alexsmobs:cosmic_cod", 1, 120)
        );
        let replaced = new.select("minecraft:cod", none).recipe.unwrap();
        assert_eq!(
            (&*replaced.result, replaced.count, replaced.duration),
            ("minecraft:salmon", 1, 40)
        );
        assert_eq!(stock.select("minecraft:cod", none).recipe.unwrap(), initial);
    }

    #[test]
    fn tag_matches_only_members_and_distinct_ambiguous_rows_are_not_selected() {
        let disc = Recipe::parse(&doc(
            json!({"tag":"minecraft:music_discs"}),
            "alexsmobs:music_disc_daze",
            1,
            120,
        ))
        .unwrap();
        let tagged = |tag: &str, item: &str| {
            tag == "minecraft:music_discs" && item == "minecraft:music_disc_13"
        };
        let book = Book(vec![disc.clone()]);
        assert_eq!(
            book.select("minecraft:music_disc_13", tagged).recipe,
            Some(disc.clone())
        );
        let no_match = book.select("minecraft:stone", tagged);
        assert_eq!(
            fastnbt::from_bytes::<Binding>(&fastnbt::to_bytes(&no_match).unwrap()).unwrap(),
            no_match
        );
        assert!(no_match.recipe.is_none());
        let book = Book(vec![disc, row("music_disc_13", "minecraft:stone", 1, 60)]);
        assert!(
            book.select("minecraft:music_disc_13", tagged)
                .recipe
                .is_none()
        );
    }

    #[test]
    fn refuses_unreviewed_shapes_and_unsafe_bounds() {
        for raw in [
            doc(json!({"item":"../outside"}), "minecraft:salmon", 1, 40),
            doc(json!({"item":"cod","tag":"family"}), "minecraft:salmon", 1, 40),
            doc(json!({"item":"cod","tag":null}), "minecraft:salmon", 1, 40),
            doc(json!({"item":"cod"}), "minecraft:salmon", 2, 40),
            doc(json!({"item":"cod"}), "minecraft:air", 1, 40),
            doc(json!({"item":"cod"}), "minecraft:salmon", 1, 32767),
            doc(json!({"item":"cod"}), "minecraft:salmon", 1, 0),
            br#"{"ingredients":[{"item":"cod"},{"item":"cod"}],"result":{"item":"salmon"},"time":30}"#.to_vec(),
            br#"{"ingredients":[{"item":"cod"}],"result":{"item":"salmon","nbt":"{}"},"time":30}"#.to_vec(),
            br#"{"ingredients":[{"item":"cod"}],"result":{"item":"salmon"},"time":30,"time":90}"#.to_vec(),
        ] {
            assert!(Recipe::parse(&raw).is_none(), "{raw:?}");
        }
        let raw = br#"{"ingredients":[{"item":"cod"}],"result":{"item":"salmon"},"time":30}"#;
        assert_eq!(Recipe::parse(raw).unwrap().count, 1);
    }
}
