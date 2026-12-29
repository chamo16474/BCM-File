// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Finds files by name, details and content. The index is only in memory and in one file of
//! ours. Contents of online-only files are never read.

pub mod content;
pub mod index;
mod names;
pub mod query;
pub mod service;

pub use index::{Found, Hit, Index};
pub use query::{Query, QueryError};
pub use service::Service;
