//! Native Polymorph choice selection for the stock-client crafting menu.
//!
//! Right-click the visible recipe result to cycle through conflicting recipes
//! in either stock-client crafting menu without changing the ingredient grid.
//! The `/polymorph list` and `/polymorph choose N` commands remain available
//! for exact identities and automation-friendly testing. The Pumpkin result
//! slot pins this choice to the exact ingredient
//! snapshot and uses the same selected recipe for output and remainders.
//! This is intentionally not a fake replacement recipe or an extra item grant.

mod conflicts;

use std::{
    collections::HashMap,
    hash::{DefaultHasher, Hash, Hasher},
    sync::{
        LazyLock, Mutex, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use moddedmc_api::{
    Command, InterfaceUnavailable, Menu, MenuButton, Mod, Player, RegistrationError, Registry,
    commands::{self, Argument, Branch, Commands, Node},
    crafting::{self, Crafting, MAX_CRAFTING_CHOICES, RecipeChoices, RecipeMatch},
    recipe_selection,
};
use serde::Deserialize;

const LIST: u64 = 1;
const CHOOSE: u64 = 2;
const CONFLICTS: u64 = 3;
const RECIPES: u64 = 4;
const TRANSFER: u64 = 5;
const INLINE: u64 = 6;
const PROBE: u64 = 7;
const ACTION: &str = "polymorph:choose/";
/// The companion reads this reply to show its chooser button only for conflicts.
const PROBE_TITLE: &str = "Polymorph recipe probe";
const PROBE_ACTION: &str = "polymorph:probe";
/// Appended to the active recipe's label; the companion highlights that tile.
const SELECTED: &str = " (selected)";
const VIEW_LIFETIME: Duration = Duration::from_secs(30);
static CRAFTING: OnceLock<Crafting> = OnceLock::new();
static COMMANDS: OnceLock<Commands> = OnceLock::new();
static NEXT_VIEW: AtomicU64 = AtomicU64::new(1);
static VIEWS: LazyLock<Mutex<HashMap<String, ChoiceView>>> = LazyLock::new(Default::default);

struct ChoiceView {
    nonce: u64,
    context: u64,
    recipes: u64,
    expires: Instant,
}

#[derive(Deserialize)]
struct SavedItemId {
    id: String,
    #[serde(default = "one")]
    count: i32,
}

const fn one() -> i32 {
    1
}

fn result_label(recipe: &RecipeMatch) -> String {
    let item = fastnbt::from_bytes::<SavedItemId>(&recipe.result)
        .ok()
        .map(|saved| {
            if saved.count > 1 {
                format!("{} x {}", saved.count, saved.id)
            } else {
                saved.id
            }
        })
        .unwrap_or_else(|| "<unknown result>".into());
    match &recipe.id {
        Some(id) => format!("{item} ({id})"),
        None => format!("{item} ({})", recipe.serializer),
    }
}

fn describe_choices(choices: &RecipeChoices) -> Vec<String> {
    let mut text = Vec::new();
    if choices.matches.is_empty() {
        text.push("No recipe matches the current inputs.".into());
        return text;
    }
    text.push(format!(
        "{} matching recipe(s). Use /polymorph choose <number> to select:",
        choices.matches.len()
    ));
    for (index, recipe) in choices.matches.iter().enumerate() {
        text.push(format!("{}. {}", index + 1, result_label(recipe)));
    }
    if choices.truncated {
        text.push("More choices exist; selection is limited to the first 64.".into());
    }
    text
}

fn available(crafting: Crafting, player: Player<'_>) -> Option<RecipeChoices> {
    crafting
        .current_choices(player, MAX_CRAFTING_CHOICES)
        .or_else(|| crafting.current_machine_choices(player, MAX_CRAFTING_CHOICES))
}

fn select(crafting: Crafting, player: Player<'_>, index: u16) -> bool {
    crafting.select_recipe(player, index) || crafting.select_machine_recipe(player, index)
}

fn fingerprint(choices: &RecipeChoices) -> u64 {
    let mut hash = DefaultHasher::new();
    choices.truncated.hash(&mut hash);
    for recipe in &choices.matches {
        recipe.id.hash(&mut hash);
        recipe.serializer.hash(&mut hash);
        recipe.result.hash(&mut hash);
    }
    hash.finish()
}

fn show_recipes(crafting: Crafting, player: Player<'_>, inline: bool) -> bool {
    let Some(context) = crafting.menu_context(player) else {
        player.send_message("This server cannot open the recipe chooser.");
        return false;
    };
    let Some(choices) = available(crafting, player) else {
        player.send_message("No supported recipe menu is open.");
        return false;
    };
    if choices.matches.len() < 2 {
        player.send_message("The current inputs have no conflicting recipes.");
        return false;
    }
    if crafting.menu_context(player) != Some(context) {
        return false;
    }
    // The release selector highlights the recipe the menu currently uses, default included.
    let selected = recipe_selection::require()
        .ok()
        .and_then(|selection| selection.selected_recipe(&player));
    let nonce = NEXT_VIEW.fetch_add(1, Ordering::Relaxed);
    let now = Instant::now();
    {
        let mut views = VIEWS
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        views.retain(|_, view| view.expires > now);
        views.insert(
            player.name().to_owned(),
            ChoiceView {
                nonce,
                context,
                recipes: fingerprint(&choices),
                expires: now + VIEW_LIFETIME,
            },
        );
    }
    player.show_menu(&Menu {
        title: if inline {
            "Polymorph inline recipes"
        } else {
            "Polymorph recipe choices"
        }
        .to_owned(),
        body: if choices.truncated {
            "Choose from the first 64 matching recipes."
        } else {
            "Choose a result for the current inputs."
        }
        .to_owned(),
        buttons: choices
            .matches
            .iter()
            .enumerate()
            .map(|(index, recipe)| MenuButton {
                label: if recipe.id.is_some() && recipe.id == selected {
                    format!("{}{SELECTED}", result_label(recipe))
                } else {
                    result_label(recipe)
                },
                tooltip: recipe.serializer.clone(),
                action: format!("{ACTION}{nonce}/{index}"),
            })
            .collect(),
    });
    true
}

/// Release Polymorph shows its selector button only when more than one recipe
/// matches. The reply has two buttons for a conflict and one otherwise.
fn probe(crafting: Crafting, player: Player<'_>) -> bool {
    let conflict = available(crafting, player).is_some_and(|choices| choices.matches.len() > 1);
    player.show_menu(&Menu {
        title: PROBE_TITLE.to_owned(),
        body: String::new(),
        buttons: (0..=usize::from(conflict))
            .map(|_| MenuButton {
                label: "OK".to_owned(),
                tooltip: String::new(),
                action: PROBE_ACTION.to_owned(),
            })
            .collect(),
    });
    true
}

struct Polymorph;

impl Mod for Polymorph {
    fn start(&self) -> Result<(), InterfaceUnavailable> {
        let crafting = crafting::require()?;
        let commands = commands::require()?;
        commands.require_branches()?;
        crafting.require_recipe_catalog()?;
        crafting.require_menu_selection()?;
        conflicts::require()?;
        if !crafting.supports_player_selection() {
            return Err(InterfaceUnavailable {
                name: "moddedmc:crafting.select_recipe",
                version: 1,
            });
        }
        if !crafting.enable_result_cycle() {
            return Err(InterfaceUnavailable {
                name: "moddedmc:crafting.enable_result_cycle",
                version: 1,
            });
        }
        let _ = CRAFTING.set(crafting);
        let _ = COMMANDS.set(commands);
        Ok(())
    }

    fn register(&self, registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
        let commands = COMMANDS.get().ok_or(RegistrationError::InvalidDefinition)?;
        conflicts::register(registry)?;
        commands.add_branches(
            registry,
            "polymorph",
            "Choose among conflicting recipes or scan the recipe catalog",
            0,
            &[
                Branch {
                    node: Node {
                        parent: None,
                        name: "list",
                        argument: Argument::Literal,
                        tag: Some(LIST),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "choose",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: Some(1),
                        name: "number",
                        argument: Argument::Integer {
                            min: 1,
                            max: i32::from(MAX_CRAFTING_CHOICES),
                        },
                        tag: Some(CHOOSE),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "conflicts",
                        argument: Argument::Literal,
                        tag: Some(CONFLICTS),
                    },
                    op_level: 2,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "recipes",
                        argument: Argument::Literal,
                        tag: Some(RECIPES),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "transfer",
                        argument: Argument::Literal,
                        tag: None,
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: Some(5),
                        name: "menu",
                        argument: Argument::Integer { min: 0, max: 255 },
                        tag: None,
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: Some(6),
                        name: "recipe",
                        argument: Argument::String,
                        tag: Some(TRANSFER),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "inline",
                        argument: Argument::Literal,
                        tag: Some(INLINE),
                    },
                    op_level: 0,
                },
                Branch {
                    node: Node {
                        parent: None,
                        name: "probe",
                        argument: Argument::Literal,
                        tag: Some(PROBE),
                    },
                    op_level: 0,
                },
            ],
        )
    }

    fn command(&self, tag: u64, command: Command<'_>) -> i32 {
        let Some(&crafting) = CRAFTING.get() else {
            return 0;
        };
        if tag == CONFLICTS {
            return match conflicts::start(
                crafting,
                command.player.as_ref().and_then(conflicts::recipient),
            ) {
                Ok(()) => {
                    command.reply(
                        "Scanning live recipes for conflicts. See logs/polymorph-conflicts.log.",
                    );
                    1
                }
                Err(error) => {
                    command.reply(&format!("Could not start the conflict scan. {error}"));
                    0
                }
            };
        }
        let Some(player) = command.player else {
            command.reply("Open a crafting, smithing, or furnace menu to select a recipe.");
            return 0;
        };
        match tag {
            RECIPES | INLINE => i32::from(show_recipes(crafting, player, tag == INLINE)),
            PROBE => i32::from(probe(crafting, player)),
            TRANSFER => {
                let Some(commands) = COMMANDS.get() else {
                    return 0;
                };
                let Some(menu) = commands
                    .integer(&command, "menu")
                    .and_then(|menu| u8::try_from(menu).ok())
                else {
                    return 0;
                };
                let Some(recipe) = commands.string(&command, "recipe") else {
                    return 0;
                };
                i32::from(crafting.select_recipe_id(player, menu, &recipe))
            }
            LIST => {
                let Some(choices) = available(crafting, player) else {
                    command.reply("No supported recipe menu is open.");
                    return 0;
                };
                for text in describe_choices(&choices) {
                    command.reply(&text);
                }
                1
            }
            CHOOSE => {
                let Some(number) = COMMANDS
                    .get()
                    .and_then(|commands| commands.integer(&command, "number"))
                else {
                    return 0;
                };
                let Some(index) = u16::try_from(number - 1).ok() else {
                    return 0;
                };
                if select(crafting, player, index) {
                    command.reply(&format!("Selected crafting recipe {}.", number));
                    1
                } else {
                    command.reply("That recipe no longer matches this crafting grid.");
                    0
                }
            }
            _ => 0,
        }
    }

    fn menu_click(&self, player: Player<'_>, action: &str) {
        let Some((nonce, index)) = action
            .strip_prefix(ACTION)
            .and_then(|value| value.split_once('/'))
        else {
            return;
        };
        let (Ok(nonce), Ok(index)) = (nonce.parse::<u64>(), index.parse::<u16>()) else {
            return;
        };
        let Some(&crafting) = CRAFTING.get() else {
            return;
        };
        let view = {
            let mut views = VIEWS
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            if views
                .get(player.name())
                .is_none_or(|view| view.nonce != nonce)
            {
                return;
            }
            views.remove(player.name())
        };
        let applied = view.is_some_and(|view| {
            view.expires > Instant::now()
                && crafting.menu_context(player) == Some(view.context)
                && available(crafting, player).is_some_and(|choices| {
                    usize::from(index) < choices.matches.len()
                        && fingerprint(&choices) == view.recipes
                })
                && crafting.menu_context(player) == Some(view.context)
                && select(crafting, player, index)
        });
        if !applied {
            player
                .send_message("Recipe choices changed. Reopen the chooser for the current inputs.");
        }
    }
}

moddedmc_api::export_mod!(Polymorph);

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn source_result_is_reported_without_fabricating_recipe_ids() {
        let stack = fastnbt::to_bytes(&SavedItemIdForTest {
            id: "minecraft:stick",
        })
        .unwrap();
        let choice = RecipeMatch {
            result: stack,
            id: None,
            serializer: "minecraft:crafting_shapeless".into(),
        };
        assert_eq!(
            result_label(&choice),
            "minecraft:stick (minecraft:crafting_shapeless)"
        );
    }

    #[test]
    fn result_label_distinguishes_different_stack_counts() {
        let result = fastnbt::to_bytes(&SavedItemCountForTest {
            id: "minecraft:stick",
            count: 4,
        })
        .unwrap();
        let recipe = RecipeMatch {
            result,
            id: Some("test:four_sticks".into()),
            serializer: "minecraft:crafting_shapeless".into(),
        };
        assert_eq!(
            result_label(&recipe),
            "4 x minecraft:stick (test:four_sticks)"
        );
    }

    #[derive(serde::Serialize)]
    struct SavedItemCountForTest<'a> {
        id: &'a str,
        count: i32,
    }

    #[derive(serde::Serialize)]
    struct SavedItemIdForTest<'a> {
        id: &'a str,
    }
}
