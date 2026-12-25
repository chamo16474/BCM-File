// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Files on servers over SFTP. The OpenSSH program of Windows does everything that is secret
//! or signed: it checks the server, and uses the keys and settings of the user. This crate
//! only speaks about files, through the pipes of that program.

mod server;
mod sftp;
mod transfer;

pub use server::Server;
pub use sftp::{Client, Item, Kind};
pub use transfer::{Transfer, delete, download, upload};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the connection ended. {0}")]
    Ended(String),
    #[error("the server sent something that is not SFTP")]
    NotUnderstood,
    #[error("there is no such file or folder")]
    NotFound,
    #[error("the server does not allow it")]
    Denied,
    #[error("the server refused: {0}")]
    Refused(String),
    #[error("{0}")]
    Local(String),
    #[error("stopped")]
    Cancelled,
}

pub type Result<T> = std::result::Result<T, Error>;
