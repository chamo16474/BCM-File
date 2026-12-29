// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Reads folders, drives and cloud state. Everything here may block, so none of it may be
//! called on the UI thread. Nothing here changes the disk or opens file contents.

pub mod arrange;
pub mod disk;
pub mod entry;
pub mod journal;
pub mod listing;
pub mod path;
pub mod places;
pub mod security;
pub mod shares;
pub mod walk;
pub mod watch;
pub mod worker;
