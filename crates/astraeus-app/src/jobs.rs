//! Background work: file IO, procedural operations, mesh loading, autosave.
//! Results return through a channel and are applied on the UI thread.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, mpsc};
use std::time::Instant;

use astraeus_core::Document;
use eframe::egui;
use astraeus_core::ops::OperationSpec;
use astraeus_project::ExportReport;
use astraeus_project::decode::SourceImage;
use astraeus_project::import::ImportResult;

use crate::import_ui::{ImportMode, LayerContent};
use astraeus_project::obj::MeshData;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum OpPurpose {
    Preview,
    Regenerate(u64),
}

pub enum Outcome {
    Saved { path: PathBuf, state_id: u64, result: Result<(), String> },
    Autosaved { result: Result<(), String> },
    Opened { path: PathBuf, result: Result<(Document, u32), String> },
    Exported { path: PathBuf, result: Result<ExportReport, String> },
    MeshFile { path: Option<PathBuf> },
    MeshLoaded { key: String, result: Result<MeshData, String> },
    StampFile { result: Result<(String, u32, u32, Vec<f32>), String> },
    Operation { purpose: OpPurpose, spec: OperationSpec, result: Result<Vec<f32>, String> },
    ImportFile { mode: ImportMode, path: Option<PathBuf> },
    ImportDecoded { result: Result<std::sync::Arc<SourceImage>, String> },
    ImportDone { mode: ImportMode, content: LayerContent, name: String, result: Result<(ImportResult, String), String> },
    PackageWritten { path: PathBuf, result: Result<u64, String>, plan: std::sync::Arc<astraeus_project::wfg::PackagePlan> },
    LuauWritten { path: PathBuf, result: Result<u64, String> },
    LinkWritten { path: PathBuf, result: Result<u64, String> },
    /// F60: a material rule set loaded (Some) or saved (None), or the error.
    Rules { loaded: Option<astraeus_core::material::RuleSet>, result: Result<String, String> },
    /// F69: a material preset loaded (Some) or saved (None), or the error.
    MaterialPreset { loaded: Option<astraeus_core::material::MaterialPreset>, result: Result<String, String> },
    /// F102: a saved or loaded prop set.
    PropSet { loaded: Option<astraeus_core::vegetation::PropSet>, result: Result<String, String> },
    /// F11: a brush preset loaded (Some) or saved (None), or the error.
    Preset { loaded: Option<astraeus_core::brush::BrushPreset>, result: Result<String, String> },
    /// F23: a mask decoded from an image, on the project grid (selection or protection).
    MaskImage { to_selection: bool, name: String, result: Result<Vec<f32>, String> },
    Cancelled,
    /// F114: a chosen screenshot file or timelapse folder.
    CapturePath { path: std::path::PathBuf, timelapse: bool },
    /// F119: folder for a recorded flythrough.
    FlythroughDir(std::path::PathBuf),
    /// F120: chosen before/after HTML file.
    BeforeAfterPath(std::path::PathBuf),
    /// F123: one line per exported project (or its error).
    BatchDone(Vec<Result<String, String>>),
    /// F125: a reference image resampled to the terrain grid (name, RGBA8) or the error.
    ReferenceLoaded(Result<(String, Vec<u8>), String>),
    /// F128: an OBJ's top surface on the terrain grid (name, heights) or the error.
    ObjHeights(Result<(String, Vec<Option<f32>>), String>),
    /// F129: an engine export's message or error.
    EngineExported(Result<String, String>),
    /// F140: the chosen `.astshare` path, or a shared project read back (project, thumbnail) or the error.
    SharePath(std::path::PathBuf),
    ShareOpened(Result<(Box<astraeus_core::Document>, Vec<u8>), String>),
    /// F122: a project loaded to stitch on a side.
    StitchLoaded(Result<(Box<astraeus_core::Document>, astraeus_core::document::Side, String), String>),
}

pub struct Job {
    pub id: u64,
    pub label: String,
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
    pub cancellable: bool,
    pub started: Instant,
    /// Blocks starting another job of the same kind.
    pub kind: Kind,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    File,
    Operation,
    Autosave,
    Mesh,
}

pub struct Jobs {
    tx: mpsc::Sender<(u64, Outcome)>,
    rx: mpsc::Receiver<(u64, Outcome)>,
    pub running: Vec<Job>,
    next: u64,
}

impl Default for Jobs {
    fn default() -> Self {
        let (tx, rx) = mpsc::channel();
        Self { tx, rx, running: vec![], next: 1 }
    }
}

pub struct Handle {
    pub progress: Arc<AtomicU32>,
    pub cancel: Arc<AtomicBool>,
}

impl Jobs {
    pub fn busy(&self, kind: Kind) -> bool {
        self.running.iter().any(|j| j.kind == kind)
    }

    pub fn spawn(
        &mut self,
        ctx: &egui::Context,
        kind: Kind,
        label: impl Into<String>,
        cancellable: bool,
        work: impl FnOnce(&Handle) -> Outcome + Send + 'static,
    ) -> u64 {
        let id = self.next;
        self.next += 1;
        let progress = Arc::new(AtomicU32::new(0));
        let cancel = Arc::new(AtomicBool::new(false));
        self.running.push(Job { id, label: label.into(), progress: progress.clone(), cancel: cancel.clone(), cancellable, started: Instant::now(), kind });
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let h = Handle { progress, cancel };
            let out = work(&h);
            let _ = tx.send((id, out));
            ctx.request_repaint();
        });
        id
    }

    pub fn poll(&mut self) -> Vec<Outcome> {
        let mut out = vec![];
        while let Ok((id, o)) = self.rx.try_recv() {
            self.running.retain(|j| j.id != id);
            out.push(o);
        }
        out
    }

    pub fn cancel_kind(&self, kind: Kind) {
        for j in self.running.iter().filter(|j| j.kind == kind) {
            j.cancel.store(true, Ordering::Relaxed);
        }
    }
}

pub fn autosave_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    base.join("Astraeus Terrain Studio").join("autosave")
}

/// Autosave checkpoints, newest first: (project file, info file).
pub fn autosaves() -> Vec<(PathBuf, String)> {
    let dir = autosave_dir();
    let mut v: Vec<(PathBuf, String, std::time::SystemTime)> = std::fs::read_dir(&dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            if p.extension()? != "astraeus" {
                return None;
            }
            let t = e.metadata().ok()?.modified().ok()?;
            let info = std::fs::read_to_string(p.with_extension("txt")).unwrap_or_default();
            Some((p, info, t))
        })
        .collect();
    v.sort_by(|a, b| b.2.cmp(&a.2));
    v.into_iter().map(|(p, i, _)| (p, i)).collect()
}
