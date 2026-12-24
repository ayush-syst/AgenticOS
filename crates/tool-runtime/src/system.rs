use crate::{WRONG_PERMIT, os};
use policy_engine::{Action, Permit};

/// Battery, storage, memory, network and running programs, one per line.
pub fn info(permit: &Permit) -> Result<Vec<String>, String> {
    if *permit.action() != Action::SystemInfo {
        return Err(WRONG_PERMIT.into());
    }
    Ok(os::info())
}

pub use os::in_memory_only;
