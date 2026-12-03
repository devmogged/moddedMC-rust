//! Stock pack server, shared by every pack.

fn main() {
    let launch = pumpkin::Launch::default()
        .before_world_open(moddedmc_host::open_world)
        .on_server_created(|server| {
            if std::env::var_os("MODDEDMC_HARNESS_START_FROZEN").is_some_and(|value| value == "1") {
                server.tick_rate_manager.set_frozen(server, true);
            }
            moddedmc_host::attach(server);
        });
    pumpkin::run(launch);
}
