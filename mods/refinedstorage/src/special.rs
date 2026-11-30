//! v3.2.1 stonecutter and smithing table patterns (`StonecutterPatternState`,
//! `SmithingTablePatternState`) and the Pattern Grid's inputs for them.

use crate::processing::{decode_slot, encode_slot};
use crate::settings::{self, Compound, Settings};
use crate::stack::Stack;
use fastnbt::Value;
use moddedmc_api::{Pos, content::World};

const KEY: &str = "refinedstorage_pattern_editor";
/// Pattern Grid slots 1 to 17 list the stonecutter's results.
pub const STONECUTTER_RESULTS: u16 = 17;
/// The smithing table's template, base and addition slots.
pub const SMITHING_SLOTS: usize = 3;

/// `PatternType`, in `PatternTypeButton`'s order.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PatternType {
    #[default]
    Crafting,
    Processing,
    Stonecutter,
    SmithingTable,
}

impl PatternType {
    pub fn next(self) -> Self {
        match self {
            Self::Crafting => Self::Processing,
            Self::Processing => Self::Stonecutter,
            Self::Stonecutter => Self::SmithingTable,
            Self::SmithingTable => Self::Crafting,
        }
    }
    /// The block whose recipes the next type encodes, as the toggle's icon.
    pub fn icon(self) -> &'static str {
        match self {
            Self::Crafting => "minecraft:crafting_table",
            Self::Processing => "minecraft:hopper",
            Self::Stonecutter => "minecraft:stonecutter",
            Self::SmithingTable => "minecraft:smithing_table",
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Crafting => "Crafting",
            Self::Processing => "Processing",
            Self::Stonecutter => "Stonecutter",
            Self::SmithingTable => "Smithing Table",
        }
    }
}

fn item(stack: &Stack) -> Option<Value> {
    encode_slot(Some(stack))
}

fn field(fields: &Compound, key: &str) -> Option<Stack> {
    decode_slot(fields.get(key)?)?
}

#[derive(Clone, Debug)]
pub struct StonecutterPattern {
    pub input: Stack,
    pub output: Stack,
}

impl StonecutterPattern {
    pub fn fields(&self) -> Option<Compound> {
        Some(Compound::from([
            ("input".into(), item(&self.input)?),
            ("selectedOutput".into(), item(&self.output)?),
        ]))
    }
    pub fn decode(fields: &Compound) -> Option<Self> {
        Some(Self {
            input: field(fields, "input")?,
            output: field(fields, "selectedOutput")?,
        })
    }
    pub fn same(&self, other: &Self) -> bool {
        self.input.same_item(&other.input)
            && self.output.same_item(&other.output)
            && self.output.count == other.output.count
    }
}

#[derive(Clone, Debug)]
pub struct SmithingPattern {
    pub template: Stack,
    pub base: Stack,
    pub addition: Stack,
    pub result: Stack,
}

impl SmithingPattern {
    pub fn fields(&self) -> Option<Compound> {
        Some(Compound::from([
            ("template".into(), item(&self.template)?),
            ("base".into(), item(&self.base)?),
            ("addition".into(), item(&self.addition)?),
            ("result".into(), item(&self.result)?),
        ]))
    }
    pub fn decode(fields: &Compound) -> Option<Self> {
        Some(Self {
            template: field(fields, "template")?,
            base: field(fields, "base")?,
            addition: field(fields, "addition")?,
            result: field(fields, "result")?,
        })
    }
    pub fn inputs(&self) -> [&Stack; SMITHING_SLOTS] {
        [&self.template, &self.base, &self.addition]
    }
    pub fn same(&self, other: &Self) -> bool {
        self.inputs()
            .iter()
            .zip(other.inputs())
            .all(|(a, b)| a.same_item(b))
            && self.result.same_item(&other.result)
    }
}

/// The Pattern Grid's stonecutter and smithing table inputs and which of
/// crafting, stonecutter or smithing table it encodes. Processing is the
/// processing editor's own switch, which takes precedence.
#[derive(Clone, Debug, Default)]
pub struct Editor {
    pub pattern_type: PatternType,
    pub stonecutter_input: Option<Stack>,
    pub stonecutter_output: Option<Stack>,
    pub smithing: [Option<Stack>; SMITHING_SLOTS],
}

/// A ghost copy of one item, as the source's resource slots hold.
fn ghost(item: Option<&Stack>) -> Option<Option<Stack>> {
    match item {
        None => Some(None),
        Some(item) if item.id == "refinedstorage:pattern" => None,
        Some(item) => Some(Some(Stack::parse(&item.with_count(1)?)?)),
    }
}

impl Editor {
    /// A new input forgets the selected output, as the source's recipe list resets.
    pub fn set_stonecutter_input(&mut self, item: Option<&Stack>) -> bool {
        let Some(input) = ghost(item) else {
            return false;
        };
        self.stonecutter_input = input;
        self.stonecutter_output = None;
        true
    }
    pub fn set_smithing(&mut self, index: usize, item: Option<&Stack>) -> bool {
        let (Some(slot), Some(item)) = (self.smithing.get_mut(index), ghost(item)) else {
            return false;
        };
        *slot = item;
        true
    }
    pub fn clear(&mut self) {
        match self.pattern_type {
            PatternType::Stonecutter => {
                self.stonecutter_input = None;
                self.stonecutter_output = None;
            }
            PatternType::SmithingTable => self.smithing = Default::default(),
            PatternType::Crafting | PatternType::Processing => {}
        }
    }
}

impl Settings for Editor {
    fn decode(root: &Compound) -> Option<Self> {
        let Some(saved) = root.get(KEY) else {
            return Some(Self::default());
        };
        let Value::Compound(saved) = saved else {
            return None;
        };
        let pattern_type = match saved.get("type") {
            None | Some(Value::Byte(0)) => PatternType::Crafting,
            Some(Value::Byte(2)) => PatternType::Stonecutter,
            Some(Value::Byte(3)) => PatternType::SmithingTable,
            _ => return None,
        };
        let slot = |key: &str| saved.get(key).map_or(Some(None), decode_slot);
        Some(Self {
            pattern_type,
            stonecutter_input: slot("stonecutterInput")?,
            stonecutter_output: slot("stonecutterOutput")?,
            smithing: [slot("template")?, slot("base")?, slot("addition")?],
        })
    }
    fn encode(&self, root: &mut Compound) -> Option<()> {
        let pattern_type = match self.pattern_type {
            PatternType::Crafting | PatternType::Processing => 0,
            PatternType::Stonecutter => 2,
            PatternType::SmithingTable => 3,
        };
        let [template, base, addition] = &self.smithing;
        root.insert(
            KEY.into(),
            Value::Compound(Compound::from([
                ("type".into(), Value::Byte(pattern_type)),
                (
                    "stonecutterInput".into(),
                    encode_slot(self.stonecutter_input.as_ref())?,
                ),
                (
                    "stonecutterOutput".into(),
                    encode_slot(self.stonecutter_output.as_ref())?,
                ),
                ("template".into(), encode_slot(template.as_ref())?),
                ("base".into(), encode_slot(base.as_ref())?),
                ("addition".into(), encode_slot(addition.as_ref())?),
            ])),
        );
        Some(())
    }
}

pub fn load(world: World<'_>, site: Pos) -> Option<Editor> {
    settings::load(world, site)
}

pub fn update(world: World<'_>, site: Pos, change: impl FnOnce(&mut Editor) -> bool) -> bool {
    settings::update(world, site, change)
}
