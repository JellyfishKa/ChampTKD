//! Local Wi-Fi phone controller server and offline QR code generator for ChampTKD.
//!
//! Serves a lightweight zero-install mobile web UI (`judge.html`) over HTTP + SSE so iPhone and
//! Android devices act as judge handsets (Judges 1..=5), optional timekeeper console, or live
//! call-sheet viewers — both standalone (without Rachok) and in hybrid combinations with Rachok.
#![forbid(unsafe_code)]

pub mod brackets;
pub mod qr;
pub mod server;
pub mod state;

pub use server::{
    default_bind_addr, mime_for_path, AssetLoader, CommandSink, PhoneServer, DEFAULT_PORT,
};
pub use state::{
    AttendanceStatus, PhoneAthleteInfo, PhoneBracket, PhoneBracketCell, PhoneCallEntry, PhoneRole,
    PhoneSeatInfo, PhoneServerStatus, PhoneSnapshot, PublicMatInfo,
};
