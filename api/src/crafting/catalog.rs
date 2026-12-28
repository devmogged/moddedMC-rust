//! Recipe catalog wire decoding and ordered source receipts.

use super::{
    NativeCraftingCatalogSource, OrderedCraftingCatalogSource, RecipeCatalogEntry,
    RecipeDefinition, RecipeKind, SourcedRecipeCatalogEntry, abi,
};

pub(super) unsafe extern "C" fn collect_definition(
    ctx: *mut std::ffi::c_void,
    key: u64,
    value: abi::Str,
) {
    // SAFETY: the caller lends a local Vec and the host lends the buffer during the call.
    let (recipes, value) = unsafe { (&mut *ctx.cast::<Vec<RecipeCatalogEntry>>(), value.bytes()) };
    if key == 0 {
        let [kind, width, height, cells, id @ ..] = value else {
            return;
        };
        let kind = match kind {
            0 => RecipeKind::Crafting,
            1 => RecipeKind::Smelting,
            2 => RecipeKind::Blasting,
            3 => RecipeKind::Smoking,
            4 => RecipeKind::Smithing,
            _ => return,
        };
        let Ok(id) = std::str::from_utf8(id) else {
            return;
        };
        recipes.push(RecipeCatalogEntry {
            recipe: RecipeDefinition {
                id: id.to_owned(),
                kind,
                shape: (*width != 0 && *height != 0).then_some((*width, *height)),
                ingredients: vec![Some(Vec::new()); usize::from(*cells)],
            },
            output: None,
        });
    } else if key == abi::RECIPE_CATALOG_OUTPUT_KEY {
        if let (Some(recipe), Ok(id)) = (recipes.last_mut(), std::str::from_utf8(value)) {
            recipe.output = Some(id.to_owned());
        }
    } else if let Some(cell) = recipes
        .last_mut()
        .and_then(|entry| entry.recipe.ingredients.get_mut((key - 1) as usize))
    {
        if value.is_empty() {
            *cell = None;
        } else if let (Some(alternatives), Ok(id)) = (cell, std::str::from_utf8(value)) {
            alternatives.push(id.to_owned());
        }
    }
}

use abi::{
    RECIPE_CATALOG_ORDER_MAX_BYTES, RECIPE_CATALOG_ORDER_MAX_ID_BYTES,
    RECIPE_CATALOG_ORDER_MAX_MEMBERS,
};

#[derive(Default)]
pub(super) struct SourcedCatalogCollector {
    entries: Vec<RecipeCatalogEntry>,
    sources: Vec<Option<Vec<u8>>>,
    invalid: bool,
}

pub(super) unsafe extern "C" fn collect_sourced_definition(
    ctx: *mut std::ffi::c_void,
    key: u64,
    value: abi::Str,
) {
    // SAFETY: this collector and the borrowed value live for the synchronous sink call.
    let out = unsafe { &mut *ctx.cast::<SourcedCatalogCollector>() };
    if key == abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY {
        // SAFETY: value remains borrowed only until this synchronous call returns.
        let bytes = unsafe { value.bytes() };
        if let Some(source) = out.sources.last_mut()
            && source.is_none()
            && bytes.len() <= RECIPE_CATALOG_ORDER_MAX_BYTES
        {
            *source = Some(bytes.to_vec());
        } else {
            out.invalid = true;
        }
        return;
    }
    let before = out.entries.len();
    // SAFETY: retain the exact existing catalog decoder for all legacy fields.
    unsafe { collect_definition((&raw mut out.entries).cast(), key, value) };
    if key == 0 {
        if out.entries.len() == before + 1 {
            out.sources.push(None);
        } else {
            out.invalid = true;
        }
    }
}

fn catalog_order_u16(bytes: &mut &[u8]) -> Option<u16> {
    let (head, rest) = bytes.split_at_checked(2)?;
    *bytes = rest;
    Some(u16::from_le_bytes(head.try_into().ok()?))
}

fn decode_ordered_catalog_source(
    entry: &RecipeCatalogEntry,
    bytes: &[u8],
) -> Option<OrderedCraftingCatalogSource> {
    let [1, origin, cells, rest @ ..] = bytes else {
        return None;
    };
    let mut rest = rest;
    let origin = match origin {
        0 => NativeCraftingCatalogSource::Compiled,
        1 => NativeCraftingCatalogSource::Dynamic,
        _ => return None,
    };
    if entry.recipe.kind != RecipeKind::Crafting
        || entry.output.is_none()
        || usize::from(*cells) != entry.recipe.ingredients.len()
        || !(1..=9).contains(cells)
    {
        return None;
    }
    let mut ordered_ingredients = Vec::with_capacity(usize::from(*cells));
    for cell in &entry.recipe.ingredients {
        let count = catalog_order_u16(&mut rest)?;
        if count == u16::MAX {
            cell.as_ref()?;
            ordered_ingredients.push(None);
            continue;
        }
        let count = usize::from(count);
        if cell.is_none() {
            if count != 0 {
                return None;
            }
            ordered_ingredients.push(Some(Vec::new()));
            continue;
        }
        if !(1..=RECIPE_CATALOG_ORDER_MAX_MEMBERS).contains(&count) || cell.as_ref()?.len() != count
        {
            return None;
        }
        let mut ordered = Vec::with_capacity(count);
        for _ in 0..count {
            let len = usize::from(catalog_order_u16(&mut rest)?);
            if !(1..=RECIPE_CATALOG_ORDER_MAX_ID_BYTES).contains(&len) {
                return None;
            }
            let (id, tail) = rest.split_at_checked(len)?;
            rest = tail;
            ordered.push(std::str::from_utf8(id).ok()?.to_owned());
        }
        let mut members = ordered.clone();
        members.sort_unstable();
        if members.windows(2).any(|pair| pair[0] == pair[1]) || Some(&members) != cell.as_ref() {
            return None;
        }
        ordered_ingredients.push(Some(ordered));
    }
    rest.is_empty().then_some(OrderedCraftingCatalogSource {
        origin,
        ordered_ingredients,
    })
}

