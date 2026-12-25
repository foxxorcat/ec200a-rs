//! `ec200a-sys` — fixed OSLO addresses and C-ABI bindings for the EC200A (ASR1803S).
//!
//! Every address in this crate belongs to **BETA0002 / BETA0905** (release tag
//! `BETA0002`, FBF `EC200ACNHAR01A01M16_OCPU_QPY_BETA0905_fbf.bin`, 9,534,100 B,
//! OSLO = `FALCON_CP_MIFI_TX_lzma.bin`, 6,111,232 B, APP window `0x60000`).
//!
//! The OSLO build is a different memory image from BETA0001 / BETA0606
//! (FBF 9,418,516 B, window `0x5C000`, resolver slot `0x04000092`), so mixing
//! the two bases jumps into unrelated code.  See `docs/boot_abi.md` and
//! `docs/memory_map.md`.
//!
//! Layout of this crate:
//! * [`addr`]  — fixed OSLO / RAM addresses and version fingerprints.
//! * [`diag`]  — retained-RAM diagnostic block at `0x07C7F100`.
//! * [`ffi`]   — `extern "C"` declarations of OSLO firmware functions, bound
//!               to their absolute addresses by tiny interworking stubs.
//! * [`resolver`] — dynamic lookup of the 474 OSLO exports through the
//!               `ql_sym_lookup` resolver reached from the hand-off `r0`.

#![no_std]

pub mod addr;
pub mod diag;
pub mod ffi;
pub mod resolver;
