# Changelog

Versions follow [semantic versioning](https://semver.org).

## 1.0.0

First version. Masks files as Bitcoin nodes mask theirs, so that an antivirus does not find in them the signature of a virus.

- Mask or unmask bytes in place, wherever they stand in their file: `ObfuscationKey::apply`.
- Mask or unmask a whole file held in memory: `ObfuscationKey::applied_to_file`.
- Read a masked file as a plain one with `ObfuscatedReader`, and seek in it: any part is read without what comes before.
- Write a masked file as you go with `ObfuscatedWriter`, and take the file back with `into_inner`.
- Start in the middle of a file with `starting_at`, to add to its end or to read a part that came alone.
- Get the key of a folder with `read_or_create_key_file`: drawn the first time, and the same for programs that start together.
- Read a key file with `read_key_file`, which answers `None` when there is none.
- Create a key file with `create_key_file`: synced to the disk, and never in the place of another one.
- Read a key from the bytes of a key file with `key_of_contents`.
- Remove what a program killed while it created a key left behind, with `remove_unfinished_key_files`.
- Make a key from eight bytes with `ObfuscationKey::from_bytes`, draw one with `random`, and get its bytes with `as_bytes`.
- Read files that are not masked in the same way with `ObfuscationKey::NONE`, and recognize that key with `is_none`.
- Read the block files of a Bitcoin node, masked with the key of its `xor.dat`.
- Learn why a key file is refused from `KeyFileError`: wrong length, not a file, a link to nothing, or the system failing.
- It hides nothing from a person: the key is beside the files. To keep something secret, encrypt it.
- Rust 1.89 or later, on Linux, macOS and Windows, without `unsafe` code.
