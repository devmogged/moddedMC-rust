use std::sync::OnceLock;

static REQUIRE_ARROWS: OnceLock<bool> = OnceLock::new();

// RecruitsServerConfig.java:300-311 defaults to unlimited ammunition.
fn parse(text: &str) -> Option<bool> {
    let value: serde_json::Value = serde_json::from_str(text).ok()?;
    match value.as_object()?.get("RangedRecruitsNeedArrowsToShoot") {
        Some(value) => value.as_bool(),
        None => Some(false),
    }
}

pub(crate) fn load() {
    let path = moddedmc_api::data_dir().join("server.json");
    let value = match std::fs::read_to_string(path) {
        Ok(text) => parse(&text).unwrap_or_else(|| {
            moddedmc_api::warn("Recruits: invalid server.json; using unlimited arrows");
            false
        }),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => false,
        Err(error) => {
            moddedmc_api::warn(&format!("Recruits: cannot read server.json: {error}"));
            false
        }
    };
    let _ = REQUIRE_ARROWS.set(value);
}

pub(crate) fn require_arrows() -> bool {
    REQUIRE_ARROWS.get().copied().unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unlimited_by_default_and_opt_in_is_boolean() {
        assert_eq!(parse("{}"), Some(false));
        assert_eq!(
            parse(r#"{"RangedRecruitsNeedArrowsToShoot":true}"#),
            Some(true)
        );
        assert_eq!(parse(r#"{"RangedRecruitsNeedArrowsToShoot":"true"}"#), None);
    }
}
