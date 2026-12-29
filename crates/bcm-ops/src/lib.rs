// Copyright (c) 2026 Buddhimal Chamod Madagedara. All rights reserved.

//! Copies, moves and deletes files without ever losing data. See ADR 0004.

pub mod admin;
pub mod batch;
pub mod cloud;
pub mod compare;
pub mod control;
pub mod diff;
pub mod duplicates;
pub mod engine;
pub mod git;
pub mod hash;
pub mod items;
pub mod journal;
pub mod plan;
pub mod queue;
pub mod rules;
pub mod sizes;
pub mod split;
mod undo;
pub mod users;
mod verify;
pub mod win;

pub use control::Control;
pub use engine::{
    Change, Choice, Conflict, Kind, Operation, Options, Problem, Report, Resume, Step, run,
};
pub use plan::{Plan, Question};
pub use queue::{Job, Phase, Queue};
