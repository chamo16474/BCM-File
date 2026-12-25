// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Files on servers and devices: SFTP, FTP, WebDAV, S3, and phones. Everything that is secret or
//! signed is the work of Windows: its OpenSSH program, its HTTPS and TLS, and its Credential
//! Manager. This crate speaks about files.

mod dav;
mod ftp;
mod http;
mod phone;
mod s3;
pub mod secret;
mod server;
mod sftp;
mod storage;
mod time;
mod transfer;
mod wpd;
mod xml;

pub use server::{Scheme, Server};
pub use storage::{Client, Item, Kind};
pub use transfer::{Transfer, delete, download, upload};
pub use wpd::phones;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("the connection ended. {0}")]
    Ended(String),
    #[error("the answer of the server makes no sense")]
    NotUnderstood,
    #[error("the user name or the password is wrong")]
    Login,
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
