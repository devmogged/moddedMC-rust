//! A 3x3 recipe grid of one-item copies: the Pattern Grid's ghost slots, and
//! the mirror of a Crafting Grid's real matrix (see `matrix`). Results come
//! only from the world's recipe manager.

use crate::stack::Stack;
use fastnbt::Value;
use moddedmc_api::{
    Pos,
    content::World,
    crafting::{Crafting, PlacementMatch, RecipeMatch},
};
use std::collections::HashMap;

type Compound = HashMap<String, Value>;
const KEY: &str = "refinedstorage_grid";

#[derive(Clone, Debug, Default)]
pub struct Pattern {
    pub slots: [Option<Stack>; 9],
    pub cursor: usize,
    pub fuzzy: bool,
    selection: Option<RecipeSelection>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct RecipeSelection {
    id: Option<String>,
    serializer: String,
    result: Vec<u8>,
}

impl RecipeSelection {
    fn from_match(recipe: &RecipeMatch) -> Option<Self> {
        if recipe.serializer.is_empty()
            || recipe.serializer.len() > 256
            || recipe
                .id
                .as_ref()
                .is_some_and(|id| id.is_empty() || id.len() > 256)
            || Stack::parse(&recipe.result).is_none()
        {
            return None;
        }
        Some(Self {
            id: recipe.id.clone(),
            serializer: recipe.serializer.clone(),
            result: recipe.result.clone(),
        })
    }

    fn matches(&self, recipe: &RecipeMatch) -> bool {
        if self.id != recipe.id || self.serializer != recipe.serializer {
            return false;
        }
        let (Some(saved), Some(current)) =
            (Stack::parse(&self.result), Stack::parse(&recipe.result))
        else {
            return false;
        };
        saved.same_item(&current) && saved.count == current.count
    }

    fn encode(&self) -> Option<Compound> {
        let result = fastnbt::from_bytes(&self.result).ok()?;
        let mut fields = Compound::from([
            ("serializer".into(), Value::String(self.serializer.clone())),
            ("result".into(), Value::Compound(result)),
        ]);
        if let Some(id) = &self.id {
            fields.insert("id".into(), Value::String(id.clone()));
        }
        Some(fields)
    }

    fn decode(fields: &Compound) -> Option<Self> {
        let (Some(Value::String(serializer)), Some(Value::Compound(result))) =
            (fields.get("serializer"), fields.get("result"))
        else {
            return None;
        };
        let id = match fields.get("id") {
            None => None,
            Some(Value::String(id)) if !id.is_empty() && id.len() <= 256 => Some(id.clone()),
            _ => return None,
        };
        if serializer.is_empty() || serializer.len() > 256 {
            return None;
        }
        let result = fastnbt::to_bytes(result).ok()?;
        Stack::parse(&result)?;
        Some(Self {
            id,
            serializer: serializer.clone(),
            result,
        })
    }
}

impl Pattern {
    /// Resolve the selected live definition, including a non-first conflict
    /// choice. An unnamed built-in can only use the matching first placement.
    pub fn placement(
        &self,
        crafting: Crafting,
        world: World<'_>,
        selected: &RecipeMatch,
    ) -> Option<PlacementMatch> {
        let grid = self.grid();
        let placement = if selected.id.is_some() {
            crafting.match_selected_placement(world, 3, 3, &grid, selected)?
        } else {
            crafting.match_placement(world, 3, 3, &grid)?
        };
        RecipeSelection::from_match(selected)?
            .matches(&placement.recipe)
            .then_some(placement)
    }

    /// Exact remainder NBT in original matrix order. Unknown placement
    /// metadata must not be confused with a successfully empty remainder.
    pub fn placement_remainders(placement: &PlacementMatch) -> Option<[Option<Stack>; 9]> {
        let mut result: [Option<Stack>; 9] = Default::default();
        if placement.cells.len() != result.len() {
            return None;
        }
        for (cell, output) in placement.cells.iter().zip(&mut result) {
            if let Some(raw) = &cell.remainder {
                *output = Some(Stack::parse(raw)?);
            }
        }
        Some(result)
    }

    /// Source ghost-slot click: a held stack writes a one-item copy, an empty hand clears.
    pub fn set(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let ghost = match item {
            None => None,
            Some(item) => match item.with_count(1).and_then(|raw| Stack::parse(&raw)) {
                Some(ghost) => Some(ghost),
                None => return false,
            },
        };
        let Some(cell) = self.slots.get_mut(index) else {
            return false;
        };
        *cell = ghost;
        self.selection = None;
        self.cursor = index + 1;
        true
    }
    pub fn clear(&mut self) {
        self.slots.fill(None);
        self.cursor = 0;
        self.selection = None;
    }
    pub fn grid(&self) -> Vec<Vec<u8>> {
        self.slots
            .iter()
            .map(|slot| slot.as_ref().map_or_else(Vec::new, |item| item.raw.clone()))
            .collect()
    }

