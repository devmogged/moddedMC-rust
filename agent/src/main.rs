//! `moddedmc-agent`: runs on every machine that hosts servers and lets the owner's app manage
//! them. See docs/DEVICES.md for the contract.

mod auth;
mod backups;
mod builds;
mod config;
mod device;
mod external;
mod mods;
mod players;
mod playit;
mod pregen;
mod pumpkin_config;
mod restart_policy;
mod servers;
mod settings;
mod support;
mod world_files;

use std::{net::SocketAddr, sync::Arc};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    middleware,
    routing::{delete, get, post, put},
};
use tokio::net::TcpListener;
use tracing::{error, info, warn};

pub struct App {
    pub config: config::Config,
    pub servers: servers::Servers,
    pub auth: auth::Auth,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "moddedmc_agent=info".into()),
        )
        .init();

    let config = match config::Config::load_or_create().await {
        Ok(config) => config,
        Err(err) => {
            error!("cannot load agent config: {err}");
            std::process::exit(1);
        }
    };
    let app = Arc::new(App {
        servers: servers::Servers::new(config.servers_root.clone(), config.find_in.clone()),
        auth: auth::Auth::new(config.owner.clone()),
        config,
    });

    let router = Router::new()
        .route("/v1/device", get(device::get))
        .route("/v1/servers", get(servers::list).post(servers::create))
        .route("/v1/world-types", get(settings::world_types))
        .route("/v1/servers/{name}", delete(servers::delete))
        .route("/v1/servers/{name}/port", put(servers::set_port))
        .route("/v1/servers/{name}/start", post(servers::start))
        .route("/v1/servers/{name}/stop", post(servers::stop))
        .route("/v1/servers/{name}/restart", post(servers::restart))
        .route(
            "/v1/servers/{name}/restart-policy",
            get(servers::get_restart_policy).put(servers::put_restart_policy),
        )
        .route("/v1/servers/{name}/stats", get(servers::stats))
        .route("/v1/servers/{name}/addresses", get(playit::get))
        .route("/v1/servers/{name}/playit", post(playit::start))
        .route(
            "/v1/servers/{name}/config",
            get(settings::get).put(settings::put),
        )
        .route("/v1/servers/{name}/console", get(servers::console))
        .route("/v1/servers/{name}/players", get(players::get))
        .route("/v1/servers/{name}/players/{action}", post(players::post))
        .route("/v1/servers/{name}/support.zip", get(support::zip))
        .route("/v1/servers/{name}/support.txt", get(support::text))
        .route("/v1/servers/{name}/deploy", post(servers::deploy))
        .route("/v1/servers/{name}/mods", get(mods::list))
        .route(
            "/v1/servers/{name}/pregen",
            get(pregen::get).post(pregen::start),
        )
        .route("/v1/servers/{name}/pregen/{action}", post(pregen::control))
        .route(
            "/v1/servers/{name}/world.zip",
            get(world_files::export)
                .put(world_files::import)
                .layer(DefaultBodyLimit::max(world_files::MAX_UPLOAD)),
        )
        .route("/v1/servers/{name}/duplicate", post(world_files::duplicate))
        .route(
            "/v1/servers/{name}/backups",
            get(backups::list).post(backups::create),
        )
        .route(
            "/v1/servers/{name}/backups/schedule",
            get(backups::get_schedule).put(backups::put_schedule),
        )
        .route(
            "/v1/servers/{name}/backups/{id}",
            axum::routing::delete(backups::delete),
        )
        .route(
            "/v1/servers/{name}/backups/{id}/restore",
            post(backups::restore_one),
        )
        .route(
            "/v1/servers/{name}/mods/{file}",
            put(mods::put)
                .delete(mods::delete)
                .layer(DefaultBodyLimit::max(mods::MAX_MOD)),
        )
        .route("/v1/builds", get(builds::list))
        .route("/v1/shutdown", post(shutdown))
        .route("/v1/playit", get(playit::status))
        .route("/v1/playit/claim", post(playit::claim))
        .route("/v1/playit/sign-out", post(playit::sign_out))
        .route(
            "/v1/builds/{id}",
            post(builds::upload).layer(DefaultBodyLimit::max(builds::MAX_UPLOAD)),
        )
        .layer(middleware::from_fn_with_state(
            app.clone(),
            auth::require_owner,
        ))
        .with_state(app.clone());

    let mut addrs = vec![SocketAddr::from(([127, 0, 0, 1], app.config.port))];
    match auth::tailnet_ipv4().await {
        Some(ip) => addrs.push(SocketAddr::new(ip.into(), app.config.port)),
        None => info!(
            "no Tailscale address; listening on loopback only (use SSH to reach this machine)"
        ),
    }

    tokio::spawn(backups::run_schedules(app.clone()));
    tokio::spawn(servers::run_restart_policies(app.clone()));

    let mut tasks = Vec::new();
    for addr in addrs {
        let listener = match TcpListener::bind(addr).await {
            Ok(listener) => listener,
            Err(err) => {
                warn!("cannot listen on {addr}: {err}");
                continue;
            }
        };
        info!("listening on http://{addr}");
        let service = router
            .clone()
            .into_make_service_with_connect_info::<SocketAddr>();
        tasks.push(tokio::spawn(async move {
            if let Err(err) = axum::serve(listener, service).await {
                error!("listener {addr} stopped: {err}");
            }
        }));
    }
    if tasks.is_empty() {
        error!("no address to listen on");
        std::process::exit(1);
    }

    // systemd stops and restarts the Linux agent with SIGTERM.
    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut term) => {
                term.recv().await;
            }
            Err(_) => std::future::pending().await,
        }
    };
    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        () = terminate => {}
    }
    info!("stopping managed servers");
    app.servers.stop_all().await;
}

/// `POST /v1/shutdown`, from the app on this machine when it quits: stop every server and the
/// playit this agent started, then exit.
async fn shutdown(
    axum::extract::State(app): axum::extract::State<Arc<App>>,
    axum::extract::ConnectInfo(peer): axum::extract::ConnectInfo<SocketAddr>,
) -> axum::http::StatusCode {
    if !peer.ip().is_loopback() {
        return axum::http::StatusCode::FORBIDDEN;
    }
    tokio::spawn(async move {
        info!("shutting down: stopping managed servers");
        app.servers.stop_all().await;
        playit::stop_started();
        std::process::exit(0);
    });
    axum::http::StatusCode::ACCEPTED
}

/// A child program that gets no console window: the app starts the agent detached on Windows,
/// so every console program it runs would otherwise flash a window of its own.
pub fn command(program: impl AsRef<std::ffi::OsStr>) -> tokio::process::Command {
    #[allow(unused_mut)]
    let mut command = tokio::process::Command::new(program);
    #[cfg(windows)]
    command.creation_flags(0x0800_0000); // CREATE_NO_WINDOW
    command
}
