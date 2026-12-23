//! Sophisticated Core 26.3-1.5.40.2492's shared item-enabled recipe condition.
use moddedmc_api::{RegistrationError, Registry, crafting, lifecycle, resources};
use std::{
    collections::BTreeSet,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

const CONFIG: &str = "sophisticatedcore-local.toml";
const MAX_CONFIG_BYTES: u64 = moddedmc_api::abi::MAX_PACK_RECIPE_RELOAD_BYTES as u64;

fn disabled(config: &str) -> Result<BTreeSet<String>, toml::de::Error> {
    let values = toml::from_str::<toml::Table>(config)?;
    let mut disabled = BTreeSet::new();
    for item in values
        .get("enabledItems")
        .and_then(toml::Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|item| item.as_str()?.split_once('|'))
    {
        let (id, state) = item;
        if !id.contains(':') || !super::tag_id(id) {
            continue;
        }
        match state {
            "false" => {
                disabled.insert(id.to_owned());
            }
            "true" => {
                disabled.remove(id);
            }
            _ => {}
        }
    }
    Ok(disabled)
}

fn read_source(path: &Path) -> io::Result<Vec<u8>> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error),
    };
    let mut source = Vec::new();
    if file.take(MAX_CONFIG_BYTES + 1).read_to_end(&mut source)? as u64 > MAX_CONFIG_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "config too large",
        ));
    }
    Ok(source)
}

fn parse_source(bytes: &[u8]) -> io::Result<BTreeSet<String>> {
    let text = std::str::from_utf8(bytes)
        .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
    disabled(text).map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error.message()))
}

fn note_error(error: &io::Error) {
    moddedmc_api::warn(&format!("Ignoring malformed {CONFIG}: {error}"));
}

/// One actual packed recipe namespace. The condition operand may still use
/// the release item namespace when the native recipe keeps an older alias.
pub struct GateSet<'a> {
    namespace: &'a str,
    entries: &'a [(&'a str, &'a [&'a str])],
}

