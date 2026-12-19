//! Ориентация страниц: `cargo run -p ocr-core --release --example orient -- <каталог PDF> [повернуть]`.
//! Все страницы (или ORIENT_PAGES="eo:стр ...") распознаются с определением ориентации, печатаются
//! страницы с низкой уверенностью и поворотом. `повернуть` (90/180/270) - страницы сначала поворачиваются
//! (имитация скана боком), проверяется, что ориентация восстановлена. ORIENT_DPI=150 - разрешение отрисовки (300).
//! Последней строкой печатается `повернутые: eo:стр:поворот ...` - для сравнения прогонов в разных dpi

use std::time::{Duration, Instant};

use ocr_core::Rotation;

fn main() -> anyhow::Result<()>
{
    let mut args = std::env::args().skip(1);
    let dir = args.next().ok_or_else(|| anyhow::anyhow!("укажите каталог"))?;
    let turn = match args.next().as_deref()
    {
        Some("90") => Rotation::Cw90,
        Some("180") => Rotation::Cw180,
        Some("270") => Rotation::Cw270,
        _ => Rotation::None,
    };
    let only = std::env::var("ORIENT_PAGES").unwrap_or_default();
    let dpi: u32 = std::env::var("ORIENT_DPI").map(|d| d.parse().unwrap()).unwrap_or(300);
    let mut found = Vec::new();
    let mut paths: Vec<_> = std::fs::read_dir(&dir)?.filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.extension().is_some_and(|e| e == "pdf")).collect();
    paths.sort();
    let mut tesseract = ocr_core::Tesseract::new()?;
    let (mut pages_total, mut low, mut rotated, mut time) = (0, 0, 0, Duration::ZERO);
    let mut wrong = Vec::new();
    for path in paths
    {
        let name = path.file_stem().unwrap().to_string_lossy().into_owned();
        let pdf = ocr_core::PdfDocument::open(std::fs::read(&path)?.into())?;
        let pages: Vec<u32> = if only.is_empty() { (1..=pdf.page_count() as u32).collect() }
            else { only.split_whitespace().filter_map(|p| p.split_once(':')).filter(|(eo, _)| *eo == name).map(|(_, p)| p.parse().unwrap()).collect() };
        for page in pages
        {
            let image = pdf.render_gray(page, dpi)?.rotated(turn);
            let t = Instant::now();
            let plain = tesseract.recognize(&image.image())?.confidence;
            let plain_time = t.elapsed();
            let t = Instant::now();
            let (recognized, rotation) = ocr_core::recognize_upright(&mut tesseract, &image)?;
            let elapsed = t.elapsed();
            pages_total += 1;
            time += elapsed;
            low += usize::from(plain < 40);
            rotated += usize::from(rotation != Rotation::None);
            if rotation != Rotation::None
            {
                found.push(format!("{name}:{page}:{rotation:?}"));
            }
            if plain < 40 || rotation != Rotation::None
            {
                println!("{name} стр {page}: как есть {plain} ({:.1}с), итог {:?} {} ({:.1}с)", plain_time.as_secs_f32(), rotation, recognized.confidence, elapsed.as_secs_f32());
            }
            let undo = match turn { Rotation::Cw90 => Rotation::Cw270, Rotation::Cw270 => Rotation::Cw90, other => other };
            if turn != Rotation::None && rotation != undo
            {
                wrong.push(format!("{name}:{page}"));
            }
        }
    }
    println!("страниц {pages_total}, с низкой уверенностью {low}, повернуто {rotated}, время {:?} ({:.2}с на страницу)", time, time.as_secs_f32() / pages_total.max(1) as f32);
    println!("повернутые: {}", found.join(" "));
    if turn != Rotation::None
    {
        println!("ориентация не восстановлена: {} {:?}", wrong.len(), wrong);
    }
    Ok(())
}
