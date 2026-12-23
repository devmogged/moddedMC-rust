//! Startup recovery must finish before the server ticker or player admission.
use std::path::Path;

use pumpkin_core::server::Server;

use super::{Edit, ReplayError, Storage, Target};
use super::{
    block::{BlockStorage, CellStorage},
    entity::EntityStorage,
    entity_tree::TreeRecovery,
    passenger::DormantDismountStorage,
    player::PlayerStorage,
};

struct StartupStorage<'a> {
    server: &'a Server,
    root: &'a Path,
}

impl Storage for StartupStorage<'_> {
    fn read(&mut self, target: &Target) -> Result<Option<Vec<u8>>, ReplayError> {
        match target {
            Target::Player(_)
            | Target::PlayerExperience(_)
            | Target::PlayerInventoryExperience(_)
            | Target::PlayerArrivalVitals(_)
            | Target::PlayerArrival(_)
            | Target::PlayerLiving(_)
            | Target::PlayerVitals(_)
            | Target::PlayerConsumption(_)
            | Target::PlayerFood(_)
            | Target::PlayerMeal(_) => PlayerStorage(&self.server.player_data_storage).read(target),
            Target::Block { .. } => BlockStorage {
                server: self.server,
                root: self.root,
            }
            .read(target),
            Target::Cell { .. }
            | Target::MountedCell { .. }
            | Target::FluidCell { .. }
            | Target::BucketCell { .. } => CellStorage {
                server: self.server,
                root: self.root,
            }
            .read(target),
            Target::Entity(_) => EntityStorage {
                server: self.server,
                root: self.root,
            }
            .read(target),
            Target::PassengerDismount(_) => DormantDismountStorage {
                server: self.server,
                root: self.root,
            }
            .read(target),
            Target::EntityTree { .. } => TreeRecovery {
                server: self.server,
                root: self.root,
            }
            .read(target),
            Target::Archive(_) | Target::Publication(_) => Err(ReplayError::Unavailable),
        }
    }

    fn apply(&mut self, edit: &Edit) -> Result<(), ReplayError> {
        match &edit.target {
            Target::Player(_)
            | Target::PlayerExperience(_)
            | Target::PlayerInventoryExperience(_)
            | Target::PlayerArrivalVitals(_)
            | Target::PlayerArrival(_)
            | Target::PlayerLiving(_)
            | Target::PlayerVitals(_)
            | Target::PlayerConsumption(_)
            | Target::PlayerFood(_)
            | Target::PlayerMeal(_) => PlayerStorage(&self.server.player_data_storage).apply(edit),
            Target::Block { .. } => BlockStorage {
                server: self.server,
                root: self.root,
            }
            .apply(edit),
            Target::Cell { .. }
            | Target::MountedCell { .. }
            | Target::FluidCell { .. }
            | Target::BucketCell { .. } => CellStorage {
                server: self.server,
                root: self.root,
            }
            .apply(edit),
            Target::Entity(_) => EntityStorage {
                server: self.server,
                root: self.root,
            }
            .apply(edit),
            Target::PassengerDismount(_) => DormantDismountStorage {
                server: self.server,
                root: self.root,
            }
            .apply(edit),
            Target::EntityTree { .. } => TreeRecovery {
                server: self.server,
                root: self.root,
            }
            .apply(edit),
            Target::Archive(_) | Target::Publication(_) => Err(ReplayError::Unavailable),
        }
    }
}

pub fn recover_startup(server: &Server) -> bool {
    let worlds = server.worlds.load_full();
    let mut roots = std::collections::BTreeSet::new();
    for world in worlds.iter() {
        roots.insert(world.level.level_folder.root_folder.clone());
    }
    for root in roots {
        let path = root.join("moddedmc").join("saved_data.nbt");
        let mut storage = StartupStorage {
            server,
            root: &root,
        };
        if let Err(error) = crate::saved_data::recover_transfers(&path, &mut storage) {
            tracing::error!(
                "moddedmc: transfer recovery failed for {}: {error:?}",
                path.display()
            );
            return false;
        }
    }
    true
}
