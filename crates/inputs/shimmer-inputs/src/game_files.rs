//! Where installed games are: Steam, the Epic Games launcher and the Microsoft Store.

use serde_json::Value;
use std::path::{Path, PathBuf};

/// Steam's folder, then the libraries listed in its `steamapps/libraryfolders.vdf`.
fn libraries(steam: &Path) -> impl Iterator<Item = PathBuf> {
    let list = std::fs::read_to_string(steam.join("steamapps").join("libraryfolders.vdf"))
        .unwrap_or_default();
    let libraries: Vec<PathBuf> = list
        .lines()
        .filter_map(|l| {
            let mut parts = l.split('"').skip(1).step_by(2);
            if parts.next()? != "path" {
                return None;
            }
            Some(PathBuf::from(parts.next()?.replace("\\\\", "\\")))
        })
        .collect();
    std::iter::once(steam.to_path_buf()).chain(libraries)
}

/// `folder` in the first of Steam's library folders that has it.
pub(crate) fn in_steam(steam: &Path, folder: &str) -> Option<PathBuf> {
    libraries(steam)
        .map(|lib| lib.join(folder))
        .find(|f| f.is_dir())
}

/// Whether Steam has one of the apps with these IDs installed.
pub(crate) fn steam_has(steam: &Path, ids: &[&str]) -> bool {
    libraries(steam).any(|lib| {
        let apps = lib.join("steamapps");
        (ids.iter()).any(|id| apps.join(format!("appmanifest_{id}.acf")).is_file())
    })
}

/// Whether the Microsoft Store has one of these packages installed for the user.
pub(crate) fn store_has(packages: &[&str]) -> bool {
    #[cfg(feature = "sim")]
    let folder = Some(shimmer_platform::sim::dir().join("Packages"));
    #[cfg(not(feature = "sim"))]
    let folder = std::env::var_os("LOCALAPPDATA").map(|l| Path::new(&l).join("Packages"));
    folder.is_some_and(|f| packages.iter().any(|p| f.join(p).is_dir()))
}

/// The folder of a game from the Epic Games launcher, by its app name or the start of its title in
/// lower case.
pub(crate) fn in_epic(app: &str, title: &str) -> Option<PathBuf> {
    #[cfg(feature = "sim")]
    let manifests = Some(shimmer_platform::sim::dir().join("Epic"));
    #[cfg(not(feature = "sim"))]
    let manifests = std::env::var_os("ProgramData")
        .map(|d| PathBuf::from(d).join(r"Epic\EpicGamesLauncher\Data\Manifests"));
    from_manifests(&manifests?, app, title)
}

/// The same from the launcher's manifests (`*.item`, JSON) in a folder.
fn from_manifests(manifests: &Path, app: &str, title: &str) -> Option<PathBuf> {
    std::fs::read_dir(manifests)
        .ok()?
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "item"))
        .find_map(|e| {
            let v: Value = serde_json::from_slice(&std::fs::read(e.path()).ok()?).ok()?;
            let named = v["DisplayName"]
                .as_str()
                .is_some_and(|n| n.to_lowercase().starts_with(title));
            (v["AppName"] == app || named)
                .then(|| v["InstallLocation"].as_str().map(PathBuf::from))
                .flatten()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_epic_game_is_found_from_its_manifest() {
        let dir = std::env::temp_dir().join(format!("shimmer-epic-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("A.item"), r#"{"AppName":"Other","DisplayName":"Another game","InstallLocation":"D:\\Games\\Other"}"#).unwrap();
        std::fs::write(dir.join("notes.txt"), "not a manifest").unwrap();
        assert_eq!(
            from_manifests(&dir, "Sugar", "rocket league"),
            None,
            "no Rocket League among the games"
        );
        std::fs::write(dir.join("B.item"), r#"{"AppName":"Sugar","DisplayName":"Rocket League®","InstallLocation":"D:\\Games\\rocketleague"}"#).unwrap();
        assert_eq!(
            from_manifests(&dir, "Sugar", "rocket league"),
            Some(PathBuf::from(r"D:\Games\rocketleague"))
        );
        assert_eq!(
            from_manifests(&dir.join("missing"), "Sugar", "rocket league"),
            None
        );
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn steam_games_are_found_in_every_library() {
        let root = std::env::temp_dir().join(format!("shimmer-library-{}", std::process::id()));
        let (steam, library) = (root.join("Steam"), root.join("Library"));
        std::fs::create_dir_all(steam.join("steamapps")).unwrap();
        std::fs::create_dir_all(library.join(r"steamapps\common\A game")).unwrap();
        let path = library.display().to_string().replace('\\', "\\\\");
        let list = format!("\"libraryfolders\"\n{{\n\t\"path\"\t\t\"{path}\"\n}}\n");
        std::fs::write(steam.join(r"steamapps\libraryfolders.vdf"), list).unwrap();
        let game = r"steamapps\common\A game";
        assert_eq!(in_steam(&steam, game), Some(library.join(game)));
        assert_eq!(in_steam(&steam, r"steamapps\common\Another"), None);
        assert!(!steam_has(&steam, &["7", "8"]));
        std::fs::write(library.join(r"steamapps\appmanifest_8.acf"), "").unwrap();
        assert!(steam_has(&steam, &["7", "8"]) && !steam_has(&steam, &["7"]));
        std::fs::remove_dir_all(&root).unwrap();
    }
}
