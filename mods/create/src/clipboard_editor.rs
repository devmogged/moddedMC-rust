//! Server-authoritative clipboard page editing, with exact stack/entity preimages.
use super::*;
use moddedmc_api::{
    Menu, MenuButton, Player,
    content::EntitySnapshot,
    player_transactions::{self, SlotEdit},
};
use std::sync::{
    LazyLock, Mutex, PoisonError,
    atomic::{AtomicU64, Ordering},
};

const PREFIX: &str = "create:clipboard_edit/";
const MAX_PAGES: usize = 51;
const PAGE_ROWS: usize = 12;
const MAX_TEXT: usize = 64;

enum Target {
    Held { slot: u32, expected: Vec<u8> },
    Placed { pos: Pos, expected: EntitySnapshot },
}

struct Session {
    nonce: u64,
    expires: u64,
    dimension: String,
    target: Target,
    item: Value,
    page: usize,
    offset: usize,
}

static SESSIONS: LazyLock<Mutex<HashMap<String, Session>>> = LazyLock::new(Mutex::default);
static NONCE: AtomicU64 = AtomicU64::new(1);

fn page_index(item: &Value, pages: &[Vec<Value>]) -> usize {
    match settings(item, KEY).and_then(|data| data.get("previously_opened_page")) {
        Some(Value::Int(value)) => (*value).max(0) as usize,
        _ => 0,
    }
    .min(pages.len().saturating_sub(1))
}

fn readonly(item: &Value) -> bool {
    settings(item, KEY).and_then(|data| data.get("read_only")) == Some(&Value::Byte(1))
}

fn checked(entry: &Value) -> bool {
    compound(entry).and_then(|fields| fields.get("checked")) == Some(&Value::Byte(1))
}

fn text(entry: &Value) -> String {
    compound(entry)
        .and_then(|fields| fields.get("text"))
        .map(plain_text)
        .unwrap_or_default()
}

fn literal_entry(text: &str) -> Value {
    Value::Compound(HashMap::from([
        ("text".into(), Value::String(text.into())),
        ("checked".into(), Value::Byte(0)),
        ("icon".into(), Value::Compound(HashMap::new())),
        ("item_amount".into(), Value::Int(0)),
    ]))
}

fn text_valid(text: &str) -> bool {
    !text.trim().is_empty()
        && text.len() <= MAX_TEXT
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_. -".contains(&b))
}

fn session(world: World<'_>, item: Value, target: Target) -> Option<Session> {
    let page = page_index(&item, &pages(&item));
    Some(Session {
        nonce: NONCE.fetch_add(1, Ordering::Relaxed),
        expires: moddedmc_api::tick_count().saturating_add(1200),
        dimension: world.dimension_id()?.into(),
        target,
        item,
        page,
        offset: 0,
    })
}

pub(super) fn held(world: World<'_>, entity: Entity<'_>, callback_stack: Option<&[u8]>) -> bool {
    let Some(slot) = entity.player_selected_slot().filter(|&slot| slot < 9) else {
        return false;
    };
    let Some(expected) = entity.player_inventory_stack(slot) else {
        return false;
    };
    let Ok(item) = fastnbt::from_bytes::<Value>(&expected) else {
        return false;
    };
    if item_id(&item) != Some(ID)
        || !entity.may_build()
        || callback_stack
            .and_then(|bytes| fastnbt::from_bytes::<Value>(bytes).ok())
            .as_ref()
            != Some(&item)
    {
        return false;
    }
    let Some(player) = entity.as_player() else {
        return false;
    };
    let Some(session) = session(world, item, Target::Held { slot, expected }) else {
        return false;
    };
    show(&player, session);
    true
}

pub(super) fn placed(world: World<'_>, entity: Entity<'_>, pos: Pos) -> bool {
    if !entity.may_build() {
        return false;
    }
    let Some(player) = entity.as_player() else {
        return false;
    };
    let Some(expected) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(data) = fastnbt::from_bytes::<Data>(&expected.nbt) else {
        return false;
    };
    let Some(session) = session(world, data.stack(), Target::Placed { pos, expected }) else {
        return false;
    };
    show(&player, session);
    true
}

