//! Read a local guide through ordinary menu dialogs. The mod owns access decisions.

use crate::{Menu, MenuButton, resources};

const BUTTONS: usize = 12;
// A multi-action dialog puts the buttons below its text in the same scroll pane.
const PAGE_BYTES: usize = 560;
const CHAPTER_BYTES: usize = 256;

/// Bounded Minecraft-style resource-folder name. Never treat a client value as a path.
pub fn locale_key(value: &str) -> Option<String> {
    if value.len() > 16 || !value.is_ascii() {
        return None;
    }
    let key = value.to_ascii_lowercase().replace('-', "_");
    let (lang, region) = key
        .split_once('_')
        .map_or((key.as_str(), None), |(a, b)| (a, Some(b)));
    let alpha = |b: &[u8]| b.iter().all(u8::is_ascii_lowercase);
    if !(2..=3).contains(&lang.len())
        || !alpha(lang.as_bytes())
        || region.is_some_and(|r| {
            !(2..=8).contains(&r.len())
                || !r
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
    {
        return None;
    }
    Some(key)
}

pub struct Book {
    /// Resource location used for both menu actions and server-side text.
    pub id: &'static str,
    /// Split a long root index into screens and put its prose under About.
    pub separate_index: bool,
    pub entries: &'static [Entry],
}

pub struct Entry {
    pub path: &'static str,
    pub title: &'static str,
    /// Parent entry path, or the empty string for the root.
    pub parent: &'static str,
    /// Empty for a public entry.
    pub requires: &'static str,
    /// Include up to twelve links, or any number on a separate root index.
    pub links: &'static [&'static str],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    Open,
    Locked,
    Hidden,
}

impl Book {
    fn entry(&self, path: &str) -> Option<&'static Entry> {
        self.entries.iter().find(|e| e.path == path)
    }

    fn button(&self, label: &str, action: &str) -> MenuButton {
        MenuButton {
            label: label.to_owned(),
            tooltip: String::new(),
            action: format!("{}/{action}", self.id),
        }
    }

    /// Resolve a fresh action, including the initial open. Supply the current player's
    /// access on every click. The fallback runs only for readable entries without text.
    /// Start with `<id>/index/0` for a separate index, or `<id>/entry/root` otherwise.
    pub fn menu(
        &self,
        action: &str,
        access: impl Fn(&str) -> Visibility,
        fallback: impl FnOnce(&Entry) -> String,
    ) -> Option<Menu> {
        self.render(action, access, |entry| {
            let path = format!("{}/{}.0.bin", self.id, entry.path);
            resources::require()
                .ok()
                .and_then(|r| r.read(&path))
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .filter(|text| !text.trim().is_empty())
                .unwrap_or_else(|| fallback(entry))
        })
    }

    /// Render only this request from staged translations, falling back per page/title.
    /// Existing books and old hosts keep their English paths and actions.
    pub fn menu_localized(
        &self,
        action: &str,
        locale: Option<&str>,
        access: impl Fn(&str) -> Visibility,
        fallback: impl FnOnce(&Entry) -> String,
    ) -> Option<Menu> {
        let Some(locale) = locale.and_then(locale_key).filter(|key| key != "en_us") else {
            return self.menu(action, access, fallback);
        };
        let read = |path: &str, limit| {
            resources::require()
                .ok()?
                .read(path)
                .filter(|value| value.len() <= limit)
                .and_then(|bytes| String::from_utf8(bytes).ok())
                .filter(|s| !s.trim().is_empty())
        };
        let base = format!("{}/locales/{locale}", self.id);
        self.render_titles(
            action,
            access,
            |entry| {
                read(&format!("{base}/{}.0.bin", entry.path), 65536)
                    .or_else(|| read(&format!("{}/{}.0.bin", self.id, entry.path), 65536))
                    .unwrap_or_else(|| fallback(entry))
            },
            |entry| {
                read(&format!("{base}/{}.title.bin", entry.path), 512)
                    .filter(|s| s.chars().count() <= 120 && !s.chars().any(char::is_control))
                    .unwrap_or_else(|| entry.title.to_owned())
            },
        )
    }

    fn render(
        &self,
        action: &str,
        access: impl Fn(&str) -> Visibility,
        read: impl FnOnce(&Entry) -> String,
    ) -> Option<Menu> {
        self.render_titles(action, access, read, |e| e.title.to_owned())
    }

    fn render_titles(
        &self,
        action: &str,
        access: impl Fn(&str) -> Visibility,
        read: impl FnOnce(&Entry) -> String,
        title: impl Fn(&Entry) -> String,
    ) -> Option<Menu> {
        let action = action.strip_prefix(self.id)?.strip_prefix('/')?;
        let (path, page, index) = if let Some(page) = action.strip_prefix("index/") {
            if !self.separate_index {
                return None;
            }
            ("root", page.parse::<usize>().ok()?, true)
        } else if let Some(path) = action.strip_prefix("entry/") {
            (path, 0, false)
        } else {
            let (page, path) = action.strip_prefix("page/")?.split_once('/')?;
            (path, page.parse::<usize>().ok()?, false)
        };
        let visibility = |entry: &Entry| {
            if entry.requires.is_empty() {
                Visibility::Open
            } else {
                access(entry.requires)
            }
        };
        let entry = self.entry(path)?;
        if visibility(entry) != Visibility::Open {
            return None;
        }
        let links = |entry: &Entry| {
            entry
                .links
                .iter()
                .filter_map(|link| {
                    let child = self.entry(link)?;
                    match visibility(child) {
                        Visibility::Hidden => None,
                        state => Some((child, state)),
                    }
                })
                .collect::<Vec<_>>()
        };
        let mut buttons = Vec::new();
        let mut body = String::new();
        let mut pages = 1;
        if !index {
            let has_links = !entry.links.is_empty() && !(self.separate_index && path == "root");
            let budget = if has_links { CHAPTER_BYTES } else { PAGE_BYTES };
            let text = paragraphs(&read(entry), budget);
            pages = text.len().max(1);
            if page >= pages {
                return None;
            }
            if pages > 1 {
                body = format!("{} / {pages}\n\n", page + 1);
            }
            if let Some(content) = text.get(page) {
                body.push_str(content);
            }
            if self.separate_index && matches!(entry.parent, "" | "root") {
                let root = self.entry("root")?;
                let place = links(root)
                    .iter()
                    .position(|(e, _)| e.path == path)
                    .unwrap_or(0);
                buttons.push(self.button("Index", &format!("index/{}", place / BUTTONS)));
            } else if let Some(parent) = self.entry(entry.parent)
                && visibility(parent) == Visibility::Open
            {
                buttons.push(self.button(&title(parent), &format!("entry/{}", parent.path)));
            }
        }
        if index || !(self.separate_index && path == "root") {
            let children = links(entry);
            let start = if index {
                pages = children.len().div_ceil(BUTTONS).max(1);
                if page >= pages {
                    return None;
                }
                let first = page * BUTTONS;
                if !children.is_empty() {
                    body = format!(
                        "{}–{} of {}",
                        first + 1,
                        (first + BUTTONS).min(children.len()),
                        children.len()
                    );
                }
                first
            } else {
                if children.len() > BUTTONS {
                    return None;
                }
                0
            };
            for (child, state) in children.iter().skip(start).take(BUTTONS) {
                buttons.push(if *state == Visibility::Locked {
                    self.button("???", action)
                } else {
                    self.button(&title(child), &format!("entry/{}", child.path))
                });
            }
            if index && page == 0 {
                buttons.push(self.button("About", "entry/root"));
            }
        }
        let turn = |label: &str, n| {
            let next = if index {
                format!("index/{n}")
            } else {
                format!("page/{n}/{path}")
            };
            self.button(label, &next)
        };
        if page > 0 {
            buttons.push(turn("Previous", page - 1));
        }
        if page + 1 < pages {
            buttons.push(turn("Next", page + 1));
        }
        Some(Menu {
            title: title(entry),
            body,
            buttons,
        })
    }
}

