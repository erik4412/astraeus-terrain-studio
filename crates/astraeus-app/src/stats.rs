//! Frame-time and brush-cost measurements shown in the Performance panel.

use std::collections::VecDeque;
use std::time::Instant;

use eframe::egui;

const WINDOW: usize = 240;

pub struct Stats {
    pub adapter: String,
    pub backend: String,
    last_frame: Option<Instant>,
    intervals: VecDeque<f64>,
    cpu: VecDeque<f64>,
    /// Accumulated during the current frame, reset by `end_frame`.
    pub brush_ms: f64,
    pub upload_ms: f64,
    pub upload_bytes: u64,
    pub last_interval: f64,
    pub last_cpu: f64,
    pub last_brush: f64,
    pub last_upload: f64,
    pub last_upload_bytes: u64,
    stroke_brush: VecDeque<f64>,
}

impl Stats {
    pub fn new(info: &egui_wgpu::wgpu::AdapterInfo) -> Self {
        Self {
            adapter: info.name.clone(),
            backend: format!("{:?}", info.backend),
            last_frame: None,
            intervals: VecDeque::new(),
            cpu: VecDeque::new(),
            brush_ms: 0.0,
            upload_ms: 0.0,
            upload_bytes: 0,
            last_interval: 0.0,
            last_cpu: 0.0,
            last_brush: 0.0,
            last_upload: 0.0,
            last_upload_bytes: 0,
            stroke_brush: VecDeque::new(),
        }
    }

    pub fn end_frame(&mut self, cpu_ms: f64, _time: f64, stroking: bool) {
        let now = Instant::now();
        self.last_interval = self.last_frame.map_or(0.0, |t| (now - t).as_secs_f64() * 1000.0);
        self.last_frame = Some(now);
        push(&mut self.intervals, self.last_interval);
        push(&mut self.cpu, cpu_ms);
        if stroking {
            push(&mut self.stroke_brush, self.brush_ms + self.upload_ms);
        }
        self.last_cpu = cpu_ms;
        self.last_brush = std::mem::take(&mut self.brush_ms);
        self.last_upload = std::mem::take(&mut self.upload_ms);
        self.last_upload_bytes = std::mem::take(&mut self.upload_bytes);
    }

    pub fn summary(&self) -> String {
        let p50 = percentile(&self.intervals, 0.5);
        if p50 <= 0.0 {
            return String::new();
        }
        format!("{:.0} fps · {:.1} ms CPU", 1000.0 / p50, percentile(&self.cpu, 0.5))
    }

    pub fn ui(&self, ui: &mut egui::Ui) {
        egui::Grid::new("perf").num_columns(2).show(ui, |ui| {
            ui.label("GPU");
            ui.label(format!("{} ({})", self.adapter, self.backend));
            ui.end_row();
            ui.label("Frame p50 / p95");
            ui.label(format!("{:.2} / {:.2} ms", percentile(&self.intervals, 0.5), percentile(&self.intervals, 0.95)));
            ui.end_row();
            ui.label("CPU p50 / p95");
            ui.label(format!("{:.2} / {:.2} ms", percentile(&self.cpu, 0.5), percentile(&self.cpu, 0.95)));
            ui.end_row();
            ui.label("Brush + upload p95");
            ui.label(format!("{:.3} ms (strokes)", percentile(&self.stroke_brush, 0.95)));
            ui.end_row();
        });
        ui.label(egui::RichText::new(format!("Last {WINDOW} frames. Vsync caps the frame rate.")).small());
    }
}

fn push(q: &mut VecDeque<f64>, v: f64) {
    if q.len() == WINDOW {
        q.pop_front();
    }
    q.push_back(v);
}

pub fn percentile<'a>(v: impl IntoIterator<Item = &'a f64>, p: f64) -> f64 {
    let mut s: Vec<f64> = v.into_iter().copied().filter(|x| *x > 0.0).collect();
    if s.is_empty() {
        return 0.0;
    }
    s.sort_by(|a, b| a.partial_cmp(b).unwrap());
    s[((s.len() - 1) as f64 * p).round() as usize]
}
