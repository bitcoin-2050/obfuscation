// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! The two sides of `benches/comparison.rs` give the same bytes.

#[path = "../benches/support/byte_loop.rs"]
mod byte_loop;

use bitcoin2050_obfuscation::ObfuscationKey;

#[test]
fn derived_the_measured_loops_give_the_same_bytes() {
    let key = ObfuscationKey::from_bytes([0x5a, 0x01, 0xc3, 0x7e, 9, 200, 33, 71]);
    for file_offset_bytes in 0..20 {
        for size_bytes in [0, 1, 7, 8, 9, 1024, 1031] {
            let original: Vec<u8> = (0..=255).cycle().take(size_bytes).collect();
            let mut ours = original.clone();
            let mut theirs = original;

            key.apply(&mut ours, file_offset_bytes);
            byte_loop::apply(key, &mut theirs, file_offset_bytes);

            assert_eq!(
                ours, theirs,
                "offset {file_offset_bytes}, {size_bytes} bytes"
            );
        }
    }
}
