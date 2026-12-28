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

// OpenJDK jdk-21+35 Character.isDigit(char) / UnicodeData.txt
// ea963a7162ce6e913a9f5a98e940b52181ac68dd (Unicode 15.0): precisely the
// 37 complete BMP decimal-digit ranges. Java's char lexer does not admit
// supplementary digits; other numeric symbols are not decimal digits.
const JAVA_BMP_DECIMAL_ZEROES: [u32; 37] = [
    0x0030, 0x0660, 0x06f0, 0x07c0, 0x0966, 0x09e6, 0x0a66, 0x0ae6, 0x0b66, 0x0be6, 0x0c66, 0x0ce6,
    0x0d66, 0x0de6, 0x0e50, 0x0ed0, 0x0f20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80,
    0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620, 0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0,
    0xff10,
];

fn java_decimal_digit(character: char) -> Option<u32> {
    if character.is_ascii_digit() {
        return character.to_digit(10);
    }
    let code = u32::from(character);
    JAVA_BMP_DECIMAL_ZEROES
        .iter()
        .find_map(|&zero| code.checked_sub(zero).filter(|&digit| digit < 10))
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
                return Some(Query::Count(order, operator.len() == 2, self.count()?));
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

    // Count operators require a whole unquoted integer token, just as the
    // released lexer + Long.parseLong do. Leave ordinary text lexing alone.
    fn count(&mut self) -> Option<u64> {
        let input = self.0;
        let rest = input.trim_start_matches(|c| java_decimal_digit(c).is_some());
        let length = input.len() - rest.len();
        if length == 0
            || rest.starts_with('.')
            || rest
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || matches!(c, '_' | '/'))
        {
            return None;
        }
        let count = input[..length].chars().try_fold(0_i64, |count, digit| {
            count
                .checked_mul(10)?
                .checked_add(i64::from(java_decimal_digit(digit)?))
        })?;
        self.0 = rest.trim_start();
        u64::try_from(count).ok()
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
    fn count_operators_accept_each_java_bmp_decimal_alphabet() {
        for zero in JAVA_BMP_DECIMAL_ZEROES {
            let one = char::from_u32(zero + 1).unwrap();
            let two = char::from_u32(zero + 2).unwrap();
            assert!(found(&format!("={one}{two}")));
            assert!(found(&format!(">={one}{two} && <=12")));
            assert!(!found(&format!(">{one}{two}")));
            for digit in 0..10 {
                let character = char::from_u32(zero + digit).unwrap();
                assert_eq!(java_decimal_digit(character), Some(digit));
            }
        }
        assert!(found(">=١2 && <=１２ =१२"));
        assert!(found("=000١٢"));
        let max = Query::parse("=٩٢٢٣٣٧٢٠٣٦٨٥٤٧٧٥٨٠٧").unwrap();
        assert!(max.matches(i64::MAX as u64, &mut |_, _| false));
        assert!(!max.matches(i64::MAX as u64 + 1, &mut |_, _| false));
    }

    #[test]
    fn localized_count_rejects_noninteger_out_of_range_or_non_bmp_input() {
        for invalid in [
            ">=١٢.٠",
            ">=１２a",
            ">=١2_",
            ">=१२/3",
            ">=+١٢",
            ">=-١٢",
            "=\"١٢\"",
            ">=𝟙𝟚",
            ">=Ⅻ",
            ">=²",
            ">=⑫",
            ">=½",
            "=٩٢٢٣٣٧٢٠٣٦٨٥٤٧٧٥٨٠٨",
        ] {
            assert!(Query::parse(invalid).is_none(), "{invalid}");
        }
        // Ordinary text still sees the authored localized literal, not a
        // converted integer or a normalized ASCII search term.
        for text in ["١٢", "\"١٢\""] {
            let query = Query::parse(text).unwrap();
            assert!(query.matches(0, &mut |field, value| {
                field == Field::Name && value == "١٢"
            }));
        }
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
