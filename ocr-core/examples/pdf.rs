//! Распознать страницы PDF как сервис: `cargo run -p ocr-core --release --example pdf -- <документ.pdf> [страница]`.
//! Без страницы - все страницы. Текст в stdout, время в stderr

use std::time::Instant;

fn main() -> anyhow::Result<()>
{
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or_else(|| anyhow::anyhow!("укажите PDF"))?;
    let page: Option<u32> = args.next().map(|p| p.parse()).transpose()?;
    let pdf = ocr_core::PdfDocument::open(std::fs::read(&path)?.into())?;
    let mut tesseract = ocr_core::Tesseract::new()?;
    let pages = page.map_or(1..=pdf.page_count() as u32, |p| p..=p);
    for page in pages
    {
        let start = Instant::now();
        let image = pdf.render_gray(page, 300)?;
        let rendered = start.elapsed();
        println!("{}", tesseract.recognize(&image.image())?.text);
        eprintln!("страница {}: {}x{}, отрисовка {:?}, распознавание {:?}", page, image.width, image.height, rendered, start.elapsed() - rendered);
    }
    Ok(())
}
