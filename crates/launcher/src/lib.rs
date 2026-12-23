//! What the terminal and the interface share: the session, Steam and Proton,
//! playing, and the engine behind `faro_api::Backend`.

pub mod backend;
pub mod launch;
pub mod login;
pub mod place;
pub mod play;
pub mod session;
pub mod steam;
#[cfg(test)]
mod testing;

pub use faro_engine::LANGUAGES;
