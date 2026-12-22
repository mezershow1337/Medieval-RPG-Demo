//! Подмена шейдеров для замеров: `MRPG_SHADERS=<папка>`.
//!
//! Шейдеры игры и Bevy вшиты в программу, и каждая проба на видеокарте игрока требовала новой
//! сборки. С этой переменной шейдеры из папки заменяют вшитые при запуске. Файлы лежат под теми
//! же путями, что внутри программы: `medieval_rpg/shaders/surface.wesl`,
//! `bevy_pbr/render/pbr_lighting.wesl`. Без переменной ничего не меняется.

use std::path::{Path, PathBuf};

use bevy::asset::io::embedded::EmbeddedAssetRegistry;
use bevy::prelude::*;

pub struct ShaderOverridePlugin;

impl Plugin for ShaderOverridePlugin {
    fn build(&self, _app: &mut App) {}

    // В `finish`: шейдеры Bevy и игры к этому времени уже вшиты, а конвейеры ещё не собирались.
    fn finish(&self, app: &mut App) {
        let Some(dir) = std::env::var_os("MRPG_SHADERS").map(PathBuf::from) else { return };
        let files = shader_files(&dir);
        if files.is_empty() {
            warn!("Подмена шейдеров: в {} нет файлов .wesl и .wgsl", dir.display());
        }
        for path in files {
            match std::fs::read(dir.join(&path)) {
                Ok(bytes) => {
                    app.world().resource::<EmbeddedAssetRegistry>().insert_asset(path.clone(), &path, bytes);
                    // Bevy часть своих шейдеров начинает читать сразу — перечитываем.
                    let name = path.to_string_lossy().replace('\\', "/");
                    app.world().resource::<AssetServer>().reload(format!("embedded://{name}"));
                    info!("Подмена шейдеров: {name}");
                }
                Err(e) => warn!("Подмена шейдеров: {} не прочитать: {e}", path.display()),
            }
        }
    }
}

/// Пути шейдеров в папке и её подпапках, от самой папки.
fn shader_files(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    let mut open = vec![PathBuf::new()];
    while let Some(sub) = open.pop() {
        for entry in std::fs::read_dir(dir.join(&sub)).into_iter().flatten().flatten() {
            let path = sub.join(entry.file_name());
            if dir.join(&path).is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|e| e == "wesl" || e == "wgsl") {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_shaders_in_subfolders() {
        let dir = std::env::temp_dir().join(format!("mrpg-shaders-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("bevy_pbr/render")).unwrap();
        std::fs::create_dir_all(dir.join("medieval_rpg/shaders")).unwrap();
        for f in ["bevy_pbr/render/pbr_lighting.wesl", "medieval_rpg/shaders/surface.wesl", "medieval_rpg/readme.txt"] {
            std::fs::write(dir.join(f), "x").unwrap();
        }
        let found = shader_files(&dir);
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(found, [Path::new("bevy_pbr/render/pbr_lighting.wesl"), Path::new("medieval_rpg/shaders/surface.wesl")]);
        assert!(shader_files(Path::new("/нет-такой-папки")).is_empty());
    }
}
