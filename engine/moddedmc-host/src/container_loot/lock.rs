use std::{cell::Cell, io::Cursor};

use moddedmc_api::abi::{self, Str};
use pumpkin_core::{
    command::{snbt::SnbtParser, string_reader::StringReader},
    data::datapack::DatapackManager,
    entity::EntityBase,
};
use pumpkin_data::{
    data_component::DataComponent,
    data_component_impl::{
        self, AttributeModifiersImpl, BundleContentsImpl, ContainerImpl, CustomDataImpl,
        DamageImpl, DataComponentImpl, EnchantmentsImpl, FireworkExplosionImpl, FireworksImpl,
        JukeboxPlayableImpl, LockImpl, Operation, PotDecorationsImpl, PotionContentsImpl,
        StatusEffectInstance, StoredEnchantmentsImpl, SulfurCubeContentImpl, TrimImpl,
        UseRemainderImpl, VillagerVariantImpl, WritableBookContentImpl, WrittenBookContentImpl,
        slot_from_name,
    },
    item::Item,
    item_stack::ItemStack,
    potion::Potion,
    tag::Taggable,
};
use pumpkin_nbt::{Nbt, deserializer::NbtReadHelperJava, tag::NbtTag};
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
                || LockImpl::read_data(lock).is_some_and(|lock| matcher.item(&lock, &held, 0))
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

    fn exact_component(
        &self,
        name: &str,
        requirement: &NbtTag,
        held: &ItemStack,
        depth: u8,
    ) -> bool {
        let Some(id) = DataComponent::try_from_name(name) else {
            return false;
        };
        if held.is_empty() {
            return false;
        }
        let Some(actual) = held.get_data_component_by_id(id) else {
            return false;
        };
        // Container and bundle decoders currently skip malformed entries.
        // Reject those inputs before comparing, rather than opening a lock
        // whose requested contents were silently discarded.
        if matches!(id, DataComponent::Container | DataComponent::BundleContents) {
            let Some(entries) = requirement.extract_list() else {
                return false;
            };
            let mut slots = std::collections::HashSet::new();
            if !entries.iter().all(|entry| {
                let Some(entry) = entry.extract_compound() else {
                    return false;
                };
                let stack = if id == DataComponent::Container {
                    let Some(slot) = entry
                        .get_int("slot")
                        .and_then(|slot| u8::try_from(slot).ok())
                    else {
                        return false;
                    };
                    if !slots.insert(slot) {
                        return false;
                    }
                    let Some(stack) = entry.get_compound("item") else {
                        return false;
                    };
                    stack
                } else {
                    entry
                };
                ItemStack::read_item_stack(stack).is_some()
            }) {
                return false;
            }
        }
        data_component_impl::read_data(id, requirement)
            .is_some_and(|expected| self.component_equal(actual, expected.as_ref(), depth))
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
                    && DataComponent::try_from_name(name)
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
        .item(&lock, stack, 0)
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
}