fn show(player: &Player<'_>, mut session: Session) {
    session.nonce = NONCE.fetch_add(1, Ordering::Relaxed);
    let nonce = session.nonce;
    let prefix = format!("{PREFIX}{nonce}/");
    let pages = pages(&session.item);
    let entries = pages.get(session.page).map_or(&[][..], Vec::as_slice);
    let read_only = readonly(&session.item);
    let mut rows = Vec::new();
    let mut actions = HashMap::new();
    let mut fields = serde_json::Map::new();
    let mut buttons = Vec::new();
    let mut row = |label: String, op: String, typed: Option<String>| {
        let action = format!("{prefix}{op}");
        fields.insert(op.replace('/', "_"), serde_json::json!(action));
        actions.insert(action.clone(), false);
        let typed = typed.map(|op| {
            let action = format!("{prefix}{op}");
            fields.insert(op.replace('/', "_"), serde_json::json!(action));
            actions.insert(action.clone(), true);
            action
        });
        rows.push(serde_json::json!({"label": label, "action": action, "typed": typed.unwrap_or_default(), "close": op == "close"}));
        buttons.push(MenuButton {
            label,
            tooltip: String::new(),
            action,
        });
    };
    for (index, entry) in entries
        .iter()
        .enumerate()
        .skip(session.offset)
        .take(PAGE_ROWS)
    {
        let label = format!(
            "{} {}",
            if checked(entry) { "[x]" } else { "[ ]" },
            text(entry).chars().take(64).collect::<String>()
        );
        row(
            label,
            format!("toggle/{index}"),
            (!read_only).then(|| format!("edit/{index}")),
        );
    }
    if !read_only && entries.len() < PAGE_ROWS {
        row("Add typed entry".into(), "noop".into(), Some("add".into()));
    }
    if session.offset > 0 {
        row("Previous entries".into(), "up".into(), None);
    }
    if entries.len() > session.offset + PAGE_ROWS {
        row("More entries".into(), "down".into(), None);
    }
    if session.page > 0 {
        row("Previous page".into(), "prev".into(), None);
    }
    if session.page + 1 < MAX_PAGES
        && (session.page + 1 < pages.len() || !read_only && !entries.is_empty())
    {
        row("Next page".into(), "next".into(), None);
    }
    if entries.iter().any(checked) {
        row("Erase checked entries".into(), "erase".into(), None);
    }
    row("Close".into(), "close".into(), None);
    fields.insert("title".into(), serde_json::json!("Clipboard"));
    fields.insert(
        "page".into(),
        serde_json::json!(format!(
            "Page {} / {}{}",
            session.page + 1,
            pages.len().max(session.page + 1),
            if read_only { " (read only)" } else { "" }
        )),
    );
    fields.insert("rows".into(), serde_json::json!(rows));
    let state = serde_json::Value::Object(fields);
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip:
            serde_json::json!({"id":"create:clipboard_editor","state":state,"actions":actions})
                .to_string(),
    });
    {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        sessions.retain(|_, s| s.expires > moddedmc_api::tick_count());
        sessions.insert(player.name().into(), session);
    }
    player.show_menu(&Menu {
        title: "Clipboard".into(),
        body: "Select an entry to check it. Enter text before selecting an entry to edit, or Add typed entry.".into(),
        buttons,
    });
}

fn valid_target(
    world: World<'_>,
    entity: Entity<'_>,
    player: &Player<'_>,
    session: &Session,
) -> bool {
    if !entity.may_build() || world.dimension_id() != Some(session.dimension.as_str()) {
        return false;
    }
    match &session.target {
        Target::Held { slot, expected } => {
            entity.player_selected_slot() == Some(*slot)
                && entity.player_inventory_stack(*slot).as_ref() == Some(expected)
        }
        Target::Placed { pos, expected } => {
            let p = player.position();
            (p.x - f64::from(pos.x) - 0.5).powi(2)
                + (p.y - f64::from(pos.y) - 0.5).powi(2)
                + (p.z - f64::from(pos.z) - 0.5).powi(2)
                <= 64.0
                && world.entity_snapshot(*pos).is_some_and(|actual| {
                    actual.incarnation == expected.incarnation
                        && actual.state == expected.state
                        && actual.nbt == expected.nbt
                })
        }
    }
}

