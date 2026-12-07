use std::{cell::Cell, collections::HashSet, io::Cursor};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    command::{snbt::SnbtParser, string_reader::StringReader},
    data::datapack::DatapackManager,
    entity::EntityBase,
};
use pumpkin_data::{
    data_component::DataComponent,
    data_component_impl::{
        self, AttributeModifiersImpl, BundleContentsImpl, ChargedProjectilesImpl, ContainerImpl,
        CustomDataImpl, DamageImpl, DataComponentImpl, EnchantmentsImpl, FireworkExplosionImpl,
        FireworksImpl, JukeboxPlayableImpl, LockImpl, Operation, PotDecorationsImpl,
        PotionContentsImpl, StatusEffectInstance, StoredEnchantmentsImpl, SulfurCubeContentImpl,
        TrimImpl, UseRemainderImpl, VillagerVariantImpl, WritableBookContentImpl,
        WrittenBookContentImpl, slot_from_name,
    },
    item::Item,
    item_stack::ItemStack,
    potion::Potion,
    tag::Taggable,
};
use pumpkin_nbt::{Nbt, compound::NbtCompound, deserializer::NbtReadHelperJava, tag::NbtTag};
use pumpkin_util::text::TextComponent;

pub(super) unsafe extern "C" fn unlocks(raw: abi::EntityRef, locks: Str) -> bool {
    if !(1..=abi::MAX_BLOCK_ENTITY_BYTES).contains(&locks.len) || locks.ptr.is_null() {
        return false;
    }
    // SAFETY: the entity and NBT bytes are supplied for this call.
    let (Some(player), bytes) = (unsafe {
        (
            crate::content::entity(raw).and_then(EntityBase::get_player),
            locks.bytes(),
        )
    }) else {
        return false;
    };
    let mut cursor = Cursor::new(bytes);
    let Ok(locks) = Nbt::read(&mut NbtReadHelperJava::new(&mut cursor)) else {
        return false;
    };
    if cursor.position() != bytes.len() as u64 {
        return false;
    }
    let world = player.world();
    let server = world.server.upgrade();
    let matcher = Matcher {
        datapacks: server
            .as_ref()
            .map(|server| server.datapack_manager.as_ref()),
        budget: Cell::new(8192),
    };
    let held = player.inventory().held_item();
    ["lock", "Lock"].into_iter().all(|key| {
        locks.root_tag.get(key).is_none_or(|lock| {
            matches!(lock, NbtTag::String(key) if key.is_empty())
                || LockImpl::read_data(lock).is_some_and(|lock| matcher.matches(&lock, &held))
        })
    }) && matcher.budget.get() != 0
}

struct Matcher<'a> {
    datapacks: Option<&'a DatapackManager>,
    // Collection predicates can repeatedly evaluate nested item predicates.
    budget: Cell<usize>,
}

fn parse_snbt(text: &str) -> Option<NbtTag> {
    if text.len() > 4096 {
        return None;
    }
    let mut reader = StringReader::new(text);
    let value = SnbtParser::parse_for_commands(&mut reader).ok()?;
    reader.skip_whitespace();
    reader.remaining_part().is_empty().then_some(value)
}

fn fields(tag: &NbtTag, mut test: impl FnMut(&str, &NbtTag) -> bool) -> bool {
    tag.extract_compound()
        .is_some_and(|tag| tag.child_tags.iter().all(|(key, value)| test(key, value)))
}

fn resource_eq(a: &str, b: &str) -> bool {
    a.strip_prefix("minecraft:").unwrap_or(a) == b.strip_prefix("minecraft:").unwrap_or(b)
}

fn integer(tag: &NbtTag) -> Option<i32> {
    tag.extract_int()
        .or_else(|| tag.extract_short().map(i32::from))
        .or_else(|| tag.extract_byte().map(i32::from))
}

fn number(tag: &NbtTag) -> Option<f64> {
    tag.extract_double()
        .or_else(|| tag.extract_float().map(f64::from))
        .or_else(|| integer(tag).map(f64::from))
        .or_else(|| tag.extract_long().map(|value| value as f64))
        .filter(|value| value.is_finite())
}

fn valid_bounds<T: PartialOrd + Copy>(tag: &NbtTag, read: fn(&NbtTag) -> Option<T>) -> bool {
    if read(tag).is_some() {
        return true;
    }
    let Some(bounds) = tag.extract_compound() else {
        return false;
    };
    if !bounds
        .child_tags
        .iter()
        .all(|(name, value)| matches!(name.as_ref(), "min" | "max") && read(value).is_some())
    {
        return false;
    }
    match (
        bounds.get("min").and_then(read),
        bounds.get("max").and_then(read),
    ) {
        (Some(min), Some(max)) => min <= max,
        _ => true,
    }
}

fn resource_id(name: &str) -> bool {
    let (namespace, path) = name.split_once(':').unwrap_or(("minecraft", name));
    !namespace.is_empty()
        && !path.is_empty()
        && namespace
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-".contains(&b))
        && path
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.-/".contains(&b))
}

fn component_id(name: &str) -> Option<DataComponent> {
    DataComponent::try_from_name(name)
        .or_else(|| DataComponent::try_from_name(&format!("minecraft:{name}")))
        .filter(|id| resource_eq(id.to_name(), name))
}

