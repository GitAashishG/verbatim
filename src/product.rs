//! Product profile. Both apps are built from this repository and share the same code.

#[cfg(not(feature = "dictate"))]
pub mod profile {
    pub const DISPLAY_NAME: &str = "Verbatim";
    pub const BINARY_NAME: &str = "verbatim";
    pub const BUNDLE_ID: &str = "com.aashishg.verbatim";
    pub const CONFIG_DIR: &str = "verbatim";
    pub const DATA_DIR: &str = "Verbatim";
    pub const INSTANCE_ENV: &str = "VERBATIM_INSTANCE";
    pub const VISIBLE_UI_ENV: &str = "VERBATIM_VISIBLE_UI";
    pub const SIMULATE_MIC_ENV: &str = "VERBATIM_SIMULATE_MIC";
    pub const SIMULATE_SPEED_ENV: &str = "VERBATIM_SIMULATE_SPEED";
}

#[cfg(feature = "dictate")]
pub mod profile {
    pub const DISPLAY_NAME: &str = "Dictate";
    pub const BINARY_NAME: &str = "dictate";
    pub const BUNDLE_ID: &str = "com.aashish.dictate";
    pub const CONFIG_DIR: &str = "dictate";
    pub const DATA_DIR: &str = "Dictate";
    pub const INSTANCE_ENV: &str = "DICTATE_INSTANCE";
    pub const VISIBLE_UI_ENV: &str = "DICTATE_VISIBLE_UI";
    pub const SIMULATE_MIC_ENV: &str = "DICTATE_SIMULATE_MIC";
    pub const SIMULATE_SPEED_ENV: &str = "DICTATE_SIMULATE_SPEED";
}

pub use profile::*;

pub fn app_label(subject: &str) -> String {
    format!("{DISPLAY_NAME} {subject}")
}
