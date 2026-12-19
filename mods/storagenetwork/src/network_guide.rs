//! The released Network Guide's recipe and chapter map, using the stock native dialog.
//! The text below is written for gameplay in this port; it does not ship Patchouli's art.

use moddedmc_api::{
    Player,
    guide::{Book, Entry, Visibility},
    interaction::{UseItem, UseResult},
};

pub(super) const ITEM: &str = "storagenetwork:network_book";

macro_rules! guide {
    ($($path:literal, $title:literal, $parent:literal, [$($link:literal),*], $text:literal);* $(;)?) => {
        const BOOK: Book = Book {
            id: "storagenetwork:network_guide",
            separate_index: false,
            entries: &[
                $(Entry { path: $path, title: $title, parent: $parent, requires: "", links: &[$($link),*] },)*
            ],
        };

        fn prose(entry: &Entry) -> String {
            match entry.path {
                $($path => $text,)*
                _ => "",
            }.to_owned()
        }
    };
}

guide! {
    "root", "Network Guide Book", "", ["getstarted", "blocks", "cables", "remotes", "upgrades"],
        "Put your chests on one searchable storage network. Start with a Root, then learn which cables move items and which ones only make storage available.";
    "getstarted", "Getting Started", "root", ["gs_setup", "gs_chunks", "gs_priority"],
        "Start with one connected inventory. Expand after you can see its items from a Request Table.";
    "blocks", "Blocks", "root", ["master", "request", "request_expanded", "inventory", "collector", "drawer", "exchange", "cradle", "receiver"],
        "The Root names a network. The other blocks are ways for players, hoppers and removable storage to use it.";
    "cables", "Cables", "root", ["kabel", "storage_kabel", "filter_kabel", "import_kabel", "import_filter_kabel", "export_kabel", "process_kabel"],
        "Choose a cable by what the attached inventory should do: join storage, feed it, receive items or run a machine.";
    "remotes", "Remotes", "root", ["inventory_remote", "crafting_remote", "expanded_remote", "collector_remote", "picker_remote", "builder_remote"],
        "Bind a remote to a Root before using it away from the network. Each kind offers a different shortcut.";
    "upgrades", "Upgrades", "root", ["speed_upgrade", "slow_upgrade", "stack_upgrade", "single_upgrade", "stock_upgrade", "operation_upgrade", "void_upgrade", "chunkload_upgrade"],
        "A cable upgrade belongs in an eligible cable's upgrade slot. Start with ordinary transfers before adding rules that alter them.";
    "gs_setup", "Network Setup", "getstarted", [],
        "Place one Root. Put a Link Cable between the network and a chest or barrel; face the link into the inventory. Connect a Request Table to the Root with Network Cables.\nPut something in the connected inventory and open the Request Table to find it. A simple Network Cable next to a chest is not a storage link.";
    "gs_chunks", "Chunks", "getstarted", [],
        "If a linked inventory is not loaded, do not count on seeing its stock from a remote table. Use a Chunkload Upgrade on an eligible part of the network if you need a distant branch to remain available.";
    "gs_priority", "Priority", "getstarted", [],
        "Set link priority when several inventories accept the same items. Higher priorities are offered deposits and withdrawals first; the network applies the link's filter as well.";
    "master", "Storage Network Root", "blocks", [],
        "Use one Root per connected network. Connect a Request Table and at least one inventory Link Cable, then use a remote on the Root if you want to bind it.";
    "request", "Storage Request Table", "blocks", [],
        "Open this table to request, deposit or craft from linked stock. The search field and sort controls help find items without walking to each chest.";
    "request_expanded", "Expanded Request Table", "blocks", [],
        "Use the expanded view when a lot of different items are stored. It still uses the same Root and linked inventories as other request tables.";
    "inventory", "Storage Inventory", "blocks", [],
        "Open the catalogue to deposit and request items. Choose a Request Table instead if you also need its crafting grid.";
    "collector", "Network Collection Interface", "blocks", [],
        "Connect the interface to your network where dropped items accumulate. Set its filter to control what the network should collect. Do not rely on it to absorb items the network cannot accept.";
    "drawer", "Network Drawer", "blocks", [],
        "Set one stackable item as the Drawer imprint. Tap the Drawer to take one or sneak-tap for a stack. The displayed number is matching linked stock, not contents stored in the Drawer. Silk Touch can carry the imprint to a new Drawer.";
    "exchange", "Network Exchange Interface", "blocks", [],
        "Use the exchange buffers to hand items between an external hopper and your network. Use the appropriate buffer rather than treating the network as a normal chest.";
    "cradle", "Network Storage Cradle", "blocks", [],
        "Insert supported portable storage, such as a filled shulker box or an item disk, to make its stock available to the network. Leave the carrier installed while the network needs its contents.";
    "receiver", "Sub-Network Receiver", "blocks", [],
        "Bind the Receiver to the intended Root before connecting its branch. A remote branch still needs valid item links and must not join competing Roots.";
    "kabel", "Network Cable", "cables", [],
        "Join network blocks without exposing an adjacent chest. Use a Link Cable for actual storage.";
    "storage_kabel", "Link Cable", "cables", [],
        "Point the Link Cable at the storage inventory you want the Root to see. Its items appear in the network catalogue while the link and inventory are available.";
    "filter_kabel", "Filtered Link Cable", "cables", [],
        "Expose only stock admitted by this link's filter. Check allow or deny mode, and enable component matching when variants must stay distinct.";
    "import_kabel", "Import Cable", "cables", [],
        "Pull items from the attached inventory into linked storage. If a machine is the source, attach to the face that exposes its output.";
    "import_filter_kabel", "Filtered Import Cable", "cables", [],
        "Filter what the attached inventory is allowed to send. Use a stock or operation rule when the source needs to retain a reserve.";
    "export_kabel", "Export Cable", "cables", [],
        "Send matching network items to the attached inventory. Set the sample filter and attach the cable to a machine face that accepts inputs.";
    "process_kabel", "Processing Cable", "cables", [],
        "Set the input and output samples for a machine, then select how work should be queued. Check that the machine's output can return to the same network.";
    "inventory_remote", "Storage Remote", "remotes", [],
        "Bind this remote to your Root, hold it and use it to open linked stock. It does not contain a second copy of your inventories.";
    "crafting_remote", "Crafting Remote", "remotes", [],
        "Bind to a Root and open the remote's crafting grid from where you are working. Your network supplies materials and keeps the rest available in the catalogue.";
    "expanded_remote", "Expanded Remote", "remotes", [],
        "Bind to a Root to browse the larger catalogue remotely. Search or sort it instead of opening individual linked inventories.";
    "collector_remote", "Network Collector Remote", "remotes", [],
        "Bind this remote to a Root to send accepted collected items to that network. If the destination is unavailable or full, do not assume the transfer happened.";
    "picker_remote", "Network Picker Remote", "remotes", [],
        "Bind to a Root and use the picker to request items matching a target in the world. It needs matching stock in the connected network.";
    "builder_remote", "Network Builder Remote", "remotes", [],
        "Bind to your Root before building with network stock. Left-click the block you want to select, then right-click a supporting face to place that block from your linked inventory.";
    "speed_upgrade", "Speed Upgrade", "upgrades", [],
        "Install in an eligible automation cable to shorten the interval between transfer attempts. It does not override the cable's filter.";
    "slow_upgrade", "Slowness Upgrade", "upgrades", [],
        "Use it to slow an eligible cable when you want fewer transfer attempts from that connection.";
    "stack_upgrade", "Stack Upgrade", "upgrades", [],
        "An eligible cable can move a larger batch when its source has stock and its destination has room.";
    "single_upgrade", "Singleton Upgrade", "upgrades", [],
        "Limit an eligible cable to one item in an operation. Useful when a machine only needs one input at a time.";
    "stock_upgrade", "Stock Upgrade", "upgrades", [],
        "Configure the stock amount before leaving this cable running. The reserve or top-up target applies to the configured item and the cable's direction.";
    "operation_upgrade", "Operation Upgrade", "upgrades", [],
        "Supply an item sample and choose a comparison and quantity. The cable uses that condition in addition to its ordinary filters.";
    "void_upgrade", "Void Upgrade", "upgrades", [],
        "Surplus may be destroyed rather than held for later. Put the upgrade on an eligible import, set its filters and reserve first, and test with something replaceable.";
    "chunkload_upgrade", "Chunkload Upgrade", "upgrades", [],
        "Install on an eligible point to keep a remote network branch available. Pair it with a valid linked destination instead of adding it to an unattached cable.";
}

