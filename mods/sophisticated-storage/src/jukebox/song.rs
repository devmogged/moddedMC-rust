//! Resolve effective jukebox_playable components and the highest-priority
//! merged data pack song. The stock registry is not part of every pack.
use crate::{API, filters, inventory::Compound};
use fastnbt::Value;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Song {
    pub sound: String,
    pub ticks: u32,
}

fn resource(id: &str) -> Option<(&str, &str)> {
    let (namespace, path) = id.split_once(':')?;
    if namespace.is_empty()
        || matches!(namespace, "." | "..")
        || path.split('/').any(|p| matches!(p, "" | "." | ".."))
        || !namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        || !path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
    {
        return None;
    }
    Some((namespace, path))
}

fn timed(sound: &str, seconds: f64) -> Option<Song> {
    resource(sound)?;
    let ticks = (seconds * 20.0).ceil();
    if !ticks.is_finite() || ticks <= 0.0 || ticks > f64::from(i32::MAX) {
        return None;
    }
    Some(Song {
        sound: sound.to_owned(),
        ticks: ticks as u32,
    })
}

fn definition(bytes: &[u8]) -> Option<Song> {
    let value: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    let event = value.get("sound_event")?;
    let sound = event.as_str().or_else(|| event.get("sound_id")?.as_str())?;
    timed(sound, value.get("length_in_seconds")?.as_f64()?)
}

fn inline_song(fields: &Compound) -> Option<Song> {
    let sound = match fields.get("sound_event")? {
        Value::String(id) => id,
        Value::Compound(event) => match event.get("sound_id")? {
            Value::String(id) => id,
            _ => return None,
        },
        _ => return None,
    };
    let seconds = match fields.get("length_in_seconds")? {
        Value::Float(value) => f64::from(*value),
        Value::Double(value) => *value,
        Value::Int(value) => f64::from(*value),
        _ => return None,
    };
    timed(sound, seconds)
}

fn holder(value: &Value) -> Option<Song> {
    match value {
        Value::String(id) => named(id),
        Value::Compound(data) => match data.get("song") {
            Some(Value::String(id)) => named(id),
            Some(Value::Compound(inline)) => inline_song(inline),
            None => inline_song(data),
            _ => None,
        },
        _ => None,
    }
}

pub(super) fn song(fields: &Compound) -> Option<Song> {
    if !matches!(fields.get("count"), Some(Value::Int(1))) {
        return None;
    }
    let id = filters::item_id(fields)?;
    if let Some(patch) = fields.get("components") {
        let Value::Compound(patch) = patch else {
            return None;
        };
        if patch.contains_key("!minecraft:jukebox_playable") {
            return None;
        }
        if let Some(value) = patch.get("minecraft:jukebox_playable") {
            return holder(value);
        }
    }
    if let Some(name) = id.strip_prefix("minecraft:music_disc_") {
        return named(&format!("minecraft:{name}"));
    }
    // Do not infer custom records from their names or their vanilla carrier.
    let bytes = fastnbt::to_bytes(fields).ok()?;
    let data = API
        .get()?
        .stacks
        .component(&bytes, "minecraft:jukebox_playable")?;
    let component: Compound = fastnbt::from_bytes(&data).ok()?;
    holder(component.get("value")?)
}

fn named(id: &str) -> Option<Song> {
    let (namespace, name) = resource(id)?;
    if API.get().is_some()
        && let Some(bytes) = moddedmc_api::resources::require()
            .ok()?
            .read(&format!("{namespace}:jukebox_song/{name}.json"))
    {
        return definition(&bytes);
    }
    if namespace != "minecraft" {
        return None;
    }
    // Vanilla 26.3 registry fallback. The drop-in mod cannot link Pumpkin's
    // generated data, and transport never executes code from asset jars.
    let seconds = match name {
        "11" => 71,
        "13" | "5" => 178,
        "blocks" => 345,
        "bounce" => 234,
        "cat" | "chirp" => 185,
        "creator" => 176,
        "creator_music_box" => 73,
        "far" => 174,
        "lava_chicken" => 134,
        "mall" => 197,
        "mellohi" => 96,
        "otherside" => 195,
        "pigstep" => 149,
        "precipice" => 299,
        "relic" => 218,
        "stal" => 150,
        "strad" => 188,
        "tears" => 175,
        "wait" => 238,
        "ward" => 251,
        _ => return None,
    };
    Some(Song {
        sound: format!("minecraft:music_disc.{name}"),
        ticks: seconds * 20,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_resolve_only_valid_resource_paths_and_duration() {
        for bad in [
            "../mod:demo",
            "mod:a/../b",
            "demo://sound",
            "quark:",
            ":path",
            "UPPER:sound",
        ] {
            assert!(resource(bad).is_none());
        }
        for bad in [f64::NAN, f64::INFINITY, -1.0, 0.0, f64::MAX] {
            assert!(timed("example:ok", bad).is_none());
        }
        assert_eq!(
            definition(
                br#"{"sound_event":{"sound_id":"demo:audio/note"},"length_in_seconds":189.4}"#
            ),
            Some(Song {
                sound: "demo:audio/note".into(),
                ticks: 3788
            })
        );
        assert_eq!(
            definition(br#"{"sound_event":"demo:audio/note","length_in_seconds":0.01}"#)
                .unwrap()
                .ticks,
            1
        );
        assert!(definition(br#"{"sound_event":"../bad","length_in_seconds":180}"#).is_none());
    }
}
