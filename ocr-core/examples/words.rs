//! Рамки слов первой страницы: `cargo run -p ocr-core --release --example words -- <pdf>`
fn main() -> anyhow::Result<()>
{
    let path = std::env::args().nth(1).unwrap();
    let pdf = ocr_core::PdfDocument::open(std::fs::read(&path)?.into())?;
    let mut tesseract = ocr_core::Tesseract::new()?;
    let layout = ocr_core::layout_upright(&mut tesseract, &pdf.render_gray(1, 300)?)?;
    if std::env::var("ORDER").is_ok()
    {
        println!("{}", layout.reading_order().map_or("колонок нет".to_owned(), |l| l.text));
        return Ok(());
    }
    let text = &layout.text;
    let mut word = String::new();
    let mut rect = [1f32, 1., 0., 0.];
    let flush = |word: &mut String, rect: &mut [f32; 4]|
    {
        if !word.is_empty() { print!("{}[{:.3}-{:.3} {:.3}-{:.3}] ", word, rect[0], rect[2], rect[1], rect[3]); }
        word.clear();
        *rect = [1., 1., 0., 0.];
    };
    for (i, s) in layout.symbols.iter().enumerate()
    {
        let start = s.offset as usize;
        let end = layout.symbols.get(i + 1).map_or(text.len(), |n| n.offset as usize);
        let piece = &text[start..end];
        word.push_str(piece.trim());
        rect = [rect[0].min(s.rect[0]), rect[1].min(s.rect[1]), rect[2].max(s.rect[2]), rect[3].max(s.rect[3])];
        if piece.ends_with('\n') { flush(&mut word, &mut rect); println!(); }
        else if piece.ends_with(' ') { flush(&mut word, &mut rect); }
    }
    flush(&mut word, &mut rect);
    println!();
    Ok(())
}