fn mutate(session: &mut Session, op: &str) -> Option<bool> {
    let mut pages = pages(&session.item);
    let read_only = readonly(&session.item);
    let len = pages.get(session.page).map_or(0, Vec::len);
    match op {
        "noop" => return Some(false),
        "up" if session.offset > 0 => {
            session.offset = session.offset.saturating_sub(PAGE_ROWS);
            return Some(false);
        }
        "down" if session.offset + PAGE_ROWS < len => {
            session.offset += PAGE_ROWS;
            return Some(false);
        }
        "prev" if session.page > 0 => {
            session.page -= 1;
            session.offset = 0;
        }
        "next"
            if session.page + 1 < MAX_PAGES
                && (session.page + 1 < pages.len() || !read_only && len > 0) =>
        {
            session.page += 1;
            session.offset = 0;
        }
        "erase" => {
            pages.get_mut(session.page)?.retain(|entry| !checked(entry));
            if pages[session.page].is_empty() {
                pages.remove(session.page);
                session.page = session.page.min(pages.len().saturating_sub(1));
                session.offset = 0;
            }
        }
        _ => {
            let (verb, args) = op.split_once('/')?;
            if verb == "add" {
                if read_only || len >= PAGE_ROWS || !text_valid(args) {
                    return None;
                }
                if session.page == pages.len() {
                    pages.push(Vec::new());
                }
                pages.get_mut(session.page)?.push(literal_entry(args));
            } else {
                let (index, input) = args
                    .split_once('/')
                    .map_or((args, None), |(i, t)| (i, Some(t)));
                let index = index.parse::<usize>().ok()?;
                if index < session.offset || index >= session.offset + PAGE_ROWS {
                    return None;
                }
                let Value::Compound(entry) = pages.get_mut(session.page)?.get_mut(index)? else {
                    return None;
                };
                match (verb, input) {
                    ("toggle", None) => {
                        let value = entry.get("checked") != Some(&Value::Byte(1));
                        entry.insert("checked".into(), Value::Byte(i8::from(value)));
                    }
                    ("edit", Some(text)) if !read_only && text_valid(text) => {
                        entry.insert("text".into(), Value::String(text.into()));
                    }
                    _ => return None,
                }
            }
        }
    }
    // Empty pages are not persisted by the release. Keep a trailing blank
    // page in the session until its first entry, without changing other data.
    let saved_page = session.page.min(pages.len().saturating_sub(1));
    if session.offset >= pages.get(session.page).map_or(0, Vec::len) {
        session.offset = 0;
    }
    let data = settings_mut(&mut session.item, KEY)?;
    data.insert("type".into(), Value::String("written".into()));
    data.entry("read_only".into()).or_insert(Value::Byte(0));
    data.insert(
        "pages".into(),
        Value::List(pages.into_iter().map(Value::List).collect()),
    );
    data.insert(
        "previously_opened_page".into(),
        Value::Int(saved_page as i32),
    );
    Some(true)
}

