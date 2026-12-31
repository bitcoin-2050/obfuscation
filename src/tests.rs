// Copyright 2026 Mounir R'Quiba
// SPDX-License-Identifier: Apache-2.0

#![allow(
    clippy::unwrap_used,
    clippy::indexing_slicing,
    reason = "tests: a failure is the test failure, with its location"
)]

use std::io::{self, Cursor, Read, Seek, SeekFrom, Write};

use super::{ObfuscatedReader, ObfuscatedWriter, ObfuscationKey, RandomSourceFailed};

const KEY: ObfuscationKey =
    ObfuscationKey::from_bytes([0x01, 0x02, 0x04, 0x08, 0x10, 0x20, 0x40, 0x80]);

/// Byte `i` of a file is masked by byte `i mod 8` of the key, whatever the offset the
/// bytes start at: the reference, byte by byte.
fn masked_byte_by_byte(bytes: &[u8], file_offset_bytes: u64) -> Vec<u8> {
    let mut masked = Vec::new();
    for (position, byte) in (file_offset_bytes..).zip(bytes) {
        let key_index = usize::try_from(position % 8).unwrap();
        masked.push(byte ^ KEY.as_bytes()[key_index]);
    }
    masked
}

#[test]
fn passing_masking_agrees_with_the_byte_by_byte_reference_at_every_offset() {
    for file_offset_bytes in 0..20 {
        for length in 0..30_u8 {
            let original: Vec<u8> = (0..length).collect();
            let mut masked = original.clone();

            KEY.apply(&mut masked, file_offset_bytes);

            assert_eq!(
                masked,
                masked_byte_by_byte(&original, file_offset_bytes),
                "offset {file_offset_bytes}, length {length}"
            );
        }
    }
}

/// A file masked by another implementation (see NOTICE): two lists, `[1, 2, 3]` and `[4, 5]`,
/// each after its length.
#[test]
fn passing_a_file_masked_by_another_program_is_unmasked() {
    let key = ObfuscationKey::from_bytes([0xff, 0x00, 0xff, 0x00, 0xff, 0x00, 0xff, 0x00]);
    let masked_elsewhere = vec![0xfc, 0x01, 0xfd, 0x03, 0xfd, 0x04, 0xfa];

    let unmasked = key.applied_to_file(masked_elsewhere);

    assert_eq!(unmasked, [3, 1, 2, 3, 2, 4, 5]);
}

/// Two bytes under each of two keys, as another implementation checks its own masks (see NOTICE), and no byte at all.
#[test]
fn derived_two_known_bytes_are_masked_by_the_start_of_the_key() {
    let known = [
        ([0xff; 8], [0x0f, 0xf0], [0xf0, 0x0f]),
        (
            [0xff, 0x0f, 0xff, 0x0f, 0xff, 0x0f, 0xff, 0x0f],
            [0xf0, 0x0f],
            [0x0f, 0x00],
        ),
    ];
    for (key_bytes, bytes, masked) in known {
        let key = ObfuscationKey::from_bytes(key_bytes);
        assert_eq!(key.applied_to_file(bytes.to_vec()), masked);
        assert_eq!(key.applied_to_file(Vec::new()), Vec::<u8>::new());
    }
}

#[test]
fn neutral_the_none_key_masks_nothing() {
    let original = vec![0xab; 19];
    let mut bytes = original.clone();

    ObfuscationKey::NONE.apply(&mut bytes, 3);

    assert_eq!(bytes, original);
    assert!(ObfuscationKey::NONE.is_none());
}

#[test]
fn inverse_masking_twice_gives_the_bytes_back() {
    let original: Vec<u8> = (0..100).map(|value: u8| value.wrapping_mul(3)).collect();
    let mut bytes = original.clone();

    KEY.apply(&mut bytes, 5);
    KEY.apply(&mut bytes, 5);

    assert_eq!(bytes, original);
}