// Validate nested saved stacks before the permissive persistence codecs can
// discard malformed children or replace a malformed count with its default.
fn exact_stack_shape(stack: &NbtCompound, depth: u8, budget: &mut usize) -> bool {
    *budget = budget.saturating_sub(1);
    if depth >= 32 || *budget == 0 {
        return false;
    }
    if !stack.get_string("id").is_some_and(|id| {
        resource_id(id)
            && Item::from_registry_key(id.strip_prefix("minecraft:").unwrap_or(id))
                .is_some_and(|item| item != &Item::AIR)
    }) || !stack
        .get("count")
        .is_none_or(|count| integer(count).is_some_and(|count| (1..=99).contains(&count)))
    {
        return false;
    }
    let Some(components) = stack.get("components") else {
        return true;
    };
    let mut seen = HashSet::new();
    fields(components, |name, value| {
        let removed = name.starts_with('!');
        let name = name.strip_prefix('!').unwrap_or(name);
        component_id(name).is_some_and(|id| {
            id.is_persistent()
                && seen.insert(id)
                && if removed {
                    value
                        .extract_compound()
                        .is_some_and(|c| c.child_tags.is_empty())
                } else {
                    exact_component_shape(id, value, depth + 1, budget)
                }
        })
    })
}

fn exact_component_shape(
    id: DataComponent,
    requirement: &NbtTag,
    depth: u8,
    budget: &mut usize,
) -> bool {
    let stack = |value: &NbtTag, budget: &mut usize| {
        value
            .extract_compound()
            .is_some_and(|stack| exact_stack_shape(stack, depth, budget))
    };
    let template = |value: &NbtTag, budget: &mut usize| {
        value.extract_string().is_some_and(|id| {
            resource_id(id)
                && Item::from_registry_key(id.strip_prefix("minecraft:").unwrap_or(id))
                    .is_some_and(|item| item != &Item::AIR)
        }) || stack(value, budget)
    };
    match id {
        DataComponent::Container => {
            let mut slots = HashSet::new();
            requirement.extract_list().is_some_and(|entries| {
                entries.iter().all(|entry| {
                    entry.extract_compound().is_some_and(|entry| {
                        entry
                            .get_int("slot")
                            .and_then(|slot| u8::try_from(slot).ok())
                            .is_some_and(|slot| slots.insert(slot))
                            && entry.get("item").is_some_and(|item| stack(item, budget))
                    })
                })
            })
        }
        DataComponent::BundleContents | DataComponent::ChargedProjectiles => requirement
            .extract_list()
            .is_some_and(|entries| entries.iter().all(|entry| stack(entry, budget))),
        DataComponent::PotDecorations => fields(requirement, |side, value| {
            matches!(side, "back" | "left" | "right" | "front") && template(value, budget)
        }),
        DataComponent::UseRemainder => template(requirement, budget),
        DataComponent::SulfurCubeContent => stack(requirement, budget),
        _ => depth == 0 || data_component_impl::read_data(id, requirement).is_some(),
    }
}

fn holder_shape(
    tag: &NbtTag,
    valid: impl Fn(&str) -> bool,
    valid_tag: impl Fn(&str) -> bool,
) -> bool {
    match tag {
        NbtTag::String(name) => name.strip_prefix('#').map_or_else(
            || resource_id(name) && valid(name),
            |name| resource_id(name) && valid_tag(name),
        ),
        NbtTag::List(names) => names.iter().all(|name| {
            name.extract_string()
                .is_some_and(|name| resource_id(name) && valid(name))
        }),
        _ => false,
    }
}

fn collection_shape(requirement: &NbtTag, validate: impl Fn(&NbtTag) -> bool) -> bool {
    fields(requirement, |field, value| match field {
        "size" => valid_bounds(value, integer),
        "contains" => value
            .extract_list()
            .is_some_and(|entries| entries.iter().all(&validate)),
        "count" => value.extract_list().is_some_and(|entries| {
            entries.iter().all(|entry| {
                entry.extract_compound().is_some_and(|entry| {
                    entry.child_tags.len() == 2
                        && entry.get("test").is_some_and(&validate)
                        && entry
                            .get("count")
                            .is_some_and(|count| valid_bounds(count, integer))
                })
            })
        }),
        _ => false,
    })
}

fn firework_shape(tag: &NbtTag) -> bool {
    fields(tag, |name, value| match name {
        "shape" => value.extract_string().is_some_and(|name| {
            matches!(
                name,
                "small_ball" | "large_ball" | "star" | "creeper" | "burst"
            )
        }),
        "has_twinkle" | "has_trail" => value.extract_bool().is_some(),
        _ => false,
    })
}

fn potion_shape(value: &NbtTag) -> bool {
    fields(value, |name, v| match name {
        "potions" => holder_shape(
            v,
            |id| Potion::from_name(id.strip_prefix("minecraft:").unwrap_or(id)).is_some(),
            |_| true,
        ),
        "effects" => collection_shape(v, |test| {
            fields(test, |effect, v| {
                resource_id(effect)
                    && fields(v, |name, v| match name {
                        "amplifier" | "duration" => valid_bounds(v, integer),
                        "ambient" | "visible" => v.extract_bool().is_some(),
                        _ => false,
                    })
            })
        }),
        _ => false,
    })
}

fn bounds<T: PartialOrd + Copy>(
    actual: T,
    expected: &NbtTag,
    read: fn(&NbtTag) -> Option<T>,
) -> bool {
    read(expected).map_or_else(
        || {
            fields(expected, |name, value| {
                read(value).is_some_and(|bound| match name {
                    "min" => actual >= bound,
                    "max" => actual <= bound,
                    _ => false,
                })
            })
        },
        |exact| actual == exact,
    )
}

