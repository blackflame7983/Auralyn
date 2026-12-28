//! 画面で使うアイコン。GPUI Kit の既定の組に無いものだけを足す（全部の Lucide を入れると実行ファイルが大きくなる）。

use std::borrow::Cow;

use gpui_kit::assets::{icon_assets, Assets};
use gpui_kit::{AssetSource, Result, SharedString};

icon_assets!(
    Extra,
    [
        House,
        AudioLines,
        Puzzle,
        Cable,
        ListChecks,
        Music,
        SlidersHorizontal,
        AudioWaveform,
        ListMusic,
        Sparkles,
        Wind,
        WandSparkles,
        Orbit,
        Speech,
        Shield,
        ShieldCheck,
        Radio,
        Headphones,
        MicVocal,
        MicOff,
        VolumeX,
        Layers,
        FolderSearch,
        Languages,
        Monitor,
        Keyboard,
        Stethoscope,
        LifeBuoy,
        Cast,
        SquarePen,
        Trash,
        Lock,
        LockOpen,
        GripVertical,
        Clock,
        Save,
        Pencil,
        Download,
        Upload,
        ExternalLink,
    ]
);

pub struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(bytes) = Extra.load(path)? {
            return Ok(Some(bytes));
        }
        Assets.load(path)
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(Extra.list(path)?);
        paths.sort();
        paths.dedup();
        Ok(paths)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui_kit::assets::IconName;
    use std::path::Path;

    fn used_icons(dir: &Path, found: &mut Vec<String>) {
        for entry in std::fs::read_dir(dir).expect("src を読めない") {
            let path = entry.expect("src を読めない").path();
            if path.is_dir() {
                used_icons(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = std::fs::read_to_string(&path).expect("ソースを読めない");
                for rest in text.split("IconName::").skip(1) {
                    let name: String = rest
                        .chars()
                        .take_while(|c| c.is_ascii_alphanumeric())
                        .collect();
                    // `IconName::ALL` のような定数は除く。
                    if name.starts_with(|c: char| c.is_ascii_uppercase())
                        && name.chars().any(|c| c.is_ascii_lowercase())
                    {
                        found.push(name);
                    }
                }
            }
        }
    }

    /// 使っているアイコンが、既定の組か `Extra` のどちらかに入っている（無いと描かれず、ログに出るだけ）。
    #[test]
    fn every_used_icon_is_bundled() {
        let mut names = Vec::new();
        used_icons(
            &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
            &mut names,
        );
        names.sort();
        names.dedup();
        assert!(names.len() > 10, "アイコンの使い方を見つけられない");
        let missing: Vec<String> = names
            .into_iter()
            .filter(|name| {
                let icon = IconName::ALL
                    .iter()
                    .find(|icon| format!("{icon:?}") == *name);
                !icon.is_some_and(|icon| matches!(AppAssets.load(&icon.path()), Ok(Some(_))))
            })
            .collect();
        assert!(
            missing.is_empty(),
            "assets.rs の Extra に足すアイコン：{missing:?}"
        );
    }
}
