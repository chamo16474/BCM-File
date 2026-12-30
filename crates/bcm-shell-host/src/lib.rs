// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Talks to the shell host, a separate process for everything that can load third-party
//! shell extensions. If one of them hangs or crashes, only that process ends.

pub mod client;
pub mod wire;

pub use client::{HostError, ShellClient};
pub use wire::{BinItem, Mapping, MenuItem, NetworkAction, Picture, Refusal, Request, Response};
