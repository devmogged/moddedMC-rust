//! Guarded player travel arrival and hand settlement.

use super::{
    Edit, EntityBase, Image, ItemStack, MenuSave, NbtCompound, NbtTag, Player, PlayerInventory,
    TransferEdit, TransferOutcome, Uuid, World, abi, menu_checkpoint, parse_edits, parse_stack,
    player_slot_images, prepare, saved_data, sync_slot_edits,
};

/// A validated held-stack edit used by the guarded player teleport commit.
pub struct TravelHandChange {
    main_hand: bool,
    expected: ItemStack,
    replacement: ItemStack,
}

impl TravelHandChange {
    pub fn read(input: &abi::TravelHandEdit) -> Option<Self> {
        let expected = parse_stack(input.expected)?;
        let replacement = parse_stack(input.replacement)?;
        if expected.is_empty()
            || (!replacement.is_empty()
                && replacement.item_count > replacement.get_max_stack_size())
        {
            return None;
        }
        Some(Self {
            main_hand: input.main_hand,
            expected,
            replacement,
        })
    }

    pub fn commit(self, player: &Player) -> Option<(usize, ItemStack)> {
        if crate::interaction::has_staged_hand_use(player) {
            return None;
        }
        let inventory = player.inventory();
        let _selection = inventory.try_selection_gate()?;
        let slot = if self.main_hand {
            usize::from(inventory.get_selected_slot())
        } else {
            PlayerInventory::OFF_HAND_SLOT
        };
        let edit = [Edit {
            slot,
            expected: self.expected,
            replacement: self.replacement,
        }];
        prepare(inventory, &edit)?.commit(&edit);
        let [edit] = edit;
        Some((slot, edit.replacement))
    }
}

pub struct TravelArrival {
    pub position: [f64; 3],
    pub yaw: f32,
    pub pitch: f32,
    pub expected_points: i32,
    pub cost: i32,
    pub vitals: abi::TravelVitalCosts,
}

struct VitalDebit {
    before: menu_checkpoint::transfer::player::Vitals,
    after: menu_checkpoint::transfer::player::Vitals,
}

impl VitalDebit {
    fn prepare(saved: &NbtCompound, costs: abi::TravelVitalCosts) -> Option<Self> {
        let before = menu_checkpoint::transfer::player::Vitals::read(saved)?;
        let health = before.health - costs.health;
        let food = before.food.checked_sub(u8::try_from(costs.food).ok()?)?;
        (health > 0.0).then_some(Self {
            before,
            after: menu_checkpoint::transfer::player::Vitals { health, food },
        })
    }

    fn commit(self, player: &Player, publish: impl FnOnce() -> bool) -> bool {
        // A lethal hit cannot change the health preimage across the journal decision.
        let Some(_mutation) = player.get_entity().try_checkpoint_mutation() else {
            return false;
        };
        let living = &player.living_entity;
        if living.health.load().to_bits() != self.before.health.to_bits() {
            return false;
        }
        player
            .hunger_manager
            .compare_food_level_with(self.before.food, self.after.food, || {
                if !publish() {
                    return false;
                }
                living.health.store(self.after.health);
                player.get_entity().set_synced_data(
                    pumpkin_data::tracked_data::living_entity::DATA_HEALTH_ID,
                    self.after.health,
                );
                true
            })
    }
}

impl TravelArrival {
    pub fn valid(&self) -> bool {
        self.cost >= 0
            && self.expected_points >= self.cost
            && self
                .position
                .iter()
                .all(|value| value.is_finite() && value.abs() < 30_000_000.0)
            && self.yaw.is_finite()
            && self.pitch.is_finite()
    }

