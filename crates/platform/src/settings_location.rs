//! Where the settings file lives.
//!
//! The roaming application data folder is deliberately not used. These settings describe
//! this machine's scheduled task and this machine's memory, so copying them to another
//! computer would describe a machine that is not there.

use std::path::PathBuf;

/// The folder under the local application data directory.
pub const FOLDER_NAME: &str = "Norlith Cleaner";

/// The settings file name.
pub const FILE_NAME: &str = "settings.json";

/// The full path of the settings file for the current user.
pub fn default_path() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    local.join(FOLDER_NAME).join(FILE_NAME)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_path_sits_under_local_app_data() {
        let path = default_path();
        assert_eq!(path.file_name().unwrap(), "settings.json");
        assert_eq!(
            path.parent().unwrap().file_name().unwrap(),
            "Norlith Cleaner"
        );
    }
}
