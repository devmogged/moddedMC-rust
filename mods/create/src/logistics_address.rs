//! Catnip 1.0.82's package address glob language (as bundled in Create 6.0.10).
//!
//! Matching uses reachable character positions rather than regex backtracking.

#[derive(Debug)]
enum Token {
    Literal(char),
    Any,
    Star,
    Class {
        negated: bool,
        ranges: Vec<(char, char)>,
    },
    Group {
        alternatives: Vec<Vec<Token>>,
        negative: bool,
        look_behind: bool,
    },
}

fn parse_class(pattern: &[char], pos: &mut usize) -> Option<Token> {
    let negated = pattern.get(*pos) == Some(&'!');
    if negated {
        *pos += 1;
    }
    let mut ranges = Vec::new();
    while let Some(&c) = pattern.get(*pos) {
        if c == ']' {
            *pos += 1;
            return (!ranges.is_empty()).then_some(Token::Class { negated, ranges });
        }
        let read_char = |pos: &mut usize| -> Option<char> {
            let mut c = *pattern.get(*pos)?;
            *pos += 1;
            if c == '\\' {
                c = *pattern.get(*pos)?;
                *pos += 1;
            }
            Some(c)
        };
        let start = read_char(pos)?;
        if pattern.get(*pos) == Some(&'-') && pattern.get(*pos + 1) != Some(&']') {
            *pos += 1;
            let end = read_char(pos)?;
            if start > end {
                return None;
            }
            ranges.push((start, end));
        } else {
            ranges.push((start, start));
        }
    }
    None
}

fn parse_sequence(pattern: &[char], pos: &mut usize, in_group: bool) -> Option<Vec<Token>> {
    let mut tokens = Vec::new();
    let mut previous_star = false;
    while let Some(&c) = pattern.get(*pos) {
        if in_group && matches!(c, ',' | '}') {
            break;
        }
        *pos += 1;
        let token = match c {
            '\\' => {
                let literal = *pattern.get(*pos)?;
                *pos += 1;
                Token::Literal(literal)
            }
            '*' => Token::Star,
            '?' => Token::Any,
            '[' => parse_class(pattern, pos)?,
            '{' if !in_group => {
                let negative = pattern.get(*pos) == Some(&'!');
                if negative {
                    *pos += 1;
                }
                let mut alternatives = Vec::new();
                loop {
                    alternatives.push(parse_sequence(pattern, pos, true)?);
                    let delimiter = *pattern.get(*pos)?;
                    *pos += 1;
                    if delimiter == '}' {
                        break;
                    }
                    if delimiter != ',' {
                        return None;
                    }
                }
                Token::Group {
                    alternatives,
                    negative,
                    look_behind: previous_star,
                }
            }
            '{' => return None,
            _ => Token::Literal(c),
        };
        previous_star = matches!(token, Token::Star);
        tokens.push(token);
    }
    Some(tokens)
}

fn is_dot(c: char) -> bool {
    !matches!(c, '\n' | '\r' | '\u{0085}' | '\u{2028}' | '\u{2029}')
}

fn advance(tokens: &[Token], text: &[char], mut prev: Vec<bool>) -> Vec<bool> {
    let len = text.len();
    for token in tokens {
        let mut next = vec![false; len + 1];
        match token {
            Token::Literal(c) => {
                for (i, &value) in text.iter().enumerate() {
                    next[i + 1] = prev[i] && value == *c;
                }
            }
            Token::Any => {
                for (i, &value) in text.iter().enumerate() {
                    next[i + 1] = prev[i] && is_dot(value);
                }
            }
            Token::Star => {
                next[0] = prev[0];
                for i in 1..=len {
                    next[i] = prev[i] || next[i - 1] && is_dot(text[i - 1]);
                }
            }
            Token::Class { negated, ranges } => {
                for (i, &c) in text.iter().enumerate() {
                    let contains = ranges
                        .iter()
                        .any(|(start, end)| (*start..=*end).contains(&c));
                    next[i + 1] = prev[i] && contains != *negated;
                }
            }
            Token::Group {
                alternatives,
                negative: false,
                ..
            } => {
                for alternative in alternatives {
                    for (slot, value) in
                        next.iter_mut()
                            .zip(advance(alternative, text, prev.clone()))
                    {
                        *slot |= value;
                    }
                }
            }
            Token::Group {
                alternatives,
                negative: true,
                look_behind: true,
            } => {
                // A negative group after '*' is Java regex negative look-behind.
                let mut forbidden = vec![false; len + 1];
                for alternative in alternatives {
                    for (slot, value) in
                        forbidden
                            .iter_mut()
                            .zip(advance(alternative, text, vec![true; len + 1]))
                    {
                        *slot |= value;
                    }
                }
                for i in 0..=len {
                    next[i] = prev[i] && !forbidden[i];
                }
            }
            Token::Group {
                alternatives,
                negative: true,
                look_behind: false,
            } => {
                // Otherwise Catnip emits a negative look-ahead followed by .*.
                for start in 0..=len {
                    if !prev[start] {
                        continue;
                    }
                    let suffix = &text[start..];
                    let mut at_start = vec![false; suffix.len() + 1];
                    at_start[0] = true;
                    let forbidden = alternatives.iter().any(|alt| {
                        advance(alt, suffix, at_start.clone())
                            .into_iter()
                            .any(|matched| matched)
                    });
                    if !forbidden {
                        next[start] = true;
                        for (offset, c) in suffix.iter().enumerate() {
                            if !is_dot(*c) {
                                break;
                            }
                            next[start + offset + 1] = true;
                        }
                    }
                }
            }
        }
        prev = next;
    }
    prev
}

pub(crate) fn wildcard(pattern: &str, text: &str) -> bool {
    let pattern: Vec<_> = pattern.chars().collect();
    let Some(tokens) = parse_sequence(&pattern, &mut 0, false) else {
        // Glob.toRegexPattern(pattern, "") supplies the empty regex on errors.
        return text.is_empty();
    };
    let text: Vec<_> = text.chars().collect();
    let mut prev = vec![false; text.len() + 1];
    prev[0] = true;
    advance(&tokens, &text, prev)[text.len()]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classes_and_groups_match_whole_addresses() {
        assert!(wildcard("Dock[1-4]", "Dock3"));
        assert!(!wildcard("Dock[1-4]", "Dock5"));
        assert!(wildcard("Dock[!1-4]", "Dock5"));
        assert!(wildcard("{north,south}-?", "south-A"));
        assert!(!wildcard("{north,south}-?", "south-AB"));
        assert!(wildcard("A{!bad}", "Agood"));
        assert!(!wildcard("A{!bad}", "Abad"));
        assert!(wildcard("*{!bad}", "good"));
        assert!(!wildcard("*{!bad}", "verybad"));
        assert!(wildcard(r"\{a\,b\}", "{a,b}"));
        assert!(!wildcard("[z-a]", "z"));
        assert!(wildcard("[z-a]", ""));
        assert!(!wildcard("{a,{b,c}}", "b"));
    }
}
