//! `zerovc-core`: 100% UI-independent Rust core for ZeroVC.
//! Owns REST API, WebSocket gateway, SQLite & OS Keyring storage, native `vodozemac` E2EE,
//! browser loopback OAuth, domain state, and broadcast `CoreEvent` stream.
//! Designed so both `zerovc-gpui` (desktop) and future UniFFI bindings (Android) consume it cleanly.

pub mod api;
pub mod auth;
pub mod crypto;
pub mod events;
pub mod state;
pub mod storage;
pub mod types;
pub mod updater;
pub mod ws;
