//! Windows shell integration for QuickConvert (`HKCU` classic context menu registration
//! and Named Pipe multi-file batch coordination).

pub mod batch;
pub mod reg_menu;

pub use batch::{aggregate_invocation, max_parallelism_for, run_batch, BatchConfig, BatchRole};
pub use reg_menu::{RegistryMenuManager, ShellError, PRODUCTION_ROOT_SUBKEY, VERB_NAME};

pub fn crate_name() -> &'static str {
    env!("CARGO_PKG_NAME")
}

pub fn core_version() -> &'static str {
    qc_core::core_version()
}
