//! Распознать страницы: `cargo run -p ocr-core --release --example ocr -- <страница.png> [ppi]`.
//! PNG в оттенках серого или RGB (как из `pdfimages -png`), текст и время - в stdout

fn main() -> anyhow::Result<()>
{
    let mut args = std::env::args().skip(1);
    let path = args.next().ok_or_else(|| anyhow::anyhow!("укажите PNG страницы"))?;
    let ppi = args.next().map(|p| p.parse()).transpose()?.unwrap_or(300);
    let png = std::fs::read(&path)?;
    let mut decoder = zune_png::PngDecoder::new(zune_png::zune_core::bytestream::ZCursor::new(&png[..]));
    let pixels = decoder.decode_raw().map_err(|e| anyhow::anyhow!("{:?}", e))?;
    let (width, height) = decoder.dimensions().unwrap();
    let channels = pixels.len() / (width * height);
    let gray: Vec<u8> = match channels
    {
        1 => pixels,
        3 | 4 => pixels.chunks_exact(channels).map(|p| ((u32::from(p[0]) * 299 + u32::from(p[1]) * 587 + u32::from(p[2]) * 114) / 1000) as u8).collect(),
        n => anyhow::bail!("не поддерживается {} байт на пиксель", n),
    };
    let start = std::time::Instant::now();
    let mut tesseract = ocr_core::Tesseract::new()?;
    let init = start.elapsed();
    let text = tesseract.recognize(&ocr_core::GrayImage { pixels: &gray, width: width as u32, height: height as u32, ppi })?.text;
    println!("{}", text);
    eprintln!("{}x{}, инициализация {:?}, распознавание {:?}", width, height, init, start.elapsed() - init);
    Ok(())
}
