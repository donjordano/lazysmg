use std::{error::Error, path::Path};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
pub struct JunkPathsConfig {
    #[serde(default)]
    macos: JunkPathsSection,
    #[serde(default)]
    linux: JunkPathsSection,
    #[serde(default)]
    windows: JunkPathsSection,
}

#[derive(Debug, Default, Deserialize)]
struct JunkPathsSection {
    paths: Vec<String>,
}

/// Load junk paths from the built-in TOML configuration file
pub fn load_junk_paths_config() -> Result<JunkPathsConfig, Box<dyn Error>> {
    // Embedded at build time so the binary works without the source tree.
    Ok(toml::from_str(include_str!("junk_paths.toml"))?)
}

/// Get junk paths for the current OS, with expanded home directories
pub fn get_junk_paths_for_current_os() -> Result<Vec<String>, Box<dyn Error>> {
    let config = load_junk_paths_config()?;

    // Get paths for the current OS
    let paths = if cfg!(target_os = "macos") {
        config.macos.paths
    } else if cfg!(target_os = "windows") {
        config.windows.paths
    } else {
        config.linux.paths
    };

    // Expand a leading ~/
    let expanded_paths = paths.iter()
        .map(|p| expand_home(p))
        .filter(|p| Path::new(p).exists())
        .collect();

    Ok(expanded_paths)
}

fn expand_home(path: &str) -> String {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => Path::new(&home).join(rest).to_string_lossy().into_owned(),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn expand_home_only_touches_a_leading_tilde_slash() {
        let home = std::env::var("HOME").unwrap();
        assert_eq!(expand_home("~/x/"), format!("{}/x/", home.trim_end_matches('/')));
        assert_eq!(expand_home("/var/~/x"), "/var/~/x");
    }
}
