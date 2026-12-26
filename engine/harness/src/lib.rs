//! Shared real-client harness infrastructure, including the reference adapter.

pub mod client_disconnect;
pub mod client_process;
pub mod client_run;
pub mod client_shutdown;
pub mod client_wire;

#[cfg(target_os = "linux")]
pub mod linux_client;