/// A part of a masked file, unmasked at its offset, is the same part of the whole file
/// unmasked: a page is read back alone.
#[test]
fn inverse_a_part_unmasked_at_its_offset_matches_the_whole_file_unmasked() {
    let original: Vec<u8> = (0..100).collect();
    let file = KEY.applied_to_file(original.clone());

    let mut part = file[37..61].to_vec();
    KEY.apply(&mut part, 37);

    assert_eq!(part, original[37..61]);
}

/// A reader that hands out a few bytes at a time, as a file read through a small buffer.
struct TrickleReader<'bytes> {
    bytes: &'bytes [u8],
    step_bytes: usize,
}

impl Read for TrickleReader<'_> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.step_bytes.min(buffer.len()).min(self.bytes.len());
        let (given, rest) = self.bytes.split_at(count);
        buffer[..count].copy_from_slice(given);
        self.bytes = rest;
        Ok(count)
    }
}

/// The reader keeps its offset across reads of any size: the file it gives back is the
/// file unmasked from its first byte.
#[test]
fn derived_the_reader_unmasks_across_reads_of_any_size() {
    let original: Vec<u8> = (0..=255).collect();
    let file = KEY.applied_to_file(original.clone());
    for step_bytes in 1..12 {
        let trickle = TrickleReader {
            bytes: &file,
            step_bytes,
        };
        let mut read_back = Vec::new();

        ObfuscatedReader::new(trickle, KEY)
            .read_to_end(&mut read_back)
            .unwrap();

        assert_eq!(read_back, original, "steps of {step_bytes} bytes");
    }
}

#[test]
fn derived_a_random_key_is_never_none_and_differs_between_draws() {
    let first = ObfuscationKey::random().unwrap();
    let second = ObfuscationKey::random().unwrap();

    assert!(!first.is_none());
    assert_ne!(first, second);
}

/// Eight zeros mask nothing. Drawn, they are thrown away: chance would show it once in 2^64 draws.
#[test]
fn breaking_eight_zeros_that_are_drawn_make_no_key() {
    let mut draws = [[0; 8], [0; 8], [7; 8], [9; 8]].into_iter();

    let key = ObfuscationKey::drawn_from(|bytes| {
        bytes.copy_from_slice(&draws.next().unwrap());
        Ok(())
    });

    assert_eq!(key, Ok(ObfuscationKey::from_bytes([7; 8])));
    assert_eq!(draws.len(), 1, "one draw left");
}

#[test]
fn breaking_a_random_source_that_fails_makes_no_key() {
    let key = ObfuscationKey::drawn_from(|_| Err(RandomSourceFailed));

    assert_eq!(key, Err(RandomSourceFailed));
}

/// The key is noise in a log: its bytes never appear in its debug form.
#[test]
fn derived_the_debug_form_shows_no_key_byte() {
    assert_eq!(format!("{KEY:?}"), "ObfuscationKey(..)");
    assert_eq!(
        format!("{:?}", ObfuscationKey::NONE),
        "ObfuscationKey(none)"
    );
}

#[test]
fn derived_a_failed_random_source_says_what_it_could_not_draw() {
    assert_eq!(
        RandomSourceFailed.to_string(),
        "the random source failed to draw an obfuscation key"
    );
}

/// Bytes that tell each place from the others, more than a writer masks at once.
fn long_content() -> Vec<u8> {
    (0..5_000_u32).flat_map(u32::to_le_bytes).collect()
}

/// Takes at most so many bytes at each call, as a connection does.
struct TakesFew(Vec<u8>, usize);

