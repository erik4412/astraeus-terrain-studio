//! Help window: the user guides in `docs/help`, compiled in and drawn by a small Markdown subset renderer
//! (headings, paragraphs, bullets, tables, code blocks, **bold**, `code`, [links](…) shown as text).

use eframe::egui::{self, text::LayoutJob, FontId, RichText, TextFormat};

use crate::app::EditorApp;
use crate::theme;

/// (tab label, Markdown). Edit the files in docs/help; the app picks them up on the next build.
pub const GUIDES: [(&str, &str); 3] = [
    ("Overview", include_str!("../../../docs/help/README.md")),
    ("Terrain Studio", include_str!("../../../docs/help/terrain-studio.md")),
    ("World Forger", include_str!("../../../docs/help/world-forger.md")),
];

#[derive(Debug, PartialEq)]
enum Block {
    Title(String),
    Sub(String),
    Para(String),
    Bullet(String),
    Table(Vec<Vec<String>>),
    Code(String),
    Rule,
}

/// One `## ` section; the part before the first `## ` has an empty heading.
struct Section {
    heading: String,
    blocks: Vec<Block>,
}

fn parse(md: &str) -> Vec<Section> {
    let mut out = vec![Section { heading: String::new(), blocks: vec![] }];
    let mut lines = md.lines().peekable();
    while let Some(line) = lines.next() {
        let t = line.trim_end();
        let blocks = &mut out.last_mut().unwrap().blocks;
        if let Some(h) = t.strip_prefix("## ") {
            out.push(Section { heading: h.to_string(), blocks: vec![] });
        } else if let Some(h) = t.strip_prefix("# ") {
            blocks.push(Block::Title(h.to_string()));
        } else if let Some(h) = t.strip_prefix("### ").or_else(|| t.strip_prefix("#### ")) {
            blocks.push(Block::Sub(h.to_string()));
        } else if t.starts_with("```") {
            let mut code = vec![];
            for l in lines.by_ref() {
                if l.trim_start().starts_with("```") {
                    break;
                }
                code.push(l);
            }
            blocks.push(Block::Code(code.join("\n")));
        } else if t == "---" {
            blocks.push(Block::Rule);
        } else if t.starts_with('|') {
            let mut rows = vec![];
            let mut l = t;
            loop {
                let cells: Vec<String> = l.trim().trim_matches('|').split('|').map(|c| c.trim().to_string()).collect();
                // The |---|---| line under the header carries no text.
                if !cells.iter().all(|c| !c.is_empty() && c.chars().all(|ch| ch == '-' || ch == ':')) {
                    rows.push(cells);
                }
                match lines.peek() {
                    Some(n) if n.trim_start().starts_with('|') => l = lines.next().unwrap(),
                    _ => break,
                }
            }
            blocks.push(Block::Table(rows));
        } else if let Some(b) = t.trim_start().strip_prefix("- ") {
            let mut s = b.to_string();
            // Indented lines continue the bullet.
            while let Some(n) = lines.peek().filter(|n| n.starts_with("  ") && !n.trim_start().starts_with("- ")) {
                s.push(' ');
                s.push_str(n.trim());
                lines.next();
            }
            blocks.push(Block::Bullet(s));
        } else if !t.trim().is_empty() {
            let mut s = t.trim().to_string();
            while let Some(n) = lines.peek().filter(|n| {
                let n = n.trim();
                !n.is_empty() && !n.starts_with(['#', '|', '-']) && !n.starts_with("```") && !n.starts_with(|c: char| c.is_ascii_digit())
            }) {
                s.push(' ');
                s.push_str(n.trim());
                lines.next();
            }
            blocks.push(Block::Para(s));
        }
    }
    out
}

