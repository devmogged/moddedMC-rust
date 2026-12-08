use std::{collections::HashMap, fs, sync::OnceLock};

use fastnbt::Value;
use moddedmc_api::{
    InterfaceUnavailable, RegistrationError, Registry,
    entities::{self, EntitiesExtension},
    hotbar_placement,
    interaction::{self, InteractionExtension, UseOnBlock, UseResult},
    player_transactions::StackEdit,
    stacks, tags,
};

const TROWEL: &str = "quark:trowel";
const WHITELIST: &str = "quark:trowel_whitelist";
const BLACKLIST: &str = "quark:trowel_blacklist";
const PLACING_SEED: &str = "quark:placing_seed";
const LAST_STACK: &str = "quark:last_stack";
static SETTINGS: OnceLock<Settings> = OnceLock::new();

struct Settings {
    enabled: bool,
    wears: bool,
}

fn settings() -> &'static Settings {
    SETTINGS.get_or_init(|| {
        let path = moddedmc_api::data_dir().join("trowel.json");
        let config = match fs::read_to_string(path) {
            Ok(text) => serde_json::from_str::<serde_json::Value>(&text).unwrap_or_else(|_| {
                moddedmc_api::error("quark: invalid trowel.json; using release defaults");
                serde_json::Value::Null
            }),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => serde_json::Value::Null,
            Err(error) => {
                moddedmc_api::error(&format!(
                    "quark: cannot read trowel.json: {error}; using release defaults"
                ));
                serde_json::Value::Null
            }
        };
        Settings {
            enabled: config
                .get("enabled")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true),
            wears: config
                .get("maxDamage")
                .and_then(serde_json::Value::as_u64)
                .is_some_and(|value| value > 0),
        }
    })
}

pub fn enabled() -> bool {
    settings().enabled
}

type Compound = HashMap<String, Value>;

pub fn require() -> Result<(), InterfaceUnavailable> {
    let interaction = interaction::require()?;
    interaction.require_extension(InteractionExtension::BlockUse)?;
    hotbar_placement::require()?;
    entities::require()?.require_extension(EntitiesExtension::PlayerInventory)?;
    tags::require()?;
    stacks::require()?.require_damage()?;
    Ok(())
}

pub fn register(registry: &mut Registry<'_>) -> Result<(), RegistrationError> {
    if !enabled() {
        return Ok(());
    }
    interaction::require()
        .map_err(|_| RegistrationError::InvalidDefinition)?
        .on_use_on_block(registry, |args| {
            if args.item == TROWEL && place(args).is_some() {
                UseResult::Consume
            } else {
                UseResult::Pass
            }
        })
}

fn place(args: &mut UseOnBlock<'_>) -> Option<()> {
    let player = args.player?;
    let tags = tags::require().ok()?;
    let placement = hotbar_placement::require().ok()?;
    let candidates: Vec<_> = (0..9)
        .filter_map(|slot| {
            let item = player.player_inventory_item(slot)?;
            (tags.contains("item", WHITELIST, &item)
                || (!tags.contains("item", BLACKLIST, &item) && placement.is_block_item(&item)))
            .then_some((slot, item))
        })
        .collect();
    if candidates.is_empty() {
        return None;
    }

    let before = args.stack.read()?;
    let mut hand: Compound = fastnbt::from_bytes(&before).ok()?;
    let custom_data = component_compound(&mut hand)?;
    let seed = match custom_data.get(PLACING_SEED) {
        Some(Value::Long(value)) => *value,
        _ => 0,
    };
    let mut random = JavaRandom::new(seed);
    let next_seed = random.next_long();
    custom_data.insert(PLACING_SEED.to_owned(), Value::Long(next_seed));
    let (slot, item) = &candidates[random.next_index(candidates.len() as u32)];

    let source = player.player_inventory_stack(*slot)?;
    let mut remaining: Compound = fastnbt::from_bytes(&source).ok()?;
    if remaining.get("id") != Some(&Value::String(item.clone())) {
        return None;
    }
    let Some(Value::Int(count)) = remaining.get_mut("count") else {
        return None;
    };
    if !args.creative {
        *count -= 1;
    }
    if *count > 0 {
        custom_data.insert(LAST_STACK.to_owned(), Value::Compound(remaining));
    } else {
        custom_data.remove(LAST_STACK);
    }

    let mut replacement = fastnbt::to_bytes(&hand).ok()?;
    if !args.creative && settings().wears {
        replacement = stacks::require().ok()?.damage(&replacement, 1)?;
    }
    if placement.place(
        args,
        *slot,
        &source,
        StackEdit {
            expected: &before,
            replacement: &replacement,
        },
    ) {
        return Some(());
    }

    // The release advances the seed when a selected block refuses placement.
    let mut hand: Compound = fastnbt::from_bytes(&before).ok()?;
    component_compound(&mut hand)?.insert(PLACING_SEED.to_owned(), Value::Long(next_seed));
    let replacement = fastnbt::to_bytes(&hand).ok()?;
    let _ = args.stack.write(&replacement);
    None
}

fn component_compound(hand: &mut Compound) -> Option<&mut Compound> {
    let Value::Compound(components) = hand
        .entry("components".to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    let Value::Compound(custom_data) = components
        .entry("minecraft:custom_data".to_owned())
        .or_insert_with(|| Value::Compound(Compound::new()))
    else {
        return None;
    };
    Some(custom_data)
}

struct JavaRandom(u64);

impl JavaRandom {
    const MULTIPLIER: u64 = 0x5deece66d;
    const MASK: u64 = (1 << 48) - 1;

    const fn new(seed: i64) -> Self {
        Self((seed.cast_unsigned() ^ Self::MULTIPLIER) & Self::MASK)
    }

    fn next(&mut self, bits: u32) -> u32 {
        self.0 = (self.0.wrapping_mul(Self::MULTIPLIER) + 11) & Self::MASK;
        (self.0 >> (48 - bits)) as u32
    }

    fn next_long(&mut self) -> i64 {
        let high = i64::from(self.next(32).cast_signed()) << 32;
        high.wrapping_add(i64::from(self.next(32).cast_signed()))
    }

    fn next_index(&mut self, bound: u32) -> usize {
        if bound.is_power_of_two() {
            return ((u64::from(self.next(31)) * u64::from(bound)) >> 31) as usize;
        }
        loop {
            let bits = self.next(31);
            let value = bits % bound;
            if bits - value <= i32::MAX.cast_unsigned() - (bound - 1) {
                return value as usize;
            }
        }
    }
}
