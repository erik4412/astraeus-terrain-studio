//! Timing for the heightmap and package pipeline at one size.
//! Usage: cargo run --release -p astraeus-project --example import_bench -- <dir> <side>

use std::time::Instant;

use astraeus_core::Document;
use astraeus_project::{decode, import, luau, wfg};

fn main() {
    let mut a = std::env::args().skip(1);
    let dir = std::path::PathBuf::from(a.next().expect("dir"));
    let n: u32 = a.next().map_or(4096, |s| s.parse().unwrap());
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(format!("bench_{n}.png"));
    let px: Vec<u8> = (0..n).flat_map(|j| (0..n).flat_map(move |i| (((i * 7 + j * 13) % 65536) as u16).to_be_bytes())).collect();
    {
        let f = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        let mut e = png::Encoder::new(f, n, n);
        e.set_color(png::ColorType::Grayscale);
        e.set_depth(png::BitDepth::Sixteen);
        e.write_header().unwrap().write_image_data(&px).unwrap();
    }
    drop(px);
    let t = Instant::now();
    let src = decode::decode_file(&path, None).unwrap();
    let t_decode = t.elapsed();
    let mut s = import::ImportSettings::suggest(&src);
    s.output_max = 500.0;
    let t = Instant::now();
    let r = import::run(&src, &s, None, false).unwrap();
    let t_import = t.elapsed();
    let doc = Document::from_base(&r.heights);
    let comp = doc.composite();
    let mats = vec![7u8; comp.heights().len()];
    let t = Instant::now();
    let plan = wfg::plan(&doc, "bench", &comp, &mats);
    let out = dir.join(format!("bench_{n}.wfgworld"));
    let bytes = wfg::write(&out, &plan, astraeus_core::Edition::Pro).unwrap();
    let t_write = t.elapsed();
    let t = Instant::now();
    let data = std::fs::read(&out).unwrap();
    let pkg = wfg::read(&data).unwrap();
    let ok = wfg::heights(&pkg).unwrap().len() == comp.heights().len();
    let t_read = t.elapsed();
    let t = Instant::now();
    let l = luau::generate(&doc.project_id, 1, "bench", &comp, &mats, None).unwrap();
    let t_luau = t.elapsed();
    println!(
        "{n}x{n}: decode {:.0} ms, import {:.0} ms, package write {:.0} ms ({:.1} MB), package read+validate {:.0} ms ({ok}), luau generate {:.0} ms ({:.1} MB, {} warnings)",
        t_decode.as_secs_f64() * 1e3,
        t_import.as_secs_f64() * 1e3,
        t_write.as_secs_f64() * 1e3,
        bytes as f64 / 1e6,
        t_read.as_secs_f64() * 1e3,
        t_luau.as_secs_f64() * 1e3,
        l.source.len() as f64 / 1e6,
        l.warnings.len()
    );
}
