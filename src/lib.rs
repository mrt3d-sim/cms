//! Content service of MRT3D Sim.
//! Concept/demo — not an official MRT Jakarta product. All operational data is simulated.
//!
//! The feature `ssr` (default) is the server. With `hydrate` instead, this is the code that runs in the browser: the
//! islands, and the checks they share with the server.

// The view types of Leptos are nested deeply.
#![recursion_limit = "256"]

pub mod content;
mod icons;
mod islands;
pub mod rich;
pub mod validate;

#[cfg(feature = "ssr")]
mod admin;
#[cfg(feature = "ssr")]
pub mod auth;
#[cfg(feature = "ssr")]
pub mod config;
#[cfg(feature = "ssr")]
mod copied;
#[cfg(feature = "ssr")]
mod delivery;
#[cfg(feature = "ssr")]
mod diff;
#[cfg(feature = "ssr")]
pub mod feedback;
#[cfg(feature = "ssr")]
mod i18n;
#[cfg(feature = "ssr")]
mod limit;
#[cfg(feature = "ssr")]
pub mod log;
#[cfg(feature = "ssr")]
pub mod push;
#[cfg(feature = "ssr")]
mod server;
#[cfg(feature = "ssr")]
pub mod store;
#[cfg(feature = "ssr")]
mod turnstile;
#[cfg(feature = "ssr")]
mod upgrade;

#[cfg(feature = "ssr")]
pub use server::{ANSWER_TIMEOUT, migrate, router};
#[cfg(feature = "ssr")]
use server::{App, answer, attempt};

/// Leptos' script calls this first, and then the function of every island in the page.
#[cfg(feature = "hydrate")]
#[wasm_bindgen::prelude::wasm_bindgen]
pub fn hydrate() {
    leptos::mount::hydrate_islands();
}