fn collection<T>(items: &[T], requirement: &NbtTag, matches: impl Fn(&T, &NbtTag) -> bool) -> bool {
    fields(requirement, |field, requirement| match field {
        "size" => i32::try_from(items.len()).is_ok_and(|len| bounds(len, requirement, integer)),
        "contains" => requirement.extract_list().is_some_and(|tests| {
            tests
                .iter()
                .all(|test| items.iter().any(|item| matches(item, test)))
        }),
        "count" => requirement.extract_list().is_some_and(|tests| {
            tests.iter().all(|test| {
                test.extract_compound().is_some_and(|entry| {
                    let (Some(test), Some(count)) = (entry.get("test"), entry.get("count")) else {
                        return false;
                    };
                    let matched = items.iter().filter(|item| matches(item, test)).count();
                    i32::try_from(matched).is_ok_and(|matched| bounds(matched, count, integer))
                })
            })
        }),
        _ => false,
    })
}

impl Matcher<'_> {
    fn matches(&self, lock: &LockImpl, held: &ItemStack) -> bool {
        self.validate_item(lock, 0) && self.item(lock, held, 0) && self.budget.get() != 0
    }

    fn validate_item(&self, lock: &LockImpl, depth: u8) -> bool {
        self.budget.set(self.budget.get().saturating_sub(1));
        if depth >= 32 || self.budget.get() == 0 {
            self.budget.set(0);
            return false;
        }
        // Decode the whole predicate before evaluating any branch. In
        // particular, an invalid nested test must not be interpreted as a
        // legitimate non-match by a count:0 collection predicate.
        lock.predicate
            .child_tags
            .iter()
            .all(|(name, value)| match name.as_ref() {
                "items" => holder_shape(
                    value,
                    |id| Item::from_registry_key(id).is_some(),
                    |tag| {
                        self.datapacks
                            .is_some_and(|packs| packs.get_tag("item", tag).is_some())
                            || pumpkin_data::tag::get_tag_values(
                                pumpkin_data::tag::RegistryKey::Item,
                                &if tag.contains(':') {
                                    tag.to_owned()
                                } else {
                                    format!("minecraft:{tag}")
                                },
                            )
                            .is_some()
                    },
                ),
                "count" => valid_bounds(value, integer),
                "components" => fields(value, |name, value| {
                    Self::decode_exact(name, value).is_some()
                }),
                "predicates" => fields(value, |name, value| {
                    self.validate_component(name, value, depth)
                }),
                _ => false,
            })
    }

    fn validate_component(&self, name: &str, value: &NbtTag, depth: u8) -> bool {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        let holders = |value: &NbtTag| holder_shape(value, |_| true, |_| true);
        match name {
            "custom_data" => {
                value.extract_compound().is_some()
                    || value
                        .extract_string()
                        .and_then(parse_snbt)
                        .is_some_and(|v| v.extract_compound().is_some())
            }
            "damage" => fields(value, |name, v| {
                matches!(name, "damage" | "durability") && valid_bounds(v, integer)
            }),
            "container" | "bundle_contents" => fields(value, |name, v| {
                name == "items"
                    && collection_shape(v, |test| {
                        let Some(predicate) = test.extract_compound() else {
                            return false;
                        };
                        self.validate_item(
                            &LockImpl {
                                predicate: predicate.clone(),
                            },
                            depth + 1,
                        )
                    })
            }),
            "enchantments" | "stored_enchantments" => value.extract_list().is_some_and(|entries| {
                entries.iter().all(|test| {
                    fields(test, |name, value| match name {
                        "levels" => valid_bounds(value, integer),
                        "enchantments" => holder_shape(
                            value,
                            |id| pumpkin_data::enchantment::Enchantment::from_name(id).is_some(),
                            |_| true,
                        ),
                        _ => false,
                    })
                })
            }),
            "firework_explosion" => firework_shape(value),
            "fireworks" => fields(value, |name, v| match name {
                "flight_duration" => valid_bounds(v, integer),
                "explosions" => collection_shape(v, firework_shape),
                _ => false,
            }),
            "writable_book_content" => fields(value, |name, v| {
                name == "pages" && collection_shape(v, |page| page.extract_string().is_some())
            }),
            "written_book_content" => fields(value, |name, v| match name {
                "pages" => collection_shape(v, |page| {
                    matches!(
                        page,
                        NbtTag::String(_) | NbtTag::Compound(_) | NbtTag::List(_)
                    )
                }),
                "author" | "title" => v.extract_string().is_some(),
                "generation" => valid_bounds(v, integer),
                "resolved" => v.extract_bool().is_some(),
                _ => false,
            }),
            "attribute_modifiers" => fields(value, |name, v| {
                name == "modifiers"
                    && collection_shape(v, |test| {
                        fields(test, |name, v| match name {
                            "attribute" => holders(v),
                            "id" => v.extract_string().is_some_and(resource_id),
                            "amount" => valid_bounds(v, number),
                            "operation" => {
                                v.extract_string().and_then(Operation::from_name).is_some()
                            }
                            "slot" => v.extract_string().and_then(slot_from_name).is_some(),
                            _ => false,
                        })
                    })
            }),
            "trim" => fields(value, |name, v| {
                matches!(name, "material" | "pattern") && holders(v)
            }),
            "jukebox_playable" => fields(value, |name, v| name == "song" && holders(v)),
            "villager/variant" => holders(value),
            "potion_contents" => potion_shape(value),
            _ => {
                value
                    .extract_compound()
                    .is_some_and(|c| c.child_tags.is_empty())
                    && component_id(name).is_some()
            }
        }
    }

    fn holders(
        &self,
        category: &str,
        id: &str,
        requirement: &NbtTag,
        native_tag: impl Fn(&str) -> bool,
    ) -> bool {
        match requirement {
            NbtTag::String(name) => name.strip_prefix('#').map_or_else(
                || resource_eq(name, id),
                |tag| {
                    self.datapacks
                        .filter(|packs| packs.get_tag(category, tag).is_some())
                        .map_or_else(
                            || native_tag(tag),
                            |packs| packs.is_in_tag(category, tag, id),
                        )
                },
            ),
            NbtTag::List(names) => {
                names
                    .iter()
                    .all(|name| name.extract_string().is_some_and(|s| !s.starts_with('#')))
                    && names.iter().any(|name| {
                        name.extract_string()
                            .is_some_and(|name| resource_eq(name, id))
                    })
            }
            _ => false,
        }
    }

    fn item(&self, lock: &LockImpl, held: &ItemStack, depth: u8) -> bool {
        self.budget.set(self.budget.get().saturating_sub(1));
        if depth >= 32 || self.budget.get() == 0 {
            self.budget.set(0);
            return false;
        }
        let count = if held.is_empty() {
            0
        } else {
            i32::from(held.item_count)
        };
        lock.predicate
            .child_tags
            .iter()
            .all(|(name, value)| match name.as_ref() {
                "items" => {
                    let item = if held.is_empty() {
                        &Item::AIR
                    } else {
                        held.item
                    };
                    self.holders("item", item.registry_key(), value, |tag| {
                        item.is_tagged_with(tag) == Some(true)
                    })
                }
                "count" => bounds(count, value, integer),
                "components" => fields(value, |name, value| {
                    self.exact_component(name, value, held, depth)
                }),
                "predicates" => fields(value, |name, value| {
                    self.component(name, value, held, depth)
                }),
                _ => false,
            })
    }

    fn decode_exact(name: &str, requirement: &NbtTag) -> Option<Box<dyn DataComponentImpl>> {
        let id = component_id(name)?;
        if !id.is_persistent() || !exact_component_shape(id, requirement, 0, &mut 8192) {
            return None;
        }
        data_component_impl::read_data(id, requirement)
    }

    fn exact_component(
        &self,
        name: &str,
        requirement: &NbtTag,
        held: &ItemStack,
        depth: u8,
    ) -> bool {
        if held.is_empty() {
            return false;
        }
        let Some(expected) = Self::decode_exact(name, requirement) else {
            return false;
        };
        held.get_data_component_by_id(expected.get_self_enum())
            .is_some_and(|actual| self.component_equal(actual, expected.as_ref(), depth))
    }

    fn stack_equal(&self, a: &ItemStack, b: &ItemStack, depth: u8) -> bool {
        self.budget.set(self.budget.get().saturating_sub(1));
        if depth >= 32 || self.budget.get() == 0 {
            self.budget.set(0);
            return false;
        }
        if a.is_empty() || b.is_empty() {
            return a.is_empty() && b.is_empty();
        }
        if a.item != b.item || a.item_count != b.item_count {
            return false;
        }
        // Compare the effective component map, not the patch representation:
        // explicitly setting a prototype value does not change the item.
        a.item
            .components
            .iter()
            .map(|(id, _)| *id)
            .chain(a.patch.iter().map(|(id, _)| *id))
            .chain(b.patch.iter().map(|(id, _)| *id))
            .all(|id| {
                match (
                    a.get_data_component_by_id(id),
                    b.get_data_component_by_id(id),
                ) {
                    (None, None) => true,
                    (Some(a), Some(b)) => self.component_equal(a, b, depth),
                    _ => false,
                }
            })
    }

    fn component_equal(
        &self,
        a: &dyn DataComponentImpl,
        b: &dyn DataComponentImpl,
        depth: u8,
    ) -> bool {
        if a.get_self_enum() != b.get_self_enum() {
            return false;
        }
        let equal_stack = |a: &ItemStack, b: &ItemStack| self.stack_equal(a, b, depth + 1);
        let optional = |a: &Option<ItemStack>, b: &Option<ItemStack>| match (a, b) {
            (None, None) => true,
            (Some(a), Some(b)) => equal_stack(a, b),
            _ => false,
        };
        match a.get_self_enum() {
            DataComponent::Enchantments | DataComponent::StoredEnchantments => {
                // The Java component is an unordered holder-to-level map.
                a.write_data() == b.write_data()
            }
            DataComponent::ChargedProjectiles => {
                let a = &data_component_impl::get::<ChargedProjectilesImpl>(a).projectiles;
                let b = &data_component_impl::get::<ChargedProjectilesImpl>(b).projectiles;
                a.len() == b.len()
                    && a.iter().zip(b).all(|(a, b)| {
                        ItemStack::read_item_stack(a)
                            .zip(ItemStack::read_item_stack(b))
                            .is_some_and(|(a, b)| equal_stack(&a, &b))
                    })
            }
            DataComponent::Container => {
                let a = &data_component_impl::get::<ContainerImpl>(a).items;
                let b = &data_component_impl::get::<ContainerImpl>(b).items;
                a.len() == b.len()
                    && a.iter().all(|(slot, stack)| {
                        b.iter()
                            .find(|(other, _)| slot == other)
                            .is_some_and(|(_, other)| equal_stack(stack, other))
                    })
            }
            DataComponent::BundleContents => {
                let a = &data_component_impl::get::<BundleContentsImpl>(a).items;
                let b = &data_component_impl::get::<BundleContentsImpl>(b).items;
                a.len() == b.len() && a.iter().zip(b).all(|(a, b)| equal_stack(a, b))
            }
            DataComponent::UseRemainder => optional(
                &data_component_impl::get::<UseRemainderImpl>(a).remainder,
                &data_component_impl::get::<UseRemainderImpl>(b).remainder,
            ),
            DataComponent::SulfurCubeContent => equal_stack(
                &data_component_impl::get::<SulfurCubeContentImpl>(a).item,
                &data_component_impl::get::<SulfurCubeContentImpl>(b).item,
            ),
            DataComponent::PotDecorations => {
                let a = data_component_impl::get::<PotDecorationsImpl>(a);
                let b = data_component_impl::get::<PotDecorationsImpl>(b);
                optional(&a.back, &b.back)
                    && optional(&a.left, &b.left)
                    && optional(&a.right, &b.right)
                    && optional(&a.front, &b.front)
            }
            _ => a.equal(b),
        }
    }

    fn component(&self, name: &str, requirement: &NbtTag, held: &ItemStack, depth: u8) -> bool {
        let name = name.strip_prefix("minecraft:").unwrap_or(name);
        if name == "custom_data" {
            let parsed = requirement.extract_string().and_then(parse_snbt);
            let Some(requirement) = parsed.as_ref().unwrap_or(requirement).extract_compound()
            else {
                return false;
            };
            // NbtPredicate uses CustomData.EMPTY when the component is missing,
            // unlike SingleComponentItemPredicate which requires presence.
            return (!held.is_empty())
                .then(|| held.get_data_component::<CustomDataImpl>())
                .flatten()
                .map_or(requirement.child_tags.is_empty(), |data| {
                    pumpkin_core::world::loot::matches_nbt_compound(requirement, &data.data)
                });
        }
        if held.is_empty() {
            return false;
        }
        let nested = |item: &ItemStack, predicate: &NbtTag| {
            LockImpl::read_data(predicate).is_some_and(|lock| self.item(&lock, item, depth + 1))
        };
        match name {
            "enchantments" => held
                .get_data_component::<EnchantmentsImpl>()
                .is_some_and(|actual| self.enchantments(requirement, &actual.enchantment)),
            "stored_enchantments" => held
                .get_data_component::<StoredEnchantmentsImpl>()
                .is_some_and(|actual| self.enchantments(requirement, &actual.enchantment)),
            "damage" => held
                .get_data_component::<DamageImpl>()
                .is_some_and(|value| {
                    let damage = value.damage;
                    let maximum = held.get_max_damage().unwrap_or_default();
                    fields(requirement, |name, value| match name {
                        "damage" => bounds(damage, value, integer),
                        "durability" => bounds(maximum.saturating_sub(damage), value, integer),
                        _ => false,
                    })
                }),
            "bundle_contents" => {
                held.get_data_component::<BundleContentsImpl>()
                    .is_some_and(|bundle| {
                        fields(requirement, |key, value| {
                            key == "items" && collection(&bundle.items, value, nested)
                        })
                    })
            }
            "container" => held
                .get_data_component::<ContainerImpl>()
                .is_some_and(|container| {
                    let items: Vec<_> = container
                        .items
                        .iter()
                        .map(|(_, item)| item)
                        .filter(|item| !item.is_empty())
                        .collect();
                    fields(requirement, |key, value| {
                        key == "items"
                            && collection(&items, value, |item, predicate| nested(item, predicate))
                    })
                }),
            "firework_explosion"
            | "fireworks"
            | "writable_book_content"
            | "written_book_content"
            | "attribute_modifiers"
            | "trim"
            | "jukebox_playable" => self.structured_component(name, requirement, held),
            "villager/variant" => held
                .get_data_component::<VillagerVariantImpl>()
                .is_some_and(|variant| {
                    self.holders("villager_type", &variant.value, requirement, |_| false)
                }),
            "potion_contents" => held
                .get_data_component::<PotionContentsImpl>()
                .is_some_and(|actual| self.potion(actual, requirement)),
            _ => {
                requirement
                    .extract_compound()
                    .is_some_and(|tag| tag.child_tags.is_empty())
                    && component_id(name)
                        .is_some_and(|component| held.get_data_component_by_id(component).is_some())
            }
        }
    }

    fn structured_component(&self, name: &str, requirement: &NbtTag, held: &ItemStack) -> bool {
        match name {
            "firework_explosion" => held
                .get_data_component::<FireworkExplosionImpl>()
                .is_some_and(|actual| firework(actual, requirement)),
            "fireworks" => held
                .get_data_component::<FireworksImpl>()
                .is_some_and(|actual| {
                    fields(requirement, |key, value| match key {
                        "flight_duration" => bounds(actual.flight_duration, value, integer),
                        "explosions" => collection(&actual.explosions, value, firework),
                        _ => false,
                    })
                }),
            "writable_book_content" => held
                .get_data_component::<WritableBookContentImpl>()
                .is_some_and(|book| {
                    fields(requirement, |key, value| {
                        key == "pages"
                            && collection(&book.pages, value, |page, test| {
                                test.extract_string() == Some(page.as_str())
                            })
                    })
                }),
            "written_book_content" => held
                .get_data_component::<WrittenBookContentImpl>()
                .is_some_and(|book| {
                    fields(requirement, |key, value| match key {
                        "pages" => collection(&book.pages, value, |page, test| {
                            matches!(
                                test,
                                NbtTag::String(_) | NbtTag::Compound(_) | NbtTag::List(_)
                            ) && TextComponent::from_nbt(test) == *page
                        }),
                        "author" => value.extract_string() == Some(book.author.as_str()),
                        "title" => value.extract_string() == Some(book.title.as_str()),
                        "generation" => bounds(book.generation, value, integer),
                        "resolved" => value.extract_bool() == Some(book.resolved),
                        _ => false,
                    })
                }),
            "attribute_modifiers" => held
                .get_data_component::<AttributeModifiersImpl>()
                .is_some_and(|actual| {
                    fields(requirement, |key, value| {
                        key == "modifiers"
                            && collection(&actual.attribute_modifiers, value, |modifier, test| {
                                fields(test, |key, value| match key {
                                    "attribute" => self.holders(
                                        "attribute",
                                        modifier.r#type.name,
                                        value,
                                        |_| false,
                                    ),
                                    "id" => value
                                        .extract_string()
                                        .is_some_and(|id| resource_eq(id, &modifier.id)),
                                    "amount" => bounds(modifier.amount, value, number),
                                    "operation" => {
                                        value.extract_string().and_then(Operation::from_name)
                                            == Some(modifier.operation)
                                    }
                                    "slot" => {
                                        value.extract_string().and_then(slot_from_name).as_ref()
                                            == Some(&modifier.slot)
                                    }
                                    _ => false,
                                })
                            })
                    })
                }),
            "trim" => held.get_data_component::<TrimImpl>().is_some_and(|trim| {
                fields(requirement, |key, value| {
                    let (category, actual) = match key {
                        "material" => ("trim_material", &trim.material),
                        "pattern" => ("trim_pattern", &trim.pattern),
                        _ => return false,
                    };
                    actual
                        .extract_string()
                        .is_some_and(|id| self.holders(category, id, value, |_| false))
                })
            }),
            "jukebox_playable" => held
                .get_data_component::<JukeboxPlayableImpl>()
                .is_some_and(|song| {
                    fields(requirement, |key, value| {
                        let id = match song {
                            JukeboxPlayableImpl::Named(id) => *id,
                            JukeboxPlayableImpl::DynamicNamed(id) => id,
                            JukeboxPlayableImpl::Inline { .. } => return false,
                        };
                        key == "song" && self.holders("jukebox_song", id, value, |_| false)
                    })
                }),
            _ => false,
        }
    }

    fn enchantments(
        &self,
        requirement: &NbtTag,
        entries: &[(&pumpkin_data::enchantment::Enchantment, i32)],
    ) -> bool {
        let matches = |requirement: &NbtTag| {
            entries.iter().any(|(enchantment, level)| {
                *level != 0
                    && fields(requirement, |key, value| match key {
                        "levels" => bounds(*level, value, integer),
                        "enchantments" => {
                            self.holders("enchantment", enchantment.registry_key(), value, |tag| {
                                enchantment.is_tagged_with(tag) == Some(true)
                            })
                        }
                        _ => false,
                    })
            })
        };
        match requirement {
            NbtTag::List(requirements) => requirements.iter().all(matches),
            _ => false,
        }
    }

    fn potion(&self, contents: &PotionContentsImpl, requirement: &NbtTag) -> bool {
        let potion = contents
            .potion_id
            .and_then(|id| Potion::from_id(u8::try_from(id).ok()?));
        fields(requirement, |key, value| match key {
            "potions" => potion.is_some_and(|potion| {
                self.holders("potion", potion.name, value, |tag| {
                    pumpkin_data::tag::get_tag_values(pumpkin_data::tag::RegistryKey::Potion, tag)
                        .is_some_and(|ids| ids.iter().any(|id| resource_eq(id, potion.name)))
                })
            }),
            "effects" => {
                let mut effects = Vec::new();
                if let Some(potion) = potion {
                    effects.extend(potion.effects.iter().map(|effect| StatusEffectInstance {
                        effect_id: effect.effect_type.minecraft_name.into(),
                        amplifier: i32::from(effect.amplifier),
                        duration: effect.duration,
                        ambient: effect.ambient,
                        show_particles: effect.show_particles,
                        show_icon: effect.show_icon,
                    }));
                }
                effects.extend_from_slice(&contents.custom_effects);
                collection(&effects, value, |effect, test| {
                    test.extract_compound().is_some_and(|test| {
                        test.child_tags
                            .iter()
                            .find(|(id, _)| resource_eq(id, &effect.effect_id))
                            .is_some_and(|(_, test)| {
                                fields(test, |key, value| match key {
                                    "amplifier" => bounds(effect.amplifier, value, integer),
                                    "duration" => bounds(effect.duration, value, integer),
                                    "ambient" => value.extract_bool() == Some(effect.ambient),
                                    "visible" => {
                                        value.extract_bool() == Some(effect.show_particles)
                                    }
                                    _ => false,
                                })
                            })
                    })
                })
            }
            _ => false,
        })
    }
}

