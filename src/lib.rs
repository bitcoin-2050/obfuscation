// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

//! Masks files as Bitcoin nodes mask theirs, so that no antivirus takes them for a virus.
//!
//! Anyone can put the signature of a virus in a transaction. It ends up in the block files of
//! every node, and an antivirus removes the file. Masked with a random key, nothing in it
//! matches a signature. Use this to read the files of a node, or to write to disk bytes that
//! strangers chose. The key is beside the files: it hides nothing from who reads the disk.
//!
//! Byte `i` of a file is combined by exclusive or with byte `i mod 8` of the key, so any part
//! of a file is unmasked alone.
//!
//! ```
//! use bitcoin2050_obfuscation::ObfuscationKey;
//!
//! let key = ObfuscationKey::from_bytes([1, 2, 3, 4, 5, 6, 7, 8]);
//! let mut masked = b"any bytes at all".to_vec();
//! key.apply(&mut masked, 0);
//!
//! // Five bytes read alone, at the offset where they stand in the file.
//! let mut part = masked[4..9].to_vec();
//! key.apply(&mut part, 4);
//! assert_eq!(part, b"bytes");
//! ```

#![warn(missing_debug_implementations)]

mod key_file;

use std::fmt;
use std::io::{self, Read, Seek, SeekFrom, Write};

pub use key_file::{
    KeyFileError, create_key_file, key_of_contents, read_key_file, read_or_create_key_file,
    remove_unfinished_key_files,
};

/// Bytes in the key: a 64-bit word, so that a file is masked eight bytes at a time.
pub const OBFUSCATION_KEY_SIZE_BYTES: usize = 8;

/// The key size as a file offset modulus.
const KEY_SIZE_AS_OFFSET: u64 = OBFUSCATION_KEY_SIZE_BYTES as u64;

/// The eight bytes every byte of a masked file is combined with.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub struct ObfuscationKey([u8; OBFUSCATION_KEY_SIZE_BYTES]);

impl fmt::Debug for ObfuscationKey {
    /// The key is not a secret, but it is noise in a log: only its presence is shown.
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.is_none() {
            return formatter.write_str("ObfuscationKey(none)");
        }
        formatter.write_str("ObfuscationKey(..)")
    }
}

/// The operating system's random source failed to draw a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RandomSourceFailed;

impl fmt::Display for RandomSourceFailed {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("the random source failed to draw an obfuscation key")
    }
}

impl std::error::Error for RandomSourceFailed {}

impl ObfuscationKey {
    /// The key that masks nothing: every byte is written as it is.
    pub const NONE: ObfuscationKey = ObfuscationKey([0; OBFUSCATION_KEY_SIZE_BYTES]);

    /// Wraps eight bytes.
    #[must_use]
    pub const fn from_bytes(bytes: [u8; OBFUSCATION_KEY_SIZE_BYTES]) -> ObfuscationKey {
        ObfuscationKey(bytes)
    }

    /// The eight bytes.
    #[must_use]
    pub const fn as_bytes(&self) -> &[u8; OBFUSCATION_KEY_SIZE_BYTES] {
        &self.0
    }

    /// Whether the key masks nothing.
    #[must_use]
    pub fn is_none(self) -> bool {
        self == ObfuscationKey::NONE
    }

    /// A new key from the operating system's random source, never [`ObfuscationKey::NONE`]:
    /// it would mask nothing, without a word.
    ///
    /// # Errors
    ///
    /// [`RandomSourceFailed`] when the operating system gives no random bytes.
    pub fn random() -> Result<ObfuscationKey, RandomSourceFailed> {
        ObfuscationKey::drawn_from(|bytes| getrandom::fill(bytes).map_err(|_| RandomSourceFailed))
    }

    /// The first key of `draw`, which fills what it is given with random bytes, that masks something.
    fn drawn_from(
        mut draw: impl FnMut(&mut [u8]) -> Result<(), RandomSourceFailed>,
    ) -> Result<ObfuscationKey, RandomSourceFailed> {
        loop {
            let mut bytes = [0; OBFUSCATION_KEY_SIZE_BYTES];
            draw(&mut bytes)?;
            let key = ObfuscationKey(bytes);
            if !key.is_none() {
                return Ok(key);
            }
        }
    }

    /// Masks (or unmasks: the operation is its own inverse) `bytes`, which stand at
    /// `file_offset_bytes` in their file; eight bytes at a time, with the key turned to the
    /// offset.
    pub fn apply(self, bytes: &mut [u8], file_offset_bytes: u64) {
        if self.is_none() {
            return;
        }
        let rotated_key = self.rotated_for_offset(file_offset_bytes);
        let key_word = u64::from_ne_bytes(rotated_key);
        let (words, remainder) = bytes.as_chunks_mut::<OBFUSCATION_KEY_SIZE_BYTES>();
        for word in words {
            let masked_word = u64::from_ne_bytes(*word) ^ key_word;
            *word = masked_word.to_ne_bytes();
        }
        for (byte, key_byte) in remainder.iter_mut().zip(rotated_key) {
            *byte ^= key_byte;
        }
    }

    /// `bytes`, a whole file from its first byte, masked or unmasked.
    #[must_use]
    pub fn applied_to_file(self, mut bytes: Vec<u8>) -> Vec<u8> {
        self.apply(&mut bytes, 0);
        bytes
    }

