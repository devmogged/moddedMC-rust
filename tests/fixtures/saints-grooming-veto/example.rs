//! Private QA host: cancel only the first emerald in the Saints grooming test pen.
//! Copy this QA-only source to `engine/packs/dev/examples/saints_grooming_veto.rs`
//! and build explicitly: `cargo build -p pack-dev --example saints_grooming_veto`
//! Not the release server. No plugin, mod, or observer is installed in a normal pack.
use pumpkin_core::{
    plugin::{
        BoxFuture, EventRwHandler,
        api::events::{EventPriority, entity::item_spawn::ItemSpawnEvent},
    },
    server::Server,
};
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

struct VetoOneEmerald {
    first: AtomicBool,
}
impl EventRwHandler<ItemSpawnEvent> for VetoOneEmerald {
    fn handle<'a>(
        &'a self,
        _: &'a Arc<Server>,
        event: &'a mut ItemSpawnEvent,
    ) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let p = event.position;
            if (p.x - 1027.5).abs() > 1.0 || (p.z - 1027.5).abs() > 1.0 || (p.y - 200.0).abs() > 1.0
            {
                return;
            }
            if matches!(event.item_name.as_str(), "diamond" | "minecraft:diamond") {
                tracing::info!("SAINTS_FIXTURE diamond spawn reached listener");
            }
            if matches!(event.item_name.as_str(), "emerald" | "minecraft:emerald")
                && !self.first.swap(true, Ordering::SeqCst)
            {
                event.cancelled = true;
                tracing::info!("SAINTS_FIXTURE veto one emerald after first output");
            }
        })
    }
}
fn main() {
    let launch = pumpkin::Launch::default()
        .before_world_open(moddedmc_host::open_world)
        .on_server_created(|server| {
            server
                .plugin_manager
                .register_blocking::<ItemSpawnEvent, _>(
                    Arc::new(VetoOneEmerald {
                        first: AtomicBool::new(false),
                    }),
                    EventPriority::Normal,
                    Some("saints-grooming-control".into()),
                );
            moddedmc_host::attach(server);
        });
    pumpkin::run(launch);
}
