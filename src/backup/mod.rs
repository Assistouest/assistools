//! Création et contrôle des archives personnelles, indépendants de l'interface.

pub mod create;
mod platform;
pub mod scan;
pub mod sources;
mod verify;

pub const ARCHIVE_COMMENT: &str = "Assistools complete backup";

#[cfg(all(test, windows))]
mod cloud_test;