fn show(player: &Player<'_>, action: &str) -> bool {
    let Some(menu) = BOOK.menu(action, |_| Visibility::Open, prose) else {
        return false;
    };
    player.show_menu(&menu);
    true
}

pub(super) fn use_item(ctx: &mut UseItem<'_>) -> UseResult {
    if ctx.item != ITEM {
        return UseResult::Pass;
    }
    if ctx
        .player
        .and_then(|entity| entity.as_player())
        .is_some_and(|player| show(&player, "storagenetwork:network_guide/entry/root"))
    {
        UseResult::Consume
    } else {
        UseResult::Fail
    }
}

pub(super) fn click(player: &Player<'_>, action: &str) {
    if !action
        .strip_prefix(BOOK.id)
        .is_some_and(|suffix| suffix.starts_with('/'))
    {
        return;
    }
    player.with_entity_context(|_, entity| {
        if [entity.player_selected_slot()?, 40]
            .into_iter()
            .any(|slot| entity.player_inventory_item(slot).as_deref() == Some(ITEM))
        {
            show(player, action);
        }
        Some(())
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    #[test]
    fn all_released_chapters_are_reachable_and_have_player_guidance() {
        let root = &BOOK.entries[0];
        let mut reached = HashSet::new();
        let mut todo = vec![root];
        while let Some(entry) = todo.pop() {
            assert!(reached.insert(entry.path));
            assert!(!prose(entry).is_empty(), "{}", entry.path);
            assert!(entry.links.len() <= 12);
            for link in entry.links {
                let target = BOOK.entries.iter().find(|e| e.path == *link).unwrap();
                assert_eq!(target.parent, entry.path);
                todo.push(target);
            }
        }
        assert_eq!(BOOK.entries.len(), 39);
        assert_eq!(reached.len(), 39);
    }
}