impl Write for TakesFew {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = bytes.len().min(self.1);
        self.0.extend_from_slice(&bytes[..count]);
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[test]
fn passing_a_writer_masks_what_is_written_to_it() {
    let content = long_content();
    for taken_at_once in [1, 7, 8, 100_000] {
        let mut writer = ObfuscatedWriter::new(TakesFew(Vec::new(), taken_at_once), KEY);
        for piece in content.chunks(1_001) {
            writer.write_all(piece).unwrap();
        }
        writer.flush().unwrap();
        let written = writer.into_inner().0;
        assert!(
            written == masked_byte_by_byte(&content, 0),
            "{taken_at_once}"
        );
    }
}

/// What a writer adds at the end of a file reads with what was there.
#[test]
fn inverse_what_two_writers_write_is_read_as_one() {
    let content = long_content();
    let (first, second) = content.split_at(12_345);
    let mut file = Vec::new();
    ObfuscatedWriter::new(&mut file, KEY)
        .write_all(first)
        .unwrap();
    let end = u64::try_from(file.len()).unwrap();
    ObfuscatedWriter::starting_at(&mut file, KEY, end)
        .write_all(second)
        .unwrap();

    let mut read = Vec::new();
    ObfuscatedReader::new(file.as_slice(), KEY)
        .read_to_end(&mut read)
        .unwrap();
    assert!(read == content);
}

/// A server sends the end of a file, from any byte: what it sends cannot be sought, and is unmasked from there.
#[test]
fn passing_a_part_that_comes_alone_is_read_from_its_place() {
    let content = long_content();
    let masked = KEY.applied_to_file(content.clone());
    for start in [0, 1, 3, 8, 8_195, content.len()] {
        let start_in_file = u64::try_from(start).unwrap();
        let part = masked.get(start..).unwrap();
        let mut reader = ObfuscatedReader::starting_at(part, KEY, start_in_file);
        let mut read = Vec::new();
        reader.read_to_end(&mut read).unwrap();
        assert!(read == content[start..], "from byte {start}");
    }
}

/// The reader gives its file back where it stands, and another one goes on from there.
#[test]
fn inverse_a_file_taken_back_from_a_reader_goes_on_where_it_stands() {
    let content = long_content();
    let masked = KEY.applied_to_file(content.clone());
    let mut reader = ObfuscatedReader::new(masked.as_slice(), KEY);
    let mut first = [0; 13];
    reader.read_exact(&mut first).unwrap();
    let rest = reader.into_inner();
    assert_eq!(rest.len(), masked.len() - first.len());

    let mut read = first.to_vec();
    ObfuscatedReader::starting_at(rest, KEY, 13)
        .read_to_end(&mut read)
        .unwrap();
    assert!(read == content);
}

/// Any part is read without what comes before, from the start, from the end or from where one is.
#[test]
fn passing_a_part_is_read_where_it_is_sought() {
    let content = long_content();
    let masked = KEY.applied_to_file(content.clone());
    let mut reader = ObfuscatedReader::new(Cursor::new(masked), KEY);
    let mut part = [0; 5];
    let end = content.len();
    for (target, start) in [
        (SeekFrom::Start(10_003), 10_003),
        (SeekFrom::Current(6), 10_014),
        (SeekFrom::End(-5), end - 5),
        (SeekFrom::Start(0), 0),
    ] {
        assert_eq!(reader.seek(target).unwrap(), u64::try_from(start).unwrap());
        reader.read_exact(&mut part).unwrap();
        assert_eq!(part, content[start..start + 5], "{target:?}");
    }
}

/// A place before the start of the file: refused by the file, and the reader stays where it was.
#[test]
fn breaking_a_place_before_the_file_leaves_the_reader_where_it_was() {
    let content = long_content();
    let mut reader = ObfuscatedReader::new(Cursor::new(KEY.applied_to_file(content.clone())), KEY);
    reader.seek(SeekFrom::Start(9)).unwrap();
    let refusal = reader.seek(SeekFrom::Current(-10)).unwrap_err();
    assert_eq!(refusal.kind(), io::ErrorKind::InvalidInput);
    let mut part = [0; 3];
    reader.read_exact(&mut part).unwrap();
    assert_eq!(part, content[9..12]);
}

/// The key is noise in a log, and the bytes a writer masked last are nobody's business.
#[test]
fn derived_a_writer_shows_its_place_and_not_its_bytes() {
    let mut writer = ObfuscatedWriter::new(io::sink(), KEY);
    writer.write_all(b"abc").unwrap();
    assert_eq!(
        format!("{writer:?}"),
        "ObfuscatedWriter { inner: Sink, key: ObfuscationKey(..), offset_bytes: 3, .. }"
    );
}
