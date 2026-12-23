//! Settle the accepted prefix of a native crafting-take gesture once.

use super::{
    Edit, Image, MenuSave, Player, Target, Transfer, TransferEdit, Uuid, World,
    apply_archive_slot_edits, commit_with_publications, complete_archive, give_batch,
    menu_checkpoint, native_cursor_credit, player_drop, prepare, same, saved_data, sync_slot_edits,
};
use moddedmc_api::abi::MAX_PROJECTILE_BATCH;
use pumpkin_core::data::player_server::ServerPlayerData;
use pumpkin_data::item_stack::ItemStack;

pub struct Step {
    pub output: ItemStack,
    pub remainders: Vec<Option<ItemStack>>,
    pub archive: Vec<u8>,
}

pub struct Take<F> {
    pub key: String,
    pub expected: Option<Vec<u8>>,
    pub shift: bool,
    pub plan: F,
}

pub struct Delivery {
    outputs: Vec<ItemStack>,
    slots: Vec<Edit>,
}

impl Delivery {
    pub fn publish(self, player: &Player) -> Vec<ItemStack> {
        sync_slot_edits(player, self.slots);
        self.outputs
    }
}

struct Batch {
    image: Image,
    grid: Vec<ItemStack>,
    archive: Option<Vec<u8>>,
    outputs: Vec<ItemStack>,
    publications: Vec<TransferEdit>,
}

impl Batch {
    fn propose(
        &mut self,
        step: Step,
        shift: bool,
        drop: &mut impl FnMut(ItemStack) -> Option<TransferEdit>,
    ) -> Option<bool> {
        if self
            .outputs
            .last()
            .is_some_and(|last| last.item != step.output.item)
            || step.remainders.len() != self.grid.len()
        {
            return None;
        }
        let (grid, extra) = paid_craft_grid(&self.grid, step.remainders)?;
        let mut image = self.image.clone();
        if shift {
            // A result that does not fully fit stops repetition without claiming
            // this step or disturbing the previously admitted prefix.
            let output = give_batch(&image, [&step.output], |_, _| None)?;
            apply_archive_slot_edits(&mut image, &output)?;
        } else {
            image.cursor = native_cursor_credit(&image.cursor, &step.output)?;
        }
        let mut publications = Vec::new();
        let returns = give_batch(&image, &extra, |stack, count| {
            if self.publications.len() + publications.len() >= MAX_PROJECTILE_BATCH {
                return None;
            }
            publications.push(drop(stack.copy_with_count(count))?);
            Some(())
        })?;
        apply_archive_slot_edits(&mut image, &returns)?;
        // A reusable ingredient may return to its own slot. Do not repeat a
        // proposal that returns the entire grid unchanged, regardless of output.
        let progress = self
            .grid
            .iter()
            .zip(&grid)
            .any(|(before, after)| !same(before, after));
        self.image = image;
        self.grid = grid;
        self.archive = Some(step.archive);
        self.outputs.push(step.output);
        self.publications.extend(publications);
        Some(progress)
    }
}

