//! Refined Storage's GridQueryParser. Adjacent expressions form an implicit
//! AND list, outside the explicit operator precedence of && and ||.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Field {
    Name,
    Mod,
    Tag,
    Tooltip,
}

pub(super) enum Query {
    All(Vec<Self>),
    Any(Vec<Self>),
    Not(Box<Self>),
    Text(Field, String),
    Count(std::cmp::Ordering, bool, u64),
}

impl Query {
    pub fn parse(input: &str) -> Option<Self> {
        if input.encode_utf16().count() > 256 {
            return None;
        }
        let mut parser = Parser(input.trim());
        let query = parser.list()?;
        parser.0.is_empty().then_some(query)
    }

    pub fn matches(&self, total: u64, text: &mut impl FnMut(Field, &str) -> bool) -> bool {
        match self {
            Self::All(parts) => parts.iter().all(|part| part.matches(total, text)),
            Self::Any(parts) => parts.iter().any(|part| part.matches(total, text)),
            Self::Not(part) => !part.matches(total, text),
            Self::Text(field, query) => text(*field, query),
            Self::Count(order, inclusive, count) => {
                total.cmp(count) == *order || (*inclusive && total == *count)
            }
        }
    }
}

struct Parser<'a>(&'a str);

impl<'a> Parser<'a> {
    fn take(&mut self, prefix: &str) -> bool {
        if let Some(rest) = self.0.strip_prefix(prefix) {
            self.0 = rest.trim_start();
            true
        } else {
            false
        }
    }

    fn list(&mut self) -> Option<Query> {
        let mut conditions = Vec::new();
        while !self.0.is_empty() && !self.0.starts_with(')') {
            let mut alternatives = vec![self.and()?];
            while self.take("||") {
                alternatives.push(self.and()?);
            }
            conditions.push(Query::Any(alternatives));
        }
        Some(Query::All(conditions))
    }

    fn and(&mut self) -> Option<Query> {
        let mut parts = vec![self.atom()?];
        while self.take("&&") {
            parts.push(self.atom()?);
        }
        Some(Query::All(parts))
    }

    fn atom(&mut self) -> Option<Query> {
        use std::cmp::Ordering;
        if self.take("!") {
            return Some(Query::Not(Box::new(self.atom()?)));
        }
        if self.take("(") {
            if self.0.starts_with(')') {
                return None;
            }
            let group = self.list()?;
            return self.take(")").then_some(group);
        }
        for (operator, order) in [
            (">=", Ordering::Greater),
            ("<=", Ordering::Less),
            (">", Ordering::Greater),
            ("<", Ordering::Less),
            ("=", Ordering::Equal),
        ] {
            if self.take(operator) {
                let (value, integer) = self.literal()?;
                let count = integer.then(|| value.parse::<i64>().ok())??;
                return Some(Query::Count(
                    order,
                    operator.len() == 2,
                    u64::try_from(count).ok()?,
                ));
            }
        }
        let field = if self.take("@") {
            Field::Mod
        } else if self.take("#") {
            Field::Tag
        } else if self.take("$") {
            Field::Tooltip
        } else {
            Field::Name
        };
        Some(Query::Text(field, self.literal()?.0.trim().to_lowercase()))
    }

    fn literal(&mut self) -> Option<(&'a str, bool)> {
        if let Some(quoted) = self.0.strip_prefix('"') {
            let (text, rest) = quoted.split_once('"')?;
            self.0 = rest.trim_start();
            return Some((text, false));
        }
        let input = self.0;
        let mut rest = input.trim_start_matches(|c: char| c.is_ascii_digit());
        let number = rest.len() < input.len();
        if number && let Some(fraction) = rest.strip_prefix('.') {
            rest = fraction.trim_start_matches(|c: char| c.is_ascii_digit());
            if rest.len() == fraction.len() {
                return None;
            }
        }
        rest = rest.trim_start_matches(|c: char| c.is_alphanumeric() || matches!(c, '_' | '/'));
        let text = &input[..input.len() - rest.len()];
        self.0 = rest.trim_start();
        (!text.is_empty()).then_some((text, number && text.bytes().all(|b| b.is_ascii_digit())))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn found(input: &str) -> bool {
        Query::parse(input).is_some_and(|query| {
            query.matches(12, &mut |field, word| match field {
                Field::Name => "oak log".contains(word),
                Field::Mod => "minecraft".contains(word),
                Field::Tooltip => "family stash".contains(word),
                Field::Tag => "logs".contains(word),
            })
        })
    }

    #[test]
    fn grid_operator_precedence_and_attribute_literals() {
        assert!(found(
            r#""Oak Log" @MINECRAFT #"logs" $stash !(birch || <12)"#
        ));
        assert!(found("oak || birch && >64"));
        assert!(!found("oak || birch >64"));
        assert!(found(">=12 && <=12 =12"));
        assert!(!found(">12 || <12"));
        assert!(found("  "));
    }

    #[test]
    fn partial_edits_and_invalid_count_literals_are_rejected() {
        for invalid in [
            "!",
            "()",
            "(oak",
            "oak)",
            "@(oak)",
            "oak &&",
            "=\"12\"",
            ">12.0",
            ">12a",
            ">9223372036854775808",
            "oak:",
            "\"oak",
            "oak | log",
        ] {
            assert!(Query::parse(invalid).is_none(), "{invalid}");
        }
    }
}