impl<'a> GateSet<'a> {
    pub const fn new(namespace: &'a str, entries: &'a [(&'a str, &'a [&'a str])]) -> Self {
        Self { namespace, entries }
    }
}

/// Exact released condition operands and the actual packaged recipe names they gate.
pub trait ReleasedRecipeGates {
    const SETS: &'static [GateSet<'static>];
}

struct Filter<T>(std::marker::PhantomData<T>);

impl<T: ReleasedRecipeGates> resources::PackRecipeFilter for Filter<T> {
    const SOURCE: &'static str = "sophisticatedcore:item_enabled";

    fn snapshot() -> Option<Vec<u8>> {
        let dir = moddedmc_api::data_dir().parent()?;
        read_source(&dir.join(CONFIG)).inspect_err(note_error).ok()
    }

    fn excluded(source: &[u8]) -> Option<Vec<String>> {
        let blocked = parse_source(source).inspect_err(note_error).ok()?;
        Some(affected::<T>(|id| blocked.contains(id)))
    }
}

fn affected<T: ReleasedRecipeGates>(included: impl Fn(&str) -> bool) -> Vec<String> {
    let mut result = BTreeSet::new();
    for set in T::SETS {
        for &(item, recipes) in set.entries {
            if included(item) {
                result.extend(
                    recipes
                        .iter()
                        .map(|name| format!("{}:{name}", set.namespace)),
                );
            }
        }
    }
    result.into_iter().collect()
}

/// Record original default-enabled operands once the native recipe catalog is live.
fn record_startup_defaults<T: ReleasedRecipeGates>() {
    let Some(dir) = moddedmc_api::data_dir().parent() else {
        return;
    };
    let Some(catalogue) = crafting::require()
        .ok()
        .and_then(|api| api.recipe_catalog())
    else {
        return;
    };
    let available: BTreeSet<_> = catalogue.into_iter().map(|recipe| recipe.id).collect();
    let queried = T::SETS
        .iter()
        .flat_map(|set| {
            set.entries.iter().filter_map(|&(item, names)| {
                names
                    .iter()
                    .any(|name| available.contains(&format!("{}:{name}", set.namespace)))
                    .then_some(item)
            })
        })
        .collect::<BTreeSet<_>>();
    if !queried.is_empty() {
        let _ = save_startup_defaults(&dir.join(CONFIG), queried).inspect_err(|error| {
            moddedmc_api::warn(&format!("Could not record Core defaults: {error}"))
        });
    }
}

#[derive(serde::Deserialize)]
struct CoreDocument {
    #[serde(rename = "enabledItems")]
    enabled: Option<toml::Spanned<Vec<toml::Spanned<String>>>>,
}

fn startup_defaults(
    text: &str,
    queried: BTreeSet<&str>,
) -> Result<Option<String>, toml::de::Error> {
    let doc: CoreDocument = toml::from_str(text)?;
    let explicit: BTreeSet<_> = doc
        .enabled
        .iter()
        .flat_map(|list| list.get_ref())
        .filter_map(|entry| entry.get_ref().split_once('|').map(|(id, _)| id))
        .collect();
    let new = queried
        .difference(&explicit)
        .filter(|id| id.contains(':') && super::tag_id(id))
        .map(|id| format!("  \"{id}|true\","))
        .collect::<Vec<_>>();
    if new.is_empty() {
        return Ok(None);
    }
    let rows = new.join("\n");
    let Some(list) = doc.enabled else {
        let (prefix, body) = text
            .strip_prefix('\u{feff}')
            .map_or(("", text), |body| ("\u{feff}", body));
        return Ok(Some(format!("{prefix}enabledItems = [\n{rows}\n]\n{body}")));
    };
    let Some(close) = list
        .span()
        .end
        .checked_sub(1)
        .filter(|&offset| text.as_bytes().get(offset) == Some(&b']'))
    else {
        return Ok(None);
    };
    if let Some(last) = list.get_ref().last() {
        let at = last.span().end;
        let Some(tail) = text.get(at..close) else {
            return Ok(None);
        };
        if !tail.lines().any(|line| {
            line.split('#')
                .next()
                .is_some_and(|code| code.contains(','))
        }) {
            return Ok(Some(format!(
                "{},{}\n{rows}\n{}",
                &text[..at],
                tail,
                &text[close..]
            )));
        }
    }
    Ok(Some(format!(
        "{}\n{rows}\n{}",
        &text[..close],
        &text[close..]
    )))
}

fn save_startup_defaults(path: &Path, queried: BTreeSet<&str>) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.file_type().is_file() => return Ok(()),
        Ok(_) => (),
        Err(error) if error.kind() == io::ErrorKind::NotFound => (),
        Err(error) => return Err(error),
    }
    let original = read_source(path)?;
    let original_text = std::str::from_utf8(&original).map_err(io::Error::other)?;
    let Some(updated) = startup_defaults(original_text, queried).map_err(io::Error::other)? else {
        return Ok(());
    };
    if updated.len() as u64 > MAX_CONFIG_BYTES {
        return Ok(());
    }
    // Two packages share this path. Host runs their started callbacks serially,
    // and the same-generation recipe filter remains strictly read-only.
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let temp = path.with_file_name(format!(".{CONFIG}-{}-{nonce}.tmp", std::process::id()));
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&temp)?;
    let saved = file
        .write_all(updated.as_bytes())
        .and_then(|()| file.sync_all());
    drop(file);
    let saved = saved.and_then(|()| {
        // Do not replace a configuration which the owner edited after we read it.
        if read_source(path)? == original {
            fs::rename(&temp, path)?;
        }
        Ok(())
    });
    let _ = fs::remove_file(temp);
    saved
}

/// Opt into same-generation refresh while keeping the shipped startup behavior on older hosts.
pub fn register_reloadable<T: ReleasedRecipeGates>(
    registry: &mut Registry<'_>,
) -> Result<(), RegistrationError> {
    if let Ok(started) = lifecycle::require().and_then(lifecycle::Lifecycle::require_started) {
        started.on_started(registry, record_startup_defaults::<T>)?;
    }
    let Ok(reload) = resources::require_pack_recipe_reload() else {
        return register_sets(registry, T::SETS);
    };
    reload.register::<Filter<T>>(registry, &affected::<T>(|_| true))
}