    /// Journal the exact player arrival while the engine owns the transfer fence.
    #[allow(clippy::too_many_arguments)]
    #[expect(
        clippy::too_many_lines,
        reason = "the player, location and costs share one save fence"
    )]
    pub fn settle(
        self,
        player: &Player,
        source: &World,
        destination: &World,
        hand: Option<TravelHandChange>,
        cell: Option<&menu_checkpoint::transfer::block::ContentEntitySettlement>,
        archives: Vec<TransferEdit>,
        mut edits: Vec<Edit>,
        followers: &[(i32, Uuid)],
        publish: &mut dyn FnMut(),
    ) -> bool {
        use menu_checkpoint::transfer::player::{
            arrival_image, experience_image, write_experience,
        };
        use menu_checkpoint::transfer::{Target, Transfer};

        if crate::interaction::has_staged_hand_use(player) {
            return false;
        }
        let Some(server) = source.server.upgrade() else {
            return false;
        };
        let storage = &server.player_data_storage;
        if storage.save_root().is_none_or(|root| {
            root != source.level.level_folder.root_folder
                || root != destination.level.level_folder.root_folder
        }) {
            return false;
        }
        let id = player.gameprofile.id;
        let inventory = player.inventory();
        let include_vitals = self.vitals != abi::TravelVitalCosts::default();
        storage
            .with_transfer_save(player, |save| {
                let vitals = if include_vitals {
                    Some(VitalDebit::prepare(&save.nbt, self.vitals)?)
                } else {
                    None
                };
                if let Some(hand) = hand {
                    let slot = if hand.main_hand {
                        usize::from(inventory.get_selected_slot())
                    } else {
                        PlayerInventory::OFF_HAND_SLOT
                    };
                    if edits.iter().any(|edit| edit.slot == slot) {
                        return None;
                    }
                    edits.push(Edit {
                        slot,
                        expected: hand.expected,
                        replacement: hand.replacement,
                    });
                }
                let edits = edits.as_slice();
                let prepared = prepare(inventory, edits)?;
                let mut image = Image::from_nbt(id, &save.nbt)?;
                if !prepared.matches_image(&image)
                    || menu_checkpoint::metadata(&save.nbt)? != save.predecessor
                {
                    return None;
                }
                let balance = i32::from_le_bytes(experience_image(&save.nbt)?.try_into().ok()?);
                if self.cost != 0 && balance != self.expected_points {
                    return None;
                }
                let before = arrival_image(id, &save.nbt, include_vitals)?;
                player_slot_images(&mut image, edits, None)?;
                let mut after = save.nbt.clone();
                image.write_nbt(&mut after)?;
                let metadata = menu_checkpoint::metadata(&after)?;
                after.put_string("Dimension", destination.dimension.minecraft_name.to_owned());
                after.put_list(
                    "Pos",
                    self.position.into_iter().map(NbtTag::Double).collect(),
                );
                after.put_list(
                    "Rotation",
                    [self.yaw, self.pitch.clamp(-90.0, 90.0)]
                        .into_iter()
                        .map(NbtTag::Float)
                        .collect(),
                );
                if self.cost != 0 {
                    write_experience(&mut after, self.expected_points - self.cost)?;
                }
                let target = vitals.as_ref().map_or(Target::PlayerArrival(id), |vitals| {
                    vitals.after.write(&mut after);
                    Target::PlayerArrivalVitals(id)
                });
                let mut edits_and_arrival = vec![menu_checkpoint::transfer::Edit {
                    target,
                    before: Some(before),
                    after: Some(arrival_image(id, &after, include_vitals)?),
                }];
                edits_and_arrival.extend(archives);
                let transfer = Transfer {
                    id: Uuid::new_v4(),
                    edits: edits_and_arrival,
                };
                let commit = || {
                    if !persist_arrival(
                        &self,
                        player,
                        destination,
                        storage,
                        save,
                        transfer,
                        cell,
                        followers,
                    ) {
                        return false;
                    }
                    player.menu_checkpoint.store(metadata);
                    prepared.commit(edits);
                    true
                };
                let commit = || match vitals {
                    Some(vitals) => vitals.commit(player, commit),
                    None => commit(),
                };
                let committed = if self.cost == 0 {
                    player.with_experience_balance(balance, commit)
                } else {
                    player.compare_experience_balance_with(balance, -self.cost, commit)
                };
                if !committed {
                    return None;
                }
                publish();
                Some(())
            })
            .map(|()| {
                sync_slot_edits(player, edits);
                if include_vitals {
                    player.send_health();
                }
            })
            .is_some()
    }
}

pub fn read_arrival_slots(edits: &[abi::PlayerSlotEdit]) -> Option<Vec<Edit>> {
    parse_edits(edits, true)
}

#[allow(clippy::too_many_arguments)]
fn persist_arrival(
    arrival: &TravelArrival,
    player: &Player,
    destination: &World,
    storage: &pumpkin_core::data::player_server::ServerPlayerData,
    save: &MenuSave<'_>,
    mut transfer: menu_checkpoint::transfer::Transfer,
    cell: Option<&menu_checkpoint::transfer::block::ContentEntitySettlement>,
    followers: &[(i32, Uuid)],
) -> bool {
    if storage
        .save_menu_preimage(&player.gameprofile.id, save.before_order, save.nbt.clone())
        .is_err()
    {
        return false;
    }
    let source = player.world();
    if !followers.is_empty() {
        let Some(server) = source.server.upgrade() else {
            return false;
        };
        let worlds = server.worlds.load();
        let Some(destination) = worlds
            .iter()
            .find(|world| std::ptr::eq(world.as_ref(), destination))
        else {
            return false;
        };
        let [x, y, z] = arrival.position;
        let position = pumpkin_util::math::vector3::Vector3::new(x, y, z);
        return source.settle_entity_arrivals(
            destination,
            followers,
            position,
            (arrival.yaw, arrival.pitch),
            |trees| {
                menu_checkpoint::transfer::entity_tree::settle_with(trees, cell, &mut transfer)
                    .is_some()
            },
        );
    }
    let path = saved_data::world_save_path(&source);
    if let Some(cell) = cell {
        return menu_checkpoint::transfer::block::with_mixed_content(
            &source,
            &[],
            std::slice::from_ref(cell),
            |_, _, _, _, edits, mut adapter| {
                let mut transfer = transfer;
                transfer.edits.extend(edits);
                arrival_committed(saved_data::commit_transfer(&path, &transfer, &mut adapter))
            },
        );
    }
    arrival_committed(saved_data::commit_transfer(
        &path,
        &transfer,
        &mut menu_checkpoint::transfer::player::PlayerStorage(storage),
    ))
}

fn arrival_committed(outcome: TransferOutcome) -> bool {
    match outcome {
        TransferOutcome::Applied => true,
        TransferOutcome::Rejected(_) => false,
        TransferOutcome::CommittedPending(_) => {
            saved_data::fail_stop("player arrival requires recovery")
        }
    }
}
