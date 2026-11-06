#![forbid(unsafe_code)]

pub mod guesses;
pub mod setup;
pub mod types;
pub use setup::*;
pub use types::*;

pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

#[cfg(test)]
mod tests {
    #[test]
    fn crate_name_matches_package() {
        assert_eq!(super::CRATE_NAME, env!("CARGO_PKG_NAME"));
    }
}