impl SourcedCatalogCollector {
    pub(super) fn finish(self) -> Option<Vec<SourcedRecipeCatalogEntry>> {
        if self.invalid || self.entries.len() != self.sources.len() {
            return None;
        }
        self.entries
            .into_iter()
            .zip(self.sources)
            .map(|(entry, source)| {
                let source = match source {
                    Some(bytes) => Some(decode_ordered_catalog_source(&entry, &bytes)?),
                    None => None,
                };
                Some(SourcedRecipeCatalogEntry { entry, source })
            })
            .collect()
    }
}

#[cfg(test)]
mod ordered_catalog_tests {
    use super::*;

    fn row() -> RecipeCatalogEntry {
        RecipeCatalogEntry {
            recipe: RecipeDefinition {
                id: "example:ordered".to_owned(),
                kind: RecipeKind::Crafting,
                shape: Some((2, 2)),
                ingredients: vec![
                    Some(vec![
                        "minecraft:charcoal".to_owned(),
                        "minecraft:coal".to_owned(),
                    ]),
                    Some(vec![
                        "minecraft:charcoal".to_owned(),
                        "minecraft:coal".to_owned(),
                    ]),
                    None,
                    Some(vec!["minecraft:coal".to_owned()]),
                ],
            },
            output: Some("minecraft:calcite".to_owned()),
        }
    }

    fn field() -> Vec<u8> {
        let mut bytes = vec![1, 1, 4];
        bytes.extend_from_slice(&2_u16.to_le_bytes());
        for id in ["minecraft:coal", "minecraft:charcoal"] {
            bytes.extend_from_slice(&(u16::try_from(id.len()).unwrap()).to_le_bytes());
            bytes.extend_from_slice(id.as_bytes());
        }
        bytes.extend_from_slice(&u16::MAX.to_le_bytes());
        bytes.extend_from_slice(&0_u16.to_le_bytes());
        bytes.extend_from_slice(&1_u16.to_le_bytes());
        bytes.extend_from_slice(&14_u16.to_le_bytes());
        bytes.extend_from_slice(b"minecraft:coal");
        bytes
    }

    #[test]
    fn preserves_exact_order_unknown_and_empty_cells() {
        let proof = decode_ordered_catalog_source(&row(), &field()).unwrap();
        assert_eq!(proof.origin, NativeCraftingCatalogSource::Dynamic);
        assert_eq!(
            proof.ordered_ingredients,
            vec![
                Some(vec![
                    "minecraft:coal".to_owned(),
                    "minecraft:charcoal".to_owned()
                ]),
                None,
                Some(Vec::new()),
                Some(vec!["minecraft:coal".to_owned()]),
            ],
        );
        let mut invalid = field();
        invalid[0] = 2;
        assert!(decode_ordered_catalog_source(&row(), &invalid).is_none());
        let mut invalid = field();
        invalid.push(0);
        assert!(decode_ordered_catalog_source(&row(), &invalid).is_none());
        let mut changed = row();
        changed.recipe.ingredients[0] = Some(vec!["minecraft:coal".to_owned()]);
        assert!(decode_ordered_catalog_source(&changed, &field()).is_none());
        let mut wrong = row();
        wrong.recipe.kind = RecipeKind::Smelting;
        assert!(decode_ordered_catalog_source(&wrong, &field()).is_none());
    }

    #[test]
    fn old_sink_ignores_extension_and_new_sink_rejects_duplicate_field() {
        let mut legacy = vec![row()];
        let mut sourced = SourcedCatalogCollector {
            entries: vec![row()],
            sources: vec![None],
            invalid: false,
        };
        let bytes = field();
        // SAFETY: these exact collectors and bytes live through both synchronous callbacks.
        unsafe {
            collect_definition(
                (&raw mut legacy).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
            collect_sourced_definition(
                (&raw mut sourced).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
            collect_sourced_definition(
                (&raw mut sourced).cast(),
                abi::RECIPE_CATALOG_ORDERED_SOURCE_KEY,
                abi::Str::new(&bytes),
            );
        }
        assert_eq!(legacy[0].recipe.ingredients, row().recipe.ingredients);
        assert!(sourced.finish().is_none());
        let unextended = SourcedCatalogCollector {
            entries: vec![row()],
            sources: vec![None],
            invalid: false,
        };
        assert!(unextended.finish().unwrap()[0].source.is_none());
    }
}
