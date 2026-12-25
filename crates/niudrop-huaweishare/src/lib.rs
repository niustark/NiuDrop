// SPDX-License-Identifier: GPL-3.0-only
// NiuDrop Huawei Share worker. Protocol behaviour reimplemented in Rust from
// anDrop (https://github.com/TakeruF/androp, GPL-3.0-only); revised 2026-12-23.
pub mod dfile;
pub mod discovery;
pub mod files;
pub mod handshake;
pub mod identity;
pub mod receive;
pub mod selftest;
pub mod send;
pub mod wire;
