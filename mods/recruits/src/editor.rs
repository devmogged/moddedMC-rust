use moddedmc_api::{Menu, MenuButton, Player};
use serde_json::{Map, Value, json};

pub(crate) fn show(
    player: &Player<'_>,
    title: &str,
    feedback: &str,
    refresh: &str,
    rows: impl IntoIterator<Item = (String, String, bool, Option<&'static str>)>,
) {
    let mut actions = Map::from_iter([(refresh.to_owned(), Value::Bool(false))]);
    let mut free_text = Vec::new();
    let mut buttons = Vec::new();
    let rows: Vec<_> = rows
        .into_iter()
        .map(|(label, action, typed, icon)| {
            actions.insert(action.clone(), Value::Bool(typed));
            if typed {
                free_text.push(action.clone());
                json!({ "label": label, "action": refresh, "typed": action, "free_text": true, "icon": icon })
            } else {
                buttons.push(MenuButton {
                    label: label.clone(),
                    action: action.clone(),
                    tooltip: String::new(),
                });
                json!({ "label": label, "action": action, "icon": icon })
            }
        })
        .collect();
    buttons.push(MenuButton {
        label: String::new(),
        action: "moddedmc:pack_screen".into(),
        tooltip: json!({
            "id": "recruits:text_editor",
            "actions": actions,
            "free_text_actions": free_text,
            "state": {
                "title": title, "feedback": feedback, "rows": rows, "editing": true,
                "hint": "Enter a value, then choose what to change."
            },
        })
        .to_string(),
    });
    player.show_menu(&Menu {
        title: title.into(),
        body: format!("{feedback}\nUse the companion for text entry."),
        buttons,
    });
}
