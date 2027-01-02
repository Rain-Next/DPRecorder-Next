//! DPRecorder-Next 转谱工具核心库（与桌面 DPR 共用同一份实现）。

#[path = "../../../DPR/src-tauri/src/dpe/berry.rs"]
pub mod berry;
#[path = "../../../DPR/src-tauri/src/dpe/malody.rs"]
pub mod malody;
#[path = "../../../DPR/src-tauri/src/dpe/pjsk.rs"]
pub mod pjsk;
#[path = "../../../DPR/src-tauri/src/dpe/rizline.rs"]
pub mod rizline;
#[path = "../../../DPR/src-tauri/src/dpe/temp.rs"]
pub mod temp;

use anyhow::{bail, Context, Result};
use std::{
    io::{Cursor, Write},
    path::Path,
};
use zip::{write::FileOptions, CompressionMethod, ZipWriter};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ToolKind {
    Berry,
    Pjsk,
    Malody,
    Rizline,
}

impl ToolKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Berry => "Berry Melody",
            Self::Pjsk => "PJSK",
            Self::Malody => "Malody",
            Self::Rizline => "Rizline",
        }
    }

    pub fn output_dir(self, base: &Path) -> std::path::PathBuf {
        base.join("dpe").join(match self {
            Self::Berry => "berry",
            Self::Pjsk => "pjsk",
            Self::Malody => "malody",
            Self::Rizline => "rizline",
        })
    }
}

fn write_pez(target: &Path, files: &[(String, Vec<u8>)]) -> Result<()> {
    let mut buf = Cursor::new(Vec::new());
    {
        let mut zip = ZipWriter::new(&mut buf);
        let options = FileOptions::default()
            .compression_method(CompressionMethod::Deflated)
            .unix_permissions(0o644);
        for (name, bytes) in files {
            zip.start_file(name, options)?;
            zip.write_all(bytes)?;
        }
        zip.finish()?;
    }
    // 先写临时文件再改名，半路失败不会留下不完整的 .pez
    let part = target.with_extension("pez.part");
    std::fs::write(&part, buf.into_inner()).with_context(|| format!("写入 {} 失败", part.display()))?;
    std::fs::rename(&part, target)?;
    Ok(())
}

/// 探测输入文件/目录里的谱面列表，返回人类可读摘要，供原生面板展示。
pub fn probe_summary(kind: ToolKind, path: &Path) -> Result<String> {
    let charts: Vec<(String, String)> = match kind {
        ToolKind::Berry => berry::Source::open(path)?
            .probe()?
            .charts
            .into_iter()
            .map(|e| (e.title, e.difficulty))
            .collect(),
        ToolKind::Pjsk => pjsk::Source::open(path)?
            .probe()?
            .charts
            .into_iter()
            .map(|e| (e.title, e.difficulty))
            .collect(),
        ToolKind::Malody => {
            let mut src = malody::Source::open(path)?;
            futures_lite::block_on(src.probe())?
                .charts
                .into_iter()
                .map(|e| (e.title, format!("{} {}", e.mode_name, e.version)))
                .collect()
        }
        ToolKind::Rizline => rizline::Source::open(path)?
            .probe()?
            .charts
            .into_iter()
            .map(|e| (e.title, e.difficulty))
            .collect(),
    };
    let mut lines = vec![format!("{}：{} 张谱面", kind.label(), charts.len())];
    for (i, (name, difficulty)) in charts.iter().enumerate() {
        lines.push(format!("  {}. {} / {}", i + 1, name, difficulty));
    }
    Ok(lines.join("\n"))
}

/// 用默认参数转换指定下标的那张谱面，返回产物路径。
pub fn convert_default(kind: ToolKind, path: &Path, index: usize, base: &Path) -> Result<String> {
    let out_dir = ToolKind::output_dir(kind, base);
    std::fs::create_dir_all(&out_dir)?;
    let (name, files) = match kind {
        ToolKind::Berry => {
            let out = berry::Source::open(path)?.convert(index, berry::Options::default())?;
            (out.name, out.files)
        }
        ToolKind::Pjsk => {
            let out = pjsk::Source::open(path)?.convert(index, pjsk::Options::default())?;
            (out.name, out.files)
        }
        ToolKind::Malody => {
            let mut src = malody::Source::open(path)?;
            let out = futures_lite::block_on(src.convert(
                index,
                None,
                None,
                malody::Options::default(),
            ))?;
            (out.name, out.files)
        }
        ToolKind::Rizline => {
            let out = rizline::Source::open(path)?.convert(index, rizline::Options::default())?;
            (out.name, out.files)
        }
    };
    let target = match kind {
        ToolKind::Berry => berry::output_path(&out_dir, &name),
        ToolKind::Pjsk => pjsk::output_path(&out_dir, &name),
        ToolKind::Malody => malody::output_path(&out_dir, &name),
        ToolKind::Rizline => rizline::output_path(&out_dir, &name),
    };
    write_pez(&target, &files)?;
    Ok(target.to_string_lossy().to_owned())
}