    /// Resolve a saved Polymorph choice against the current live recipe list.
    /// A missing/reloaded recipe falls back to the engine's first live match.
    pub fn selected_recipe<'a>(&self, choices: &'a [RecipeMatch]) -> Option<&'a RecipeMatch> {
        self.selection
            .as_ref()
            .and_then(|saved| choices.iter().find(|choice| saved.matches(choice)))
            .or_else(|| choices.first())
    }

    /// Cycle the selected recipe while retaining its identity across restarts
    /// and recipe-list reordering.
    pub fn cycle_recipe(&mut self, choices: &[RecipeMatch]) -> bool {
        if choices.len() < 2 {
            return false;
        }
        let current = self
            .selection
            .as_ref()
            .and_then(|saved| choices.iter().position(|choice| saved.matches(choice)))
            .unwrap_or(0);
        let next = (current + 1) % choices.len();
        let Some(selection) = RecipeSelection::from_match(&choices[next]) else {
            return false;
        };
        self.selection = Some(selection);
        true
    }

    pub fn remember_recipe(&mut self, recipe: &RecipeMatch) -> bool {
        let Some(selection) = RecipeSelection::from_match(recipe) else {
            return false;
        };
        self.selection = Some(selection);
        true
    }

    pub fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let (Some(Value::Int(cursor)), Some(Value::List(entries))) =
            (saved.get("cursor"), saved.get("slots"))
        else {
            return None;
        };
        let cursor = usize::try_from(*cursor).ok()?;
        if cursor > 9 || entries.len() != 9 {
            return None;
        }
        let mut slots: [Option<Stack>; 9] = std::array::from_fn(|_| None);
        for (index, entry) in entries.iter().enumerate() {
            let Value::Compound(fields) = entry else {
                return None;
            };
            if fields.is_empty() {
                continue;
            }
            let stack = Stack::parse(&fastnbt::to_bytes(fields).ok()?)?;
            if stack.count != 1 {
                return None;
            }
            slots[index] = Some(stack);
        }
        let selection = match saved.get("selection") {
            None => None,
            Some(Value::Compound(fields)) => Some(RecipeSelection::decode(fields)?),
            _ => return None,
        };
        let fuzzy = match saved.get("fuzzy") {
            None | Some(Value::Byte(0)) => false,
            Some(Value::Byte(1)) => true,
            _ => return None,
        };
        Some(Self {
            slots,
            cursor,
            fuzzy,
            selection,
        })
    }
    pub fn encode(&self, root: &mut Compound) -> Option<()> {
        if self.cursor > 9 {
            return None;
        }
        let slots = self
            .slots
            .iter()
            .map(|item| {
                let fields = item.as_ref().map_or_else(Compound::new, |stack| {
                    let mut fields = stack.key.clone();
                    fields.insert("count".into(), Value::Int(1));
                    fields
                });
                Value::Compound(fields)
            })
            .collect();
        let mut saved = Compound::from([
            (
                "cursor".into(),
                Value::Int(i32::try_from(self.cursor).ok()?),
            ),
            ("slots".into(), Value::List(slots)),
        ]);
        if let Some(selection) = &self.selection {
            saved.insert("selection".into(), Value::Compound(selection.encode()?));
        }
        if self.fuzzy {
            saved.insert("fuzzy".into(), Value::Byte(1));
        }
        root.insert(KEY.into(), Value::Compound(saved));
        Some(())
    }
}

pub fn load(world: World<'_>, pos: Pos) -> Option<Pattern> {
    let snapshot = world.entity_snapshot(pos)?;
    let root: Compound = fastnbt::from_bytes(&snapshot.nbt).ok()?;
    Pattern::decode(&root)
}
pub fn update(world: World<'_>, pos: Pos, apply: impl FnOnce(&mut Pattern) -> bool) -> bool {
    let Some(snapshot) = world.entity_snapshot(pos) else {
        return false;
    };
    let Ok(mut root) = fastnbt::from_bytes::<Compound>(&snapshot.nbt) else {
        return false;
    };
    let Some(mut pattern) = Pattern::decode(&root) else {
        return false;
    };
    if !apply(&mut pattern) || pattern.encode(&mut root).is_none() {
        return false;
    }
    let Ok(bytes) = fastnbt::to_bytes(&root) else {
        return false;
    };
    world.compare_entity(pos, &snapshot, &bytes)
}
