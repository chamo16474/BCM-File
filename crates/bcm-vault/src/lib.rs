// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Locks folders with real encryption, and shreds files. See ADR 0007.

mod lock;
mod pack;
mod shred;

pub use age::secrecy;
pub use lock::{
    ENDING, Key, Locked, Opened, Originals, Unlocked, change_password, lock, remove, unlock,
};
pub use pack::Inside;
pub use shred::{Medium, Shredded, medium, refuse, shred};

pub use bcm_ops::Control;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the password or recovery key is wrong")]
    WrongKey,
    #[error("the locked file is damaged: {0}")]
    Damaged(String),
    #[error("{0}")]
    Refused(String),
    #[error("stopped")]
    Cancelled,
    #[error("{0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

impl From<windows::core::Error> for Error {
    fn from(error: windows::core::Error) -> Self {
        Self::Io(error.into())
    }
}