fn paragraphs(text: &str, budget: usize) -> Vec<String> {
    let mut pages = Vec::new();
    let mut page = String::new();
    for paragraph in text.lines() {
        for (i, word) in paragraph.split_whitespace().enumerate() {
            let sep = if page.is_empty() {
                ""
            } else if i == 0 {
                "\n\n"
            } else {
                " "
            };
            if !page.is_empty() && page.len() + sep.len() + word.len() > budget {
                pages.push(std::mem::take(&mut page));
            } else {
                page.push_str(sep);
            }
            for c in word.chars() {
                if page.len() + c.len_utf8() > budget {
                    pages.push(std::mem::take(&mut page));
                }
                page.push(c);
            }
        }
    }
    if !page.is_empty() {
        pages.push(page);
    }
    pages
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn locale_names_are_not_paths_or_free_form_client_values() {
        for (raw, key) in [
            ("PT-br", "pt_br"),
            ("EN_US", "en_us"),
            ("ja_jp", "ja_jp"),
            ("es_419", "es_419"),
            ("ast", "ast"),
        ] {
            assert_eq!(locale_key(raw).as_deref(), Some(key));
        }
        for raw in [
            "",
            "?",
            "en__us",
            "../en_us",
            "a_b",
            "1x_us",
            "pt_BR/",
            "en_US_extra",
            "pt-br.js",
            "éé",
            "abcdefghijklmnopq",
        ] {
            assert_eq!(locale_key(raw), None);
        }
    }

    #[test]
    fn translated_titles_preserve_action_identity_and_do_not_reveal_hidden_entries() {
        let menu = BOOK
            .render_titles(
                "test:guide/entry/root",
                |_| Visibility::Hidden,
                |_| "local prose".to_owned(),
                |e| format!("local {}", e.title),
            )
            .unwrap();
        assert_eq!(menu.title, "local Guide");
        assert_eq!(menu.body, "local prose");
        assert!(!menu.buttons.iter().any(|b| b.action.contains("secret")));
        let menu = BOOK
            .render_titles(
                "test:guide/entry/root",
                |_| Visibility::Open,
                |_| String::new(),
                |e| format!("local {}", e.title),
            )
            .unwrap();
        assert!(
            menu.buttons
                .iter()
                .any(|b| b.label == "local Chapter" && b.action == "test:guide/entry/a/b")
        );
    }

    const BOOK: Book = Book {
        id: "test:guide",
        separate_index: false,
        entries: &[
            Entry {
                path: "root",
                title: "Guide",
                parent: "",
                requires: "",
                links: &["a/b", "secret"],
            },
            Entry {
                path: "a/b",
                title: "Chapter",
                parent: "root",
                requires: "learn",
                links: &[],
            },
            Entry {
                path: "secret",
                title: "Hidden",
                parent: "root",
                requires: "end",
                links: &[],
            },
        ],
    };

    #[test]
    fn an_index_does_not_read_the_book_and_about_returns_to_it() {
        let book = Book {
            separate_index: true,
            ..BOOK
        };
        let open = |_: &str| Visibility::Open;
        let index = book
            .render("test:guide/index/0", open, |_| unreachable!())
            .unwrap();
        assert_eq!(index.buttons[0].action, "test:guide/entry/a/b");
        let about = book
            .render(&index.buttons[2].action, open, |_| "Introduction".into())
            .unwrap();
        assert_eq!(about.buttons.len(), 1);
        assert_eq!(about.buttons[0].action, "test:guide/index/0");
        assert!(
            book.render(
                "test:guide/index/18446744073709551615",
                open,
                |_| unreachable!()
            )
            .is_none()
        );
    }

    #[test]
    fn access_applies_to_links_and_direct_page_requests() {
        let locked = |key: &str| {
            if key == "learn" {
                Visibility::Locked
            } else {
                Visibility::Hidden
            }
        };
        let root = BOOK
            .render("test:guide/entry/root", locked, |_| String::new())
            .unwrap();
        assert_eq!(root.buttons.len(), 1);
        assert_eq!(root.buttons[0].label, "???");
        assert_eq!(root.buttons[0].action, "test:guide/entry/root");
        let open = BOOK
            .render(
                "test:guide/entry/a/b",
                |_| Visibility::Open,
                |_| "♥".repeat(240),
            )
            .unwrap();
        let next = &open.buttons[1].action;
        assert_eq!(next, "test:guide/page/1/a/b");
        for action in ["test:guide/entry/a/b", "test:guide/entry/secret", next] {
            assert!(BOOK.render(action, locked, |_| unreachable!()).is_none());
        }
        let end = BOOK
            .render(next, |_| Visibility::Open, |_| "♥".repeat(240))
            .unwrap();
        assert_eq!(end.body, format!("2 / 2\n\n{}", "♥".repeat(54)));
        assert_eq!(end.buttons[0].action, "test:guide/entry/root");
    }

    #[test]
    fn a_long_index_keeps_its_links_on_the_continuation() {
        let text = "A long introduction. ".repeat(20);
        let render = |action: &str| {
            BOOK.render(action, |_| Visibility::Open, |_| text.clone())
                .unwrap()
        };
        let first = render("test:guide/entry/root");
        let next = first.buttons.iter().find(|b| b.label == "Next").unwrap();
        let continuation = render(&next.action);
        assert_eq!(continuation.buttons[0].action, "test:guide/entry/a/b");
        assert_eq!(continuation.buttons.last().unwrap().label, "Previous");
        let body = |menu: &Menu| menu.body.split_once("\n\n").unwrap().1.to_owned();
        assert_eq!(
            format!("{} {}", body(&first), body(&continuation)),
            text.trim()
        );
    }
}