/// Inline text as a wrapped layout: **bold** in the strong colour, `code` in monospace accent,
/// links reduced to their text.
fn inline(ui: &egui::Ui, s: &str, wrap: f32) -> LayoutJob {
    let size = egui::TextStyle::Body.resolve(ui.style()).size;
    let normal = TextFormat::simple(FontId::proportional(size), ui.visuals().text_color());
    let strong = TextFormat::simple(FontId::proportional(size), ui.visuals().strong_text_color());
    let code = TextFormat::simple(FontId::monospace(size - 1.0), theme::accent());
    let mut job = LayoutJob::default();
    job.wrap.max_width = wrap;
    let (mut bold, mut mono) = (false, false);
    let mut buf = String::new();
    let flush = |job: &mut LayoutJob, buf: &mut String, bold: bool, mono: bool| {
        if !buf.is_empty() {
            job.append(buf, 0.0, if mono { code.clone() } else if bold { strong.clone() } else { normal.clone() });
            buf.clear();
        }
    };
    let mut rest = s;
    while let Some(c) = rest.chars().next() {
        if !mono && rest.starts_with("**") {
            flush(&mut job, &mut buf, bold, mono);
            bold = !bold;
            rest = &rest[2..];
        } else if c == '`' {
            flush(&mut job, &mut buf, bold, mono);
            mono = !mono;
            rest = &rest[1..];
        } else if !mono && c == '[' && let Some(close) = rest.find("](") && let Some(end) = rest[close..].find(')') {
            buf.push_str(&rest[1..close]);
            rest = &rest[close + end + 1..];
        } else {
            buf.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    flush(&mut job, &mut buf, bold, mono);
    job
}

fn draw(ui: &mut egui::Ui, blocks: &[Block]) {
    for b in blocks {
        let w = ui.available_width();
        match b {
            Block::Title(t) => {
                ui.heading(t.as_str());
            }
            Block::Sub(t) => {
                ui.add_space(6.0);
                ui.label(RichText::new(t.as_str()).strong().size(15.0));
            }
            Block::Para(t) => {
                ui.label(inline(ui, t, w));
            }
            Block::Bullet(t) => {
                ui.horizontal_top(|ui| {
                    ui.label("•");
                    ui.label(inline(ui, t, w - 16.0));
                });
            }
            Block::Code(t) => {
                ui.label(RichText::new(t.as_str()).monospace().color(theme::text_dim()));
            }
            Block::Rule => {
                ui.separator();
            }
            Block::Table(rows) => {
                let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
                let cell_w = (w / cols as f32 - 12.0).max(60.0);
                egui::Grid::new(ui.next_auto_id()).striped(true).num_columns(cols).show(ui, |ui| {
                    for (i, row) in rows.iter().enumerate() {
                        for c in row {
                            let mut job = inline(ui, c, cell_w);
                            if i == 0 {
                                for s in &mut job.sections {
                                    s.format.color = ui.visuals().strong_text_color();
                                }
                            }
                            ui.label(job);
                        }
                        ui.end_row();
                    }
                });
            }
        }
        ui.add_space(4.0);
    }
}

/// Draws the Help window while `app.dialogs.help` holds the open tab.
pub fn window(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(mut tab) = app.dialogs.help else { return };
    let mut open = true;
    egui::Window::new("Help").open(&mut open).default_size([620.0, 680.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            for (i, (label, _)) in GUIDES.iter().enumerate() {
                if ui.selectable_label(tab == i, *label).clicked() {
                    tab = i;
                }
            }
        });
        ui.separator();
        egui::ScrollArea::vertical().id_salt(("help", tab)).auto_shrink(false).show(ui, |ui| {
            let sections = parse(GUIDES[tab].1);
            for (i, s) in sections.iter().enumerate() {
                if s.heading.is_empty() {
                    draw(ui, &s.blocks);
                } else {
                    theme::collapsing(RichText::new(s.heading.as_str()).strong().size(16.0))
                        .id_salt(("help", tab, i))
                        .default_open(tab == 0)
                        .show(ui, |ui| draw(ui, &s.blocks));
                }
            }
        });
    });
    app.dialogs.help = open.then_some(tab);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_markdown_subset() {
        let md = "# Title\nintro line\ncontinues\n\n## One\n| a | b |\n|---|---|\n| 1 | 2 |\n- item\n  more\n```\nx\n```\n---\n### Sub\n## Two\n";
        let s = parse(md);
        assert_eq!(s.len(), 3);
        assert_eq!(s[0].blocks, vec![Block::Title("Title".into()), Block::Para("intro line continues".into())]);
        assert_eq!(s[1].heading, "One");
        assert_eq!(
            s[1].blocks,
            vec![
                Block::Table(vec![vec!["a".into(), "b".into()], vec!["1".into(), "2".into()]]),
                Block::Bullet("item more".into()),
                Block::Code("x".into()),
                Block::Rule,
                Block::Sub("Sub".into()),
            ]
        );
        assert!(s[2].blocks.is_empty());
    }

    #[test]
    fn guides_have_sections() {
        for (name, md) in GUIDES {
            assert!(parse(md).len() >= 2, "{name} has no ## sections");
        }
    }
}
