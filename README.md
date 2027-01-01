# bitcoin2050-obfuscation

[![tests](https://github.com/bitcoin-2050/obfuscation/actions/workflows/tests.yml/badge.svg?branch=main)](https://github.com/bitcoin-2050/obfuscation/actions/workflows/tests.yml) [![crates.io](https://img.shields.io/crates/v/bitcoin2050-obfuscation)](https://crates.io/crates/bitcoin2050-obfuscation) [![docs.rs](https://img.shields.io/docsrs/bitcoin2050-obfuscation)](https://docs.rs/bitcoin2050-obfuscation) [![license](https://img.shields.io/badge/license-Apache--2.0-blue)](https://github.com/bitcoin-2050/obfuscation/blob/main/LICENSE)

![bitcoin2050-obfuscation masks a file sent by a stranger before it is written, so that the signature of a virus is not there to be found, and reads it back.](https://bitcoin2050.org/pictures/obfuscation/cover.svg)

An upload, an attachment or a log holds bytes chosen by strangers. The signature of a virus can be among them, and an antivirus then removes your file. This crate writes such files masked, so that the signature is not there to be found, and reads them back. Bitcoin nodes do it to their block files since version 28.0, in 2024: it [reads those too](#read-the-block-files-of-a-node).

```sh
cargo add bitcoin2050-obfuscation
```

Paste this in `src/main.rs`, then `cargo run --release`:

```rust,no_run
use std::path::Path;

use bitcoin2050_obfuscation::read_or_create_key_file;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let key = read_or_create_key_file(Path::new("xor.dat"))?; // drawn the first time, then read

    std::fs::write("upload", key.applied_to_file(b"what a stranger sent".to_vec()))?;
    println!("on the disk: {}", std::fs::read("upload")?.escape_ascii());

    let bytes = key.applied_to_file(std::fs::read("upload")?);
    println!("read back: {}", String::from_utf8(bytes)?);
    Ok(())
}
```

The first line is another one for each key:

```text
on the disk: cE_*\x05BV\x11`__0BF\x04BgHP*
read back: what a stranger sent
```

**It is not encryption**: the key is in `xor.dat`, beside the files. **Copy `xor.dat` with them**: it is what reads them back.

| You want to | Look at |
| --- | --- |
| mask the uploads of a server | [the files of a folder](#mask-the-files-of-a-folder) |
| mask a file as it is written, or add to its end | [a large file](#write-a-large-file) |
| read one part of a masked file | [a small part](#read-a-small-part-of-a-large-file) |
| read the blocks that a Bitcoin node keeps | [its block files](#read-the-block-files-of-a-node) |
| know what it does not protect from | [limits](#limits) |

**Want a whole program?** The [cookbook](https://bitcoin2050.org/cookbook/obfuscation/) has whole programs made with this crate, to run as they are and to take in your project: [recipes](#recipes).

| | **This crate** | One byte at a time | |
| --- | ---: | ---: | ---: |
| Mask 1 MiB | **14.7 µs** | 301 µs | 20× faster |
| Mask 1 KiB | **16.2 ns** | 303 ns | 19× faster |

The other side is the loop that most people write, a byte at a time. Written over words of eight bytes, it goes as fast as this crate, which brings the rest: one key for all the programs of a folder, readers and writers that start anywhere in a file, and a damaged key that is told. One thread of a 64-bit ARM processor. Measure it again: `cargo bench`. Built with `lto = "fat"` and `codegen-units = 1`: put both in the `[profile.release]` of your program to get these times.

<!-- x86-64 -->
The same on an x86-64 processor:

| | **This crate** | One byte at a time | |
| --- | ---: | ---: | ---: |
| Mask 1 MiB | **23.1 µs** | 469 µs | 20× faster |
| Mask 1 KiB | **25 ns** | 489 ns | 20× faster |

<!-- end of x86-64 -->

## Mask the files of a folder

![One key masks every file of a folder, and the same key gives each one back.](https://bitcoin2050.org/pictures/obfuscation/folder.svg)

One key serves a whole folder. Save each file through it, and read each one back with it:

```rust
use std::error::Error;
use std::path::Path;

use bitcoin2050_obfuscation::{read_key_file, read_or_create_key_file};

fn save(folder: &Path, name: &str, bytes: Vec<u8>) -> Result<(), Box<dyn Error>> {
    // Drawn the first time, and kept beside the files. When files are there already and the key is not, stop, as `load`.
    let key = read_or_create_key_file(&folder.join("xor.dat"))?;
    std::fs::write(folder.join(name), key.applied_to_file(bytes))?;
    Ok(())
}

fn load(folder: &Path, name: &str) -> Result<Vec<u8>, Box<dyn Error>> {
    let key = read_key_file(&folder.join("xor.dat"))?.ok_or("xor.dat is gone: put it back from a copy")?;
    Ok(key.applied_to_file(std::fs::read(folder.join(name))?))
}
```

Each byte of the file is combined with one of the eight bytes of the key by an exclusive or (XOR): done twice, it gives the byte back, so the same call masks and unmasks. It hides nothing from a person: the key is beside the files.

**Copy `xor.dat` with the files.** If it is lost, `read_or_create_key_file` draws another one: a program that already has files there asks with `read_key_file`, as `load` does, and stops when there is none.

Several programs can start together: they all get the same key, and one that exists is never replaced. A key of eight zeros masks nothing: that is `ObfuscationKey::NONE`. `random` never draws it, but `read_key_file` gives the key that is in the file: a program that must mask its files refuses one whose `is_none()` is true.

A program killed while it creates the key may leave a file beside it, named `xor.dat.new-` and sixteen hexadecimal digits, as `xor.dat.new-3f9a01c27be4d856`. On a disk without hard links, a USB stick for one, it may also leave a folder named `xor.dat.first`, or `xor.dat.first-` and such digits. They hold nothing of use: remove them when you see them. If `xor.dat` was not there yet, the next program that asks for the key does it.

## Write a large file

A large file is masked as it is written. This adds what `source` holds to the end of a file, whether it exists or not:

```rust
use std::fs::OpenOptions;
use std::io::{Read, Result, copy};
use std::path::Path;

use bitcoin2050_obfuscation::{ObfuscatedWriter, ObfuscationKey};

fn append(source: &mut impl Read, path: &Path, key: ObfuscationKey) -> Result<()> {
    let file = OpenOptions::new().create(true).append(true).open(path)?;
    file.lock()?; // until the file is closed
    let end = file.metadata()?.len();
    copy(source, &mut ObfuscatedWriter::starting_at(file, key, end))?;
    Ok(())
}
```

Each byte is masked by its place in the file, so two programs must not add to one file at the same moment: the second would mask its bytes for a place already taken. `lock` makes it wait.

## Read a small part of a large file

![The reader goes to the part that you ask for, and unmasks nothing before it.](https://bitcoin2050.org/pictures/obfuscation/small-part.svg)

No need to unmask what comes before. The reader goes where you ask:

```rust
use std::fs::File;
use std::io::{Read, Result, Seek, SeekFrom};

use bitcoin2050_obfuscation::ObfuscatedReader;

/// The header of the block that starts at `offset`: its first 80 bytes.
fn read_header(file: &mut ObfuscatedReader<File>, offset: u64) -> Result<[u8; 80]> {
    let mut header = [0; 80];
    file.seek(SeekFrom::Start(offset))?;
    file.read_exact(&mut header)?;
    Ok(header)
}
```

A part that comes alone, such as the answer of a server that was asked for the end of a file, cannot be sought: give its place to `ObfuscatedReader::starting_at`. If you read the bytes yourself, `key.apply(&mut bytes, offset)` unmasks them: give it the place where they start in their file.

## Read the block files of a node

Anyone can put the signature of a virus in a Bitcoin transaction, and it ends up in the block files of every node. A node installed since version 28.0 masks them, unless it was told not to.

This program goes through a block file, block after block. The key is in `blocks/xor.dat`; an older node has none, and its files are as they are:

```rust,no_run
use std::fs::File;
use std::io::{BufReader, Read};
use std::path::Path;

use bitcoin2050_obfuscation::{ObfuscatedReader, ObfuscationKey, read_key_file};

/// What comes before each block of the main network.
const MAINNET: [u8; 4] = [0xf9, 0xbe, 0xb4, 0xd9];

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let blocks = Path::new("/home/me/.bitcoin/blocks");
    let key = read_key_file(&blocks.join("xor.dat"))?.unwrap_or(ObfuscationKey::NONE);
    let file = BufReader::new(File::open(blocks.join("blk00000.dat"))?);
    let mut plain = ObfuscatedReader::new(file, key);

    loop {
        // Four bytes that name the network, four for the size of the block, then the block.
        let mut heading = [0; 8];
        if plain.read_exact(&mut heading).is_err() || heading[..4] != MAINNET {
            return Ok(()); // the end: see below
        }
        let size = u32::from_le_bytes([heading[4], heading[5], heading[6], heading[7]]);
        let mut block = vec![0; size as usize];
        plain.read_exact(&mut block)?;
        println!("a block of {size} bytes");
    }
}
```

The last file of a node ends with room kept for the next blocks: zeros, which were never masked. Unmasked with the rest, they come out as the key, repeated. Stop, as here, at the first heading that does not name the network.

The node can be running or stopped. The other networks have their own four bytes:

| Network | Before each block |
| --- | --- |
| Main network | `f9 be b4 d9` |
| Testnet3 | `0b 11 09 07` |
| Testnet4 | `1c 16 3f 28` |
| Signet | `0a 03 cf 40` |
| Regtest | `fa bf b5 da` |

`xor.dat` is for the files `blk*.dat` and `rev*.dat`. The other folders of a node, `chainstate` for one, have keys of their own, kept in their databases.

To get the blocks in the order of the chain, with their hashes, take [`bitcoin2050-block-files`](https://github.com/bitcoin-2050/block-files): it is built on this crate.

A block file takes 128 MB: the reader unmasks it as you read it.

## When the key file is damaged

A key file that is cut or too long is refused, with its name and the reason:

```rust
use std::path::Path;

use bitcoin2050_obfuscation::key_of_contents;

fn main() {
    let error = key_of_contents(Path::new("xor.dat"), &[1, 2, 3]).unwrap_err();
    assert_eq!(error.to_string(), "obfuscation key xor.dat holds 3 bytes, not 8");
}
```

## Recipes

Whole programs made with this crate, to run as they are and to take in your project: `cookbook play join-folders` shows the first one at work, once you have [the command](https://bitcoin2050.org/cookbook/#play-one).

| You want to | Take |
| --- | --- |
| bring two folders into one | [join-folders](https://bitcoin2050.org/cookbook/obfuscation/join-folders/) |
| keep the files that strangers send | [keep-uploads](https://bitcoin2050.org/cookbook/obfuscation/keep-uploads/) |
| copy the block files as other programs read them | [readable-copy](https://bitcoin2050.org/cookbook/obfuscation/readable-copy/) |
| play a masked video from any moment | [serve-videos](https://bitcoin2050.org/cookbook/obfuscation/serve-videos/) |
| write a log that no antivirus removes | [shared-log](https://bitcoin2050.org/cookbook/obfuscation/shared-log/) |

[Every recipe](https://bitcoin2050.org/cookbook/all/) of the book, by trade or by a word.

## Check it yourself

It takes a few seconds.

```sh
git clone https://github.com/bitcoin-2050/obfuscation && cd obfuscation
cargo test
```

- Masking at every offset gives the bytes of a loop that goes one byte at a time, the obvious way.
- A file masked by another program is read back.
- A key file cut short or too long is refused with its reason, and a key that exists is never replaced.
- What a writer masks, by pieces of any length, is what the obvious loop gives, and a reader gives it back from any place.
- Eight programs that ask for a new key at the same moment all hold the same one.

To read the code, start with `src/lib.rs`: the masking is there, and `src/key_file.rs` holds the rest.

## Limits

It hides nothing: the key is beside the files, and whoever reads the disk reads both. To keep something secret, encrypt it.

Nor does it need the key to be opened. Many files start with eight bytes that everybody knows, those of a PNG or of a log of yours: an exclusive or with them gives the key back. That saves you when you have lost `xor.dat`. It also means that removing `xor.dat` erases nothing.

Rust 1.89 or later, on Linux, macOS and Windows.

## License

Copyright 2026 Mounir R'Quiba. Apache License 2.0: keep the LICENSE and NOTICE files if you reuse this code.

To report a bug or send a change, read [CONTRIBUTING.md](CONTRIBUTING.md) first. Part of [Bitcoin 2050](https://bitcoin2050.org).
