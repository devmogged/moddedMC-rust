//! 1.22.9 ServerEvents.onWanderingTradeSetup gates three offers on spawn weights.
//! The host owns natural spawning. Trades are registered at startup, before a
//! world exists, and the SDK only exposes aggregate world weights. Read the
//! documented spawns.json overrides once, against the actual registration rows.
use moddedmc_api::mobs::Spawn;
use std::collections::BTreeMap;

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct Override {
    weight: Option<i32>,
    min_count: Option<i32>,
    max_count: Option<i32>,
    biomes: Option<String>,
}

#[derive(Default, serde::Deserialize)]
#[serde(transparent)]
pub(super) struct Weights(BTreeMap<String, Override>);

impl Weights {
    pub(super) fn load() -> Self {
        std::fs::read(moddedmc_api::data_dir().join("spawns.json"))
            .ok()
            .and_then(|data| serde_json::from_slice(&data).ok())
            .unwrap_or_default()
    }

    // Specific entries shadow the whole species. A multi-biome species still
    // qualifies if any one of its registered entries has positive weight.
    pub(super) fn enabled(&self, rows: impl Iterator<Item = Spawn<'static>>) -> bool {
        let mut rows = rows.enumerate().peekable();
        while let Some((index, row)) = rows.next() {
            let single = index == 0 && rows.peek().is_none();
            let rule = self.0.get(&format!("{}@{index}", row.kind)).or_else(|| {
                self.0
                    .get(row.kind)
                    .filter(|r| single || r.biomes.is_none())
            });
            let weight = rule
                .and_then(|rule| rule.effective_weight(&row))
                .unwrap_or(row.weight);
            if weight > 0 {
                return true;
            }
        }
        false
    }
}

impl Override {
    // Invalid groups or biome expressions make the host use the entire
    // default row, even when the entry also requests zero weight.
    fn effective_weight(&self, row: &Spawn<'_>) -> Option<i32> {
        let min = self.min_count.unwrap_or(row.min_count);
        let max = self.max_count.unwrap_or(row.max_count);
        let weight = self.weight.unwrap_or(row.weight);
        if min < 1 || max < min || max > 1024 || weight < 0 {
            return None;
        }
        if let Some(biomes) = &self.biomes {
            for term in biomes.split(['|', '&']) {
                let term = term.trim();
                let term = term.strip_prefix('!').unwrap_or(term);
                let term = term.strip_prefix('#').unwrap_or(term);
                if term.is_empty()
                    || !term.bytes().all(|b| {
                        b.is_ascii_lowercase() || b.is_ascii_digit() || b":_./-".contains(&b)
                    })
                {
                    return None;
                }
            }
        }
        Some(weight)
    }
}

#[cfg(test)]
mod tests {
    use super::Weights;
    use crate::{blobfish, pack2};

    fn weights(input: &str) -> Weights {
        serde_json::from_str(input).unwrap()
    }

    #[test]
    fn a_single_reenabled_pool_restores_the_egg_offer() {
        let enabled = |s| weights(s).enabled(pack2::crocodile_spawns());
        assert!(!enabled(r#"{"alexsmobs:crocodile":{"weight":0}}"#));
        assert!(enabled(
            r#"{"alexsmobs:crocodile":{"weight":0},"alexsmobs:crocodile@1":{"weight":1}}"#
        ));
        assert!(enabled(r#"{"alexsmobs:crocodile@0":{"weight":0}}"#));
        assert!(enabled(
            r#"{"alexsmobs:crocodile":{"weight":0,"biomes":"minecraft:river"}}"#
        ));
        assert!(!enabled(
            r#"{"alexsmobs:crocodile":{"weight":0},"alexsmobs:crocodile@99":{"weight":1}}"#
        ));
    }

    #[test]
    fn bucket_uses_the_same_override_fallback_as_natural_spawns() {
        let enabled = |s| weights(s).enabled([blobfish::SPAWN].into_iter());
        assert!(!enabled(
            r##"{"alexsmobs:blobfish":{"weight":0,"biomes":"#minecraft:is_ocean&!minecraft:ocean"}}"##
        ));
        assert!(enabled(
            r##"{"alexsmobs:blobfish":{"weight":0,"biomes":"#bad| "}}"##
        ));
        assert!(enabled(
            r#"{"alexsmobs:blobfish":{"weight":0,"min_count":3}}"#
        ));
        assert!(enabled(
            r#"{"alexsmobs:blobfish":{"weight":0,"max_count":1025}}"#
        ));
        assert!(enabled(
            r#"{"alexsmobs:blobfish":{"weight":0},"alexsmobs:blobfish@0":{"weight":-1}}"#
        ));
        assert!(
            serde_json::from_str::<Weights>(r#"{"alexsmobs:blobfish":{"weight":0,"extra":true}}"#)
                .is_err()
        );
    }
}
