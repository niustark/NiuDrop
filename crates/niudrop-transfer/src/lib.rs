// SPDX-License-Identifier: GPL-2.0-only
//! Shared transfer primitives for NekoDrop protocols.
pub mod atomic;
pub mod disk;
pub mod media;
pub mod names;
pub mod paths;
pub mod progress;
pub mod store;
pub mod time;

#[cfg(test)]
mod tests;