fn commit(world: World<'_>, entity: Entity<'_>, session: &mut Session) -> bool {
    match &mut session.target {
        Target::Held { slot, expected } => {
            let Ok(replacement) = fastnbt::to_bytes(&session.item) else {
                return false;
            };
            let Ok(transactions) = player_transactions::require() else {
                return false;
            };
            if !transactions.compare(
                world,
                entity,
                &[SlotEdit {
                    slot: *slot,
                    expected,
                    replacement: &replacement,
                }],
                None,
            ) {
                return false;
            }
            let Some(actual) = entity.player_inventory_stack(*slot) else {
                return false;
            };
            if fastnbt::from_bytes::<Value>(&actual).ok().as_ref() != Some(&session.item) {
                return false;
            }
            *expected = actual;
            true
        }
        Target::Placed { pos, expected } => {
            let Some(state) = crate::states()
                .and_then(|s| s.clipboards.get(&expected.state))
                .copied()
            else {
                return false;
            };
            let Some(destination) = CONTENT.get().and_then(|&content| {
                Clipboard {
                    written: true,
                    ..state
                }
                .id(content)
            }) else {
                return false;
            };
            let Ok(mut saved) = fastnbt::from_bytes::<Compound>(&expected.nbt) else {
                return false;
            };
            saved.insert("Clipboard".into(), session.item.clone());
            let Ok(bytes) = fastnbt::to_bytes(&saved) else {
                return false;
            };
            let success = if destination == expected.state {
                world.compare_entity(*pos, expected, &bytes)
            } else {
                world.compare_replace_entity(*pos, expected, destination, Some(&bytes))
            };
            if !success {
                return false;
            }
            let Some(actual) = world.entity_snapshot(*pos) else {
                return false;
            };
            if actual.state != destination
                || fastnbt::from_bytes::<Data>(&actual.nbt)
                    .ok()
                    .map(|data| data.stack())
                    .as_ref()
                    != Some(&session.item)
            {
                return false;
            }
            *expected = actual;
            true
        }
    }
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    let Some((nonce, op)) = action.strip_prefix(PREFIX).and_then(|a| a.split_once('/')) else {
        return;
    };
    let Ok(nonce) = nonce.parse::<u64>() else {
        return;
    };
    let mut session = {
        let mut sessions = SESSIONS.lock().unwrap_or_else(PoisonError::into_inner);
        if !sessions
            .get(player.name())
            .is_some_and(|s| s.nonce == nonce && s.expires > moddedmc_api::tick_count())
        {
            return;
        }
        sessions.remove(player.name()).unwrap()
    };
    if op == "close" {
        return;
    }
    player.with_entity_context(|world, entity| {
        if !valid_target(world, entity, player, &session) {
            return;
        }
        let Some(changed) = mutate(&mut session, op) else {
            return;
        };
        if changed && !commit(world, entity, &mut session) {
            return;
        }
        show(player, session);
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Session {
        Session {
            nonce: 1,
            expires: 100,
            dimension: "minecraft:overworld".into(),
            target: Target::Held {
                slot: 0,
                expected: vec![],
            },
            item: blank(),
            page: 0,
            offset: 0,
        }
    }

    #[test]
    fn edits_pages_and_preserves_copied_settings() {
        let mut s = sample();
        let copied = fastnbt::nbt!({"Timings": {"Row": 1, "Value": 4}});
        settings_mut(&mut s.item, KEY)
            .unwrap()
            .insert("copied_values".into(), copied.clone());
        assert_eq!(mutate(&mut s, "add/First"), Some(true));
        assert_eq!(mutate(&mut s, "next"), Some(true));
        assert_eq!(mutate(&mut s, "add/Second"), Some(true));
        assert_eq!(page_index(&s.item, &pages(&s.item)), 1);
        assert_eq!(mutate(&mut s, "edit/0/Updated"), Some(true));
        assert_eq!(text(&pages(&s.item)[1][0]), "Updated");
        assert_eq!(mutate(&mut s, "toggle/0"), Some(true));
        assert!(checked(&pages(&s.item)[1][0]));
        assert_eq!(mutate(&mut s, "erase"), Some(true));
        assert_eq!(s.page, 0);
        assert_eq!(pages(&s.item).len(), 1);
        assert_eq!(settings(&s.item, KEY).unwrap()["copied_values"], copied);
    }

    #[test]
    fn readonly_and_out_of_range_edits() {
        let mut s = sample();
        assert_eq!(mutate(&mut s, "add/A"), Some(true));
        settings_mut(&mut s.item, KEY)
            .unwrap()
            .insert("read_only".into(), Value::Byte(1));
        assert_eq!(mutate(&mut s, "add/B"), None);
        assert_eq!(mutate(&mut s, "edit/0/B"), None);
        assert_eq!(mutate(&mut s, "next"), None);
        assert_eq!(mutate(&mut s, "toggle/1"), None);
        assert_eq!(mutate(&mut s, "toggle/0"), Some(true));
        assert_eq!(mutate(&mut s, "erase"), Some(true));
        assert!(pages(&s.item).is_empty());
    }
}
