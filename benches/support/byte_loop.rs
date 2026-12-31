// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! The rule as it is stated, one byte at a time: the reference of `tests/byte_loop.rs`, and the
//! other side of `benches/comparison.rs`.

use bitcoin2050_obfuscation::{OBFUSCATION_KEY_SIZE_BYTES, ObfuscationKey};

/// The size of the key, as an offset in a file.
const KEY_SIZE_AS_OFFSET: u64 = OBFUSCATION_KEY_SIZE_BYTES as u64;

/// Combines each byte with the byte of the key at its position in the file, modulo the size
/// of the key.
#[allow(
    clippy::indexing_slicing,
    reason = "every position is taken modulo the size of the key"
)]
pub(crate) fn apply(key: ObfuscationKey, bytes: &mut [u8], file_offset_bytes: u64) {
    let key_bytes = key.as_bytes();
    let key_start = usize::try_from(file_offset_bytes % KEY_SIZE_AS_OFFSET).unwrap_or_default();
    for (position, byte) in bytes.iter_mut().enumerate() {
        *byte ^= key_bytes[(key_start + position) % OBFUSCATION_KEY_SIZE_BYTES];
    }
}