    /// The key turned so that its first byte is the one for `file_offset_bytes`.
    fn rotated_for_offset(self, file_offset_bytes: u64) -> [u8; OBFUSCATION_KEY_SIZE_BYTES] {
        let key_position = file_offset_bytes % KEY_SIZE_AS_OFFSET;
        let rotation = usize::try_from(key_position).unwrap_or_default();
        let mut rotated = self.0;
        rotated.rotate_left(rotation);
        rotated
    }
}

/// The offset `count` bytes after `offset_bytes`.
fn offset_after(offset_bytes: u64, count: usize) -> u64 {
    let count_as_offset = u64::try_from(count).unwrap_or(u64::MAX);
    offset_bytes.saturating_add(count_as_offset)
}

/// A reader of a masked file, which unmasks what it reads. Over a file it seeks too: any part is read
/// without what comes before.
#[derive(Debug)]
pub struct ObfuscatedReader<Inner> {
    inner: Inner,
    key: ObfuscationKey,
    offset_bytes: u64,
}

impl<Inner> ObfuscatedReader<Inner> {
    /// Reads `inner`, a file read from its first byte, unmasked by `key`. When its next byte is another one, take
    /// [`ObfuscatedReader::starting_at`]: what comes out would be noise, without an error.
    pub fn new(inner: Inner, key: ObfuscationKey) -> ObfuscatedReader<Inner> {
        ObfuscatedReader::starting_at(inner, key, 0)
    }

    /// Reads `inner`, whose next byte is at `offset_bytes` in its file: a part of a file that comes from the network,
    /// for instance, or a file that was already read in part.
    ///
    /// Seek in it only when `inner` is the whole file: in a part of one, places are counted from the start of the part, and
    /// what comes out would be noise, without an error.
    pub fn starting_at(
        inner: Inner,
        key: ObfuscationKey,
        offset_bytes: u64,
    ) -> ObfuscatedReader<Inner> {
        ObfuscatedReader {
            inner,
            key,
            offset_bytes,
        }
    }

    /// What it reads from, where it stands.
    pub fn into_inner(self) -> Inner {
        self.inner
    }
}

impl<Inner: Read> Read for ObfuscatedReader<Inner> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let read_bytes = self.inner.read(buffer)?;
        let read_part = buffer.get_mut(..read_bytes).unwrap_or_default();
        self.key.apply(read_part, self.offset_bytes);
        self.offset_bytes = offset_after(self.offset_bytes, read_bytes);
        Ok(read_bytes)
    }
}

impl<Inner: Seek> Seek for ObfuscatedReader<Inner> {
    fn seek(&mut self, target: SeekFrom) -> io::Result<u64> {
        self.offset_bytes = self.inner.seek(target)?;
        Ok(self.offset_bytes)
    }
}

/// How many bytes a writer masks at once, in a buffer of its own: what is given to it stays as it is.
const MASKED_AT_ONCE_BYTES: usize = 8 * 1024;

/// A writer of a masked file, which masks what is written to it.
pub struct ObfuscatedWriter<Inner> {
    inner: Inner,
    key: ObfuscationKey,
    offset_bytes: u64,
    masked: [u8; MASKED_AT_ONCE_BYTES],
}

impl<Inner> ObfuscatedWriter<Inner> {
    /// Writes to `inner`, a file written from its first byte, masked by `key`.
    pub fn new(inner: Inner, key: ObfuscationKey) -> ObfuscatedWriter<Inner> {
        ObfuscatedWriter::starting_at(inner, key, 0)
    }

    /// Writes to `inner`, whose next byte is at `offset_bytes` in its file: its length, to add to the end of
    /// a file.
    pub fn starting_at(
        inner: Inner,
        key: ObfuscationKey,
        offset_bytes: u64,
    ) -> ObfuscatedWriter<Inner> {
        ObfuscatedWriter {
            inner,
            key,
            offset_bytes,
            masked: [0; MASKED_AT_ONCE_BYTES],
        }
    }

    /// What it writes to: to sync a file, for instance.
    pub fn into_inner(self) -> Inner {
        self.inner
    }
}

impl<Inner: fmt::Debug> fmt::Debug for ObfuscatedWriter<Inner> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("ObfuscatedWriter")
            .field("inner", &self.inner)
            .field("key", &self.key)
            .field("offset_bytes", &self.offset_bytes)
            .finish_non_exhaustive()
    }
}

impl<Inner: Write> Write for ObfuscatedWriter<Inner> {
    /// Writes at most 8 KiB at a time: [`Write::write_all`] and [`std::io::copy`] go on to the end.
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = bytes.len().min(self.masked.len());
        let (Some(masked), Some(plain)) = (self.masked.get_mut(..count), bytes.get(..count)) else {
            return Ok(0);
        };
        masked.copy_from_slice(plain);
        self.key.apply(masked, self.offset_bytes);
        let written_bytes = self.inner.write(masked)?;
        self.offset_bytes = offset_after(self.offset_bytes, written_bytes);
        Ok(written_bytes)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Compiles the examples of the README with the doctests, so that they never go stale.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeExamples;

#[cfg(test)]
mod test_folders;
#[cfg(test)]
mod tests;
