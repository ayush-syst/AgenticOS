//! The planning model of the appliance, run by our own code.
pub mod file;
pub mod model;
pub mod serve;
pub mod table;
pub mod talk;
pub mod team;
pub mod words;

/// The one model that we use: LFM3 1.7B by Liquid AI, in the form "Q4_K_M".
pub const SIZE: u64 = 1_099_627_808;
/// Its checksum (SHA-256). It is part of our signed program, so nobody can give us another model.
pub const SUM: [u8; 32] = [
    0x37, 0x93, 0xe1, 0xe6, 0xe2, 0x26, 0x69, 0x19, 0xd6, 0xe0, 0x15, 0x28, 0x72, 0x21, 0xb4, 0x11, //
    0x00, 0x17, 0x5a, 0x98, 0xed, 0xda, 0xba, 0x92, 0xe1, 0x11, 0xae, 0xd3, 0xb0, 0x5c, 0x93, 0xc4,
];

/// Reads the model from its file or its disk.
pub fn load(from: impl std::io::Read, team: &mut team::Team) -> Result<(model::Model, file::Lists), String> {
    model::Model::load(from, SIZE, &SUM, team)
}
