// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! This crate against the naive loop, one byte at a time, on one thread:
//! `cargo bench --bench comparison`, a few seconds.

#[path = "support/alternated.rs"]
mod alternated;
#[path = "support/byte_loop.rs"]
mod byte_loop;

use std::hint::black_box;

use alternated::{compare, print_table_header};
use bitcoin2050_obfuscation::ObfuscationKey;

const KEY: ObfuscationKey = ObfuscationKey::from_bytes([0x5a, 0x01, 0xc3, 0x7e, 9, 200, 33, 71]);

/// Where the bytes stand in their file: not on a multiple of the key's size.
const FILE_OFFSET_BYTES: u64 = 13;

fn main() {
    print_table_header();
    compare_masking("Mask 1 KiB", 1 << 10);
    compare_masking("Mask 1 MiB", 1 << 20);
}

fn compare_masking(operation: &str, size_bytes: usize) {
    let mut ours: Vec<u8> = (0..=255).cycle().take(size_bytes).collect();
    let mut theirs = ours.clone();
    compare(
        operation,
        || KEY.apply(black_box(&mut ours), FILE_OFFSET_BYTES),
        "naive loop",
        || byte_loop::apply(KEY, black_box(&mut theirs), FILE_OFFSET_BYTES),
    );
}