/// Exclude only recipes whose original condition names a disabled item. A
/// different recipe may still use that item as an ingredient, and previously
/// paid items, loot, tags, and registries are left alone.
pub fn register(
    registry: &mut Registry<'_>,
    namespace: &str,
    gates: &[(&str, &[&str])],
) -> Result<(), RegistrationError> {
    register_sets(registry, &[GateSet::new(namespace, gates)])
}

pub fn register_sets(
    registry: &mut Registry<'_>,
    sets: &[GateSet<'_>],
) -> Result<(), RegistrationError> {
    let dir = moddedmc_api::data_dir()
        .parent()
        .ok_or(RegistrationError::InvalidDefinition)?;
    let Ok(disabled) = read_source(&dir.join(CONFIG))
        .and_then(|source| parse_source(&source))
        .inspect_err(note_error)
    else {
        return Ok(());
    };
    if disabled.is_empty() {
        return Ok(());
    }
    let resources = resources::require().map_err(|_| RegistrationError::InvalidDefinition)?;
    for set in sets {
        for &(item, names) in set.entries {
            if disabled.contains(item) {
                for &name in names {
                    resources.disable_pack_resource(
                        registry,
                        &format!("{}:recipe/{name}.json", set.namespace),
                    )?;
                }
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use moddedmc_api::resources::PackRecipeFilter as _;

    struct Fixture;

    impl ReleasedRecipeGates for Fixture {
        const SETS: &'static [GateSet<'static>] = &[
            GateSet::new(
                "storage",
                &[("test:filter", &["filter", "converted/filter"])],
            ),
            GateSet::new("backpacks", &[("test:pack", &["pack"])]),
        ];
    }

    #[test]
    fn startup_appends_only_unconfigured_queried_operands_without_rewriting_the_file() {
        let before = "# author comment\nenabledItems = [\"test:off|false\" # retain\n]\n[other]\nchoice = 7\n";
        let after = startup_defaults(before, BTreeSet::from(["test:off", "test:available"]))
            .ok()
            .flatten();
        assert!(after.as_ref().is_some_and(|text| {
            text.starts_with("# author comment\n")
                && text.contains("\"test:off|false\", # retain")
                && text.ends_with("[other]\nchoice = 7\n")
                && disabled(text)
                    .is_ok_and(|blocked| blocked == BTreeSet::from(["test:off".into()]))
                && startup_defaults(text, BTreeSet::from(["test:off", "test:available"]))
                    .is_ok_and(|update| update.is_none())
        }));
    }

    #[test]
    fn startup_places_a_missing_list_at_top_level_and_does_not_repair_invalid_lists() {
        let queried = BTreeSet::from(["test:only"]);
        let after = startup_defaults("[table]\nvalue = true\n", queried.clone())
            .ok()
            .flatten();
        assert!(
            after.is_some_and(|text| text.starts_with("enabledItems = [\n  \"test:only|true\""))
        );
        assert!(startup_defaults("enabledItems = 42", queried).is_err());
    }

    #[test]
    fn new_configuration_snapshot_excludes_only_its_exact_declared_outputs() {
        assert_eq!(
            Filter::<Fixture>::excluded(br#"enabledItems = ["test:filter|false"]"#),
            Some(vec![
                "storage:converted/filter".into(),
                "storage:filter".into()
            ])
        );
        assert_eq!(
            Filter::<Fixture>::excluded(
                br#"enabledItems = ["test:filter|true", "test:pack|false"]"#
            ),
            Some(vec!["backpacks:pack".into()])
        );
        assert_eq!(Filter::<Fixture>::excluded(&[]), Some(Vec::new()));
    }

    #[test]
    fn shared_core_option_is_per_item_last_wins_and_defaults_enabled() {
        assert!(disabled("").unwrap().is_empty());
        let configured = disabled(
            r#"enabledItems = [
                "sophisticatedstorage:filter_upgrade|false",
                "sophisticatedbackpacks:filter_upgrade|false",
                "sophisticatedstorage:filter_upgrade|true",
                "sophisticatedstorage:bad|maybe",
                "bad|false",
                "sophisticatedstorage:bad|false|true",
                12,
            ]"#,
        )
        .unwrap();
        assert_eq!(
            configured,
            BTreeSet::from(["sophisticatedbackpacks:filter_upgrade".to_owned()])
        );
    }
}