pub fn commit(
    storage: &ServerPlayerData,
    world: &World,
    player: &Player,
    save: &MenuSave<'_>,
    cursor: &mut ItemStack,
    grid: &mut [ItemStack],
    take: Take<impl FnMut(&[ItemStack], Option<&[u8]>) -> Option<Step>>,
) -> Option<Delivery> {
    let id = player.gameprofile.id;
    let before = Image::from_nbt(id, &save.nbt)?;
    let actual = grid.iter().filter(|stack| !stack.is_empty());
    if before.paid_grid.len() != actual.clone().count()
        || !before
            .paid_grid
            .iter()
            .zip(actual)
            .all(|(saved, live)| same(saved, live))
        || !same(&before.cursor, cursor)
    {
        return None;
    }
    let Take {
        key,
        expected,
        shift,
        mut plan,
    } = take;
    let mut batch = Batch {
        image: before.clone(),
        grid: grid.to_vec(),
        archive: None,
        outputs: Vec::new(),
        publications: Vec::new(),
    };
    // The native grid uses u8 stack counts. A malformed provider must not
    // create an unbounded shift loop even if it rotates remaining ingredients.
    let attempts = if shift { usize::from(u8::MAX) } else { 1 };
    for _ in 0..attempts {
        let current = batch.archive.as_deref().or(expected.as_deref());
        let Some(step) = plan(&batch.grid, current) else {
            break;
        };
        if batch.propose(step, shift, &mut |stack| player_drop(world, player, stack)) != Some(true)
        {
            break;
        }
    }
    let Batch {
        mut image,
        grid: next_grid,
        archive,
        outputs,
        publications,
    } = batch;
    image.paid_grid = next_grid
        .iter()
        .filter(|stack| !stack.is_empty())
        .cloned()
        .collect();
    image.revision = before.revision.checked_add(1)?;
    let slots = before
        .slots
        .iter()
        .zip(&image.slots)
        .enumerate()
        .filter(|(_, (prior, next))| !same(prior, next))
        .map(|(i, (prior, next))| Edit::new(i, prior.clone(), next.clone()))
        .collect::<Vec<_>>();
    let mut nbt = save.nbt.clone();
    image.write_nbt(&mut nbt)?;
    let marker = menu_checkpoint::metadata(&nbt)?;
    let before_bytes = before.encode()?;
    let mut transfer = Transfer {
        id: Uuid::new_v4(),
        edits: vec![
            TransferEdit {
                target: Target::Archive(key),
                before: expected,
                after: Some(archive?),
            },
            TransferEdit {
                target: Target::Player(id),
                before: Some(before_bytes.clone()),
                after: Some(image.encode()?),
            },
        ],
    };
    transfer.edits.extend(publications);
    let prepared = prepare(player.inventory(), &slots)?;
    if !prepared.matches_image(&before) {
        return None;
    }
    let persisted = storage
        .save_menu_preimage(&id, save.before_order, save.nbt.clone())
        .ok()?;
    if Image::from_nbt(id, &persisted)?.encode()? != before_bytes {
        return None;
    }
    let server = world.server.upgrade()?;
    complete_archive(commit_with_publications(
        &saved_data::world_save_path(world),
        &transfer,
        world,
        &server,
        &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
    ))?;
    player.menu_checkpoint.store(marker);
    prepared.commit(&slots);
    *cursor = image.cursor;
    grid.clone_from_slice(&next_grid);
    Some(Delivery { outputs, slots })
}

fn paid_craft_grid(
    grid: &[ItemStack],
    remainders: Vec<Option<ItemStack>>,
) -> Option<(Vec<ItemStack>, Vec<ItemStack>)> {
    let mut next_grid = grid.to_vec();
    let mut extra = Vec::new();
    for ((old, new), remainder) in grid.iter().zip(&mut next_grid).zip(remainders) {
        if old.is_empty() {
            if remainder.is_some() {
                return None;
            }
            continue;
        }
        *new = if old.item_count == 1 {
            ItemStack::EMPTY.clone()
        } else {
            old.copy_with_count(old.item_count.checked_sub(1)?)
        };
        if let Some(remainder) = remainder {
            if new.is_empty() {
                *new = remainder;
            } else if let Some(joined) = native_cursor_credit(new, &remainder) {
                *new = joined;
            } else {
                extra.push(remainder);
            }
        }
    }
    Some((next_grid, extra))
}

#[cfg(test)]
mod tests {
    use super::*;
    use pumpkin_data::item::Item;

    #[test]
    fn full_inventory_stops_after_the_admitted_prefix() {
        let mut slots = vec![ItemStack::new(64, &Item::STONE); 41];
        slots[0] = ItemStack::new(63, &Item::DIAMOND);
        let image = Image {
            player: Uuid::nil(),
            revision: 0,
            selected: 0,
            slots,
            cursor: ItemStack::EMPTY.clone(),
            paid_grid: Vec::new(),
        };
        let mut batch = Batch {
            image,
            grid: vec![
                ItemStack::new(3, &Item::STICK),
                ItemStack::new(1, &Item::COAL),
            ],
            archive: None,
            outputs: Vec::new(),
            publications: Vec::new(),
        };
        let plan = |item, revision| Step {
            output: ItemStack::new(1, item),
            remainders: vec![None, Some(ItemStack::new(1, &Item::COAL))],
            archive: vec![revision],
        };
        let mut no_drop = |_| panic!("the result cannot spill and there is no extra remainder");
        assert_eq!(
            batch.propose(plan(&Item::DIAMOND, 1), true, &mut no_drop),
            Some(true)
        );
        assert_eq!(
            batch.propose(plan(&Item::DIAMOND, 2), true, &mut no_drop),
            None
        );
        assert_eq!(batch.image.slots[0].item_count, 64);
        assert_eq!(batch.grid[0].item_count, 2);
        assert_eq!(batch.grid[1].item_count, 1);
        assert_eq!(batch.archive, Some(vec![1]));
        assert_eq!(batch.outputs.len(), 1);
        assert!(batch.publications.is_empty());
    }
}
