//! Typed reads for release-derived startup options. Callers own the file, warning,
//! reload and per-port policies; this crate never touches disk or the host ABI.
use toml::{Table, Value};

#[derive(Clone, Copy)]
pub struct StartupScalar<T> {
    pub section: &'static [&'static str],
    pub key: &'static str,
    pub default: T,
    pub bounds: Option<(T, T)>,
}

impl<T> StartupScalar<T> {
    /// A missing table means the setting is absent; a non-table is malformed.
    pub fn table<'a>(&self, root: &'a Table) -> Result<Option<&'a Table>, &'static str> {
        let mut table = root;
        for &part in self.section {
            let Some(next) = table.get(part) else {
                return Ok(None);
            };
            table = next.as_table().ok_or(part)?;
        }
        Ok(Some(table))
    }
}

pub trait TomlScalar: Copy + PartialOrd {
    fn decode(value: &Value) -> Option<Self>;
}

impl TomlScalar for bool {
    fn decode(value: &Value) -> Option<Self> {
        value.as_bool()
    }
}
impl TomlScalar for i32 {
    fn decode(value: &Value) -> Option<Self> {
        i32::try_from(value.as_integer()?).ok()
    }
}
impl TomlScalar for i64 {
    fn decode(value: &Value) -> Option<Self> {
        value.as_integer()
    }
}
impl TomlScalar for f64 {
    fn decode(value: &Value) -> Option<Self> {
        value
            .as_float()
            .or_else(|| value.as_integer().map(|n| n as f64))
            .filter(|v| v.is_finite())
    }
}

impl<T: TomlScalar> StartupScalar<T> {
    /// Reuse the same release bounds for formats parsed by the caller.
    pub fn accepts(self, value: T) -> bool {
        self.bounds
            .is_none_or(|(min, max)| (min..=max).contains(&value))
    }

    fn stored(&self, root: &Table) -> Result<Option<T>, &'static str> {
        let Some(value) = self.table(root)?.and_then(|t| t.get(self.key)) else {
            return Ok(None);
        };
        T::decode(value).map(Some).ok_or(self.key)
    }

    /// Absent options use the release default. Mistyped or out-of-bounds
    /// overrides remain distinguishable so ports can emit their original warnings.
    pub fn read(self, root: &Table) -> Result<T, &'static str> {
        let Some(value) = self.stored(root)? else {
            return Ok(self.default);
        };
        if !self.accepts(value) {
            return Err(self.key);
        }
        Ok(value)
    }

    pub fn or_default(self, root: &Table) -> T {
        self.read(root).unwrap_or(self.default)
    }
}

impl StartupScalar<f64> {
    /// For native consumers that clamp a finite value rather than refusing an override.
    pub fn clamped(self, root: &Table) -> f64 {
        let value = self.stored(root).ok().flatten().unwrap_or(self.default);
        self.bounds
            .map_or(value, |(min, max)| value.clamp(min, max))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const ROLL: StartupScalar<f64> = StartupScalar {
        section: &["game", "loot"],
        key: "chance",
        default: 0.25,
        bounds: Some((0., 1.)),
    };
    const COUNT: StartupScalar<i32> = StartupScalar {
        section: &["game", "loot"],
        key: "count",
        default: 2,
        bounds: Some((0, 9)),
    };
    fn input(text: &str) -> Table {
        toml::from_str(text).unwrap()
    }
    #[test]
    fn nested_settings_distinguish_missing_invalid_and_out_of_range() {
        assert_eq!(ROLL.read(&input("game.other.chance = 1")), Ok(0.25));
        assert_eq!(ROLL.read(&input("game.loot = true")), Err("loot"));
        assert_eq!(ROLL.read(&input("game.loot.chance = 1")), Ok(1.0));
        for bad in ["true", "nan", "inf", "-inf", "1.5"] {
            assert_eq!(
                ROLL.read(&input(&format!("game.loot.chance = {bad}"))),
                Err("chance")
            );
        }
        assert_eq!(
            COUNT.read(&input("game.loot.count = 2147483648")),
            Err("count")
        );
        assert_eq!(COUNT.read(&input("game.loot.count = 2.0")), Err("count"));
        assert_eq!(COUNT.read(&input("game.loot.count = 9")), Ok(9));
    }
    #[test]
    fn only_explicit_clamp_changes_a_finite_out_of_range_roll() {
        let high = input("game.loot.chance = 2");
        assert_eq!(ROLL.or_default(&high), 0.25);
        assert_eq!(ROLL.clamped(&high), 1.);
        assert_eq!(ROLL.clamped(&input("game.loot.chance = -3")), 0.);
        assert_eq!(ROLL.clamped(&input("game.loot.chance = nan")), 0.25);
    }
}