fn firework(actual: &FireworkExplosionImpl, requirement: &NbtTag) -> bool {
    fields(requirement, |key, value| match key {
        "shape" => value.extract_string() == Some(actual.shape.to_name()),
        "has_twinkle" => value.extract_bool() == Some(actual.has_twinkle),
        "has_trail" => value.extract_bool() == Some(actual.has_trail),
        _ => false,
    })
}

#[cfg(test)]
#[expect(
    clippy::unwrap_used,
    reason = "literal SNBT test fixtures must be valid"
)]
mod tests {
    use super::*;

    fn matches(stack: &ItemStack, predicate: &str) -> bool {
        let Some(lock) = LockImpl::read_data(&parse_snbt(predicate).unwrap()) else {
            return false;
        };
        Matcher {
            datapacks: None,
            budget: Cell::new(8192),
        }
        .matches(&lock, stack)
    }

    #[test]
    fn checks_nested_bundle_contents_counts_and_exact_stack_size() {
        let mut bundle = ItemStack::new(1, &Item::BUNDLE);
        bundle.set_data_component(BundleContentsImpl {
            items: vec![
                ItemStack::new(2, &Item::EMERALD),
                ItemStack::new(1, &Item::DIAMOND),
            ],
            selected_item: -1,
        });
        assert!(matches(
            &bundle,
            r#"{predicates:{bundle_contents:{items:{
            contains:[{items:"minecraft:emerald",count:2}],
            count:[{test:{items:"diamond"},count:1}],size:2
        }}}}"#
        ));
        assert!(!matches(
            &bundle,
            r#"{predicates:{bundle_contents:{items:{
            contains:[{items:"minecraft:emerald",count:1}]
        }}}}"#
        ));
        assert!(!matches(
            &bundle,
            r#"{predicates:{bundle_contents:{items:{
            count:[{test:{items:"diamond"},count:2}]
        }}}}"#
        ));
    }

    #[test]
    fn checks_firework_shape_flight_and_presence() {
        use pumpkin_data::data_component_impl::FireworkExplosionShape;
        let mut rocket = ItemStack::new(1, &Item::FIREWORK_ROCKET);
        rocket.set_data_component(FireworksImpl::new(
            3,
            vec![FireworkExplosionImpl::new(
                FireworkExplosionShape::Star,
                vec![0x123456],
                Vec::new(),
                true,
                false,
            )],
        ));
        assert!(matches(
            &rocket,
            r#"{predicates:{fireworks:{
            flight_duration:{min:2,max:3},
            explosions:{contains:[{shape:"star",has_trail:true}],size:1}
        },max_stack_size:{}}}"#
        ));
        assert!(!matches(
            &rocket,
            r#"{predicates:{fireworks:{
            explosions:{contains:[{shape:"star",has_twinkle:true}]}
        }}}"#
        ));
        assert!(!matches(&rocket, "{predicates:{unknown:{}}}"));
        assert!(!matches(&rocket, "{predicates:{custom_name:{}}}"));
    }

    #[test]
    fn handles_registry_ids_and_raw_book_pages() {
        let disc = ItemStack::new(1, &Item::MUSIC_DISC_PRECIPICE);
        assert!(matches(
            &disc,
            r#"{predicates:{jukebox_playable:{song:["minecraft:precipice","minecraft:cat"]}}}"#
        ));
        assert!(!matches(
            &disc,
            r#"{predicates:{jukebox_playable:{song:"minecraft:cat"}}}"#
        ));
        let mut book = ItemStack::new(1, &Item::WRITABLE_BOOK);
        book.set_data_component(WritableBookContentImpl {
            pages: vec!["key".into()],
        });
        assert!(matches(
            &book,
            r#"{predicates:{writable_book_content:{pages:{contains:["key"]}}}}"#
        ));
        assert!(!matches(
            &book,
            r#"{predicates:{writable_book_content:{pages:{contains:["KEY"]}}}}"#
        ));
    }

    #[test]
    fn damage_requires_the_component_and_defaults_only_max_damage() {
        let mut sword = ItemStack::new(1, &Item::DIAMOND_SWORD);
        sword.set_data_component(DamageImpl { damage: 7 });
        assert!(matches(&sword, "{predicates:{damage:{damage:7}}}"));
        assert!(!matches(&sword, "{predicates:{damage:{damage:8}}}"));
        sword.remove_data_component(DataComponent::Damage);
        assert!(!matches(&sword, "{predicates:{damage:{damage:0}}}"));

        let mut stick = ItemStack::new(1, &Item::STICK);
        stick.set_data_component(DamageImpl { damage: 2 });
        assert!(matches(
            &stick,
            "{predicates:{damage:{damage:2,durability:-2}}}"
        ));
    }

    #[test]
    fn empty_hand_and_missing_custom_data_follow_vanilla_defaults() {
        let stick = ItemStack::new(1, &Item::STICK);
        assert!(matches(
            ItemStack::EMPTY,
            "{items:'minecraft:air',count:0,predicates:{custom_data:{}}}"
        ));
        assert!(!matches(ItemStack::EMPTY, "{items:'minecraft:stick'}"));
        assert!(matches(&stick, "{predicates:{custom_data:{}}}"));
        assert!(!matches(&stick, "{predicates:{custom_data:{key:1}}}"));
        assert!(!matches(&stick, "{components:{custom_data:{}}}"));
    }

    #[test]
    fn exact_container_components_compare_slots_and_effective_nested_components() {
        let mut box_stack = ItemStack::new(1, &Item::SHULKER_BOX);
        let mut stick = ItemStack::new(2, &Item::STICK);
        stick.set_data_component(pumpkin_data::data_component_impl::MaxStackSizeImpl { size: 64 });
        box_stack.set_data_component(ContainerImpl {
            items: vec![(4, stick), (1, ItemStack::new(1, &Item::DIAMOND))],
        });
        assert!(matches(
            &box_stack,
            r#"{components:{container:[
            {slot:1,item:{id:"minecraft:diamond"}},
            {slot:4,item:{id:"minecraft:stick",count:2}}
        ]}}"#
        ));
        assert!(!matches(
            &box_stack,
            r#"{components:{container:[
            {slot:1,item:{id:"minecraft:diamond"}},
            {slot:4,item:{id:"minecraft:stick",count:1}}
        ]}}"#
        ));
        assert!(!matches(
            &box_stack,
            r#"{components:{container:[
            {slot:1,item:{id:"minecraft:diamond"}},
            {slot:4,item:{id:"minecraft:stick",count:2}},
            {slot:5,item:{id:"invalid:unknown"}}
        ]}}"#
        ));
    }

    #[test]
    fn exact_nested_components_reject_discarded_malformed_stack_data() {
        let mut bundle = ItemStack::new(1, &Item::BUNDLE);
        let mut nested = ItemStack::new(1, &Item::SHULKER_BOX);
        nested.set_data_component(ContainerImpl { items: vec![] });
        bundle.set_data_component(BundleContentsImpl::new(vec![nested]));
        assert!(matches(
            &bundle,
            r#"{components:{bundle_contents:[{id:"minecraft:shulker_box",components:{container:[]}}]}}"#
        ));
        for malformed in [
            r#"{components:{bundle_contents:[{id:"minecraft:shulker_box",count:"one",components:{container:[]}}]}}"#,
            r#"{components:{bundle_contents:[{id:"minecraft:shulker_box",components:{container:[{slot:0,item:{id:"invalid:unknown"}}]}}]}}"#,
            r#"{components:{bundle_contents:[{id:"minecraft:shulker_box",components:{container:[],"minecraft:container":[]}}]}}"#,
            r#"{components:{bundle_contents:[{id:"minecraft:shulker_box",components:{container:[],map_post_processing:"scale"}}]}}"#,
        ] {
            assert!(!matches(&bundle, malformed));
        }
        let mut plain = ItemStack::new(1, &Item::BUNDLE);
        plain.set_data_component(BundleContentsImpl::new(vec![ItemStack::new(
            1,
            &Item::STICK,
        )]));
        assert!(!matches(
            &plain,
            r#"{components:{bundle_contents:[{id:"minecraft:stick",components:"invalid"}]}}"#
        ));
        let mut empty = ItemStack::new(1, &Item::BUNDLE);
        empty.set_data_component(BundleContentsImpl::EMPTY);
        assert!(!matches(
            &empty,
            r#"{components:{bundle_contents:[{id:"minecraft:stick",components:{damage:"invalid"}}]}}"#
        ));
    }

    #[test]
    fn malformed_nested_tests_cannot_satisfy_a_zero_count() {
        let mut bundle = ItemStack::new(1, &Item::BUNDLE);
        bundle.set_data_component(BundleContentsImpl::new(vec![ItemStack::new(
            1,
            &Item::STICK,
        )]));
        assert!(matches(
            &bundle,
            r#"{predicates:{bundle_contents:{items:{
            count:[{test:{items:"minecraft:diamond"},count:0}]
        }}}}"#
        ));
        for malformed in [
            r#"{predicates:{bundle_contents:{items:{count:[{test:{items:"nope:missing"},count:0}]}}}}"#,
            "{predicates:{bundle_contents:{items:{count:[{test:{predicates:{missing:{}}},count:0}]}}}}",
            "{predicates:{bundle_contents:{items:{count:[{test:{count:{min:5,max:1}},count:0}]}}}}",
            r#"{predicates:{bundle_contents:{items:{count:[{test:{predicates:{damage:{damage:"bad"}}},count:0}]}}}}"#,
        ] {
            assert!(!matches(&bundle, malformed));
        }
        bundle.set_data_component(BundleContentsImpl::EMPTY);
        assert!(!matches(
            &bundle,
            "{predicates:{bundle_contents:{items:{count:[{test:{predicates:{missing:{}}},count:0}]}}}}"
        ));
    }

    #[test]
    fn exact_map_decorations_compare_normalized_entries_and_reject_invalid_types() {
        use pumpkin_data::data_component_impl::MapDecorationsImpl;
        let mut map = ItemStack::new(1, &Item::FILLED_MAP);
        let decoration = r#"{target:{type:"minecraft:mansion",x:12.5d,z:-30d,rotation:90f}}"#;
        let data = parse_snbt(decoration).unwrap();
        map.set_data_component(MapDecorationsImpl::read_data(&data).unwrap());
        assert!(matches(
            &map,
            r#"{components:{map_decorations:{target:{rotation:90,z:-30,x:12.5d,type:"mansion"}}}}"#
        ));
        assert!(!matches(
            &map,
            r#"{components:{map_decorations:{target:{type:"minecraft:mansion",x:13d,z:-30d,rotation:90f}}}}"#
        ));
        assert!(!matches(
            &map,
            r#"{components:{map_decorations:{target:{type:"unknown:mansion",x:12.5d,z:-30d,rotation:90f}}}}"#
        ));
        assert!(!matches(&map, "{components:{map_decorations:{}}}"));
    }

    #[test]
    fn exact_enchantment_maps_are_unordered_and_projectiles_use_stack_values() {
        use pumpkin_data::enchantment::Enchantment;
        let mut sword = ItemStack::new(1, &Item::DIAMOND_SWORD);
        sword.set_data_component(EnchantmentsImpl {
            enchantment: std::borrow::Cow::Owned(vec![
                (&Enchantment::SHARPNESS, 3),
                (&Enchantment::UNBREAKING, 2),
            ]),
        });
        assert!(matches(
            &sword,
            r#"{components:{enchantments:{"minecraft:unbreaking":2,"minecraft:sharpness":3}}}"#
        ));
        assert!(!matches(
            &sword,
            r#"{components:{enchantments:{"minecraft:unbreaking":2,"minecraft:sharpness":4}}}"#
        ));
        let mut crossbow = ItemStack::new(1, &Item::CROSSBOW);
        let arrow = ItemStack::new(1, &Item::ARROW).to_nbt().unwrap();
        crossbow.set_data_component(ChargedProjectilesImpl {
            projectiles: vec![arrow],
        });
        assert!(matches(
            &crossbow,
            r#"{components:{charged_projectiles:[{id:"minecraft:arrow"}]}}"#
        ));
        assert!(!matches(
            &crossbow,
            r#"{components:{charged_projectiles:[{id:"minecraft:arrow",count:2}]}}"#
        ));
    }
}
