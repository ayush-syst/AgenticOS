//! The appliance: our program is the first and only program that runs. It starts the agent's
//! service and shows the mascot on the whole screen. The kernel below it is Linux for now. That
//! is scaffolding (DECISIONS.md, 17).
pub mod dhcp;
pub mod ext4;
pub mod keys;
pub mod keys_on_disk;
pub mod paint;

#[cfg(target_os = "linux")]
pub mod disk;
#[cfg(target_os = "linux")]
pub mod init;
#[cfg(target_os = "linux")]
pub mod net;
#[cfg(target_os = "linux")]
pub mod shell;
#[cfg(any(target_os = "linux", test))]
pub mod update;
