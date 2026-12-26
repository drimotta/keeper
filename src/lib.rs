// SPDX-License-Identifier: GPL-3.0-or-later

//! Keeper: pure signal-processing library for musical key and tempo (BPM)
//! detection without statistical or machine-learning models.

#![forbid(unsafe_code)]

pub mod audio;
pub mod dsp;
pub mod error;
pub mod key;
pub mod tempo;

pub use error::KeeperError;
