//! Страницы PDF в оттенках серого (hayro, чистый Rust: CCITT, JBIG2, JPEG, JPEG 2000, Flate - все,
//! что встречается в PDF портала)

use std::sync::Arc;

use anyhow::{Context, anyhow, bail};
use bytes::Bytes;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::Pdf;
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

/// наибольшая сторона отрисованной страницы в пикселях: огромные листы (схемы, карты) уменьшаются,
/// чтобы не съесть память (RGBA при 300 dpi: A4 - 35 МБ, A0 - 560 МБ)
const MAX_SIDE: f32 = 7000.0;

/// Открытый PDF документа. Разбирается лениво, клонирование дешевое: страницы отрисовываются
/// параллельно из одного документа
#[derive(Clone)]
pub struct PdfDocument(Arc<Pdf>);

impl PdfDocument
{
    pub fn open(data: Bytes) -> anyhow::Result<Self>
    {
        if !data.starts_with(b"%PDF")
        {
            bail!("Не PDF: {}", String::from_utf8_lossy(&data[..data.len().min(64)]));
        }
        let pdf = Pdf::new(Arc::new(data)).map_err(|e| anyhow!("Не удалось открыть PDF: {:?}", e))?;
        Ok(Self(Arc::new(pdf)))
    }

    pub fn page_count(&self) -> usize
    {
        self.0.pages().len()
    }

    /// Страница `page` (с 1) в оттенках серого с разрешением `dpi` (у очень больших листов меньше)
    pub fn render_gray(&self, page: u32, dpi: u32) -> anyhow::Result<GrayPage>
    {
        let pages = self.0.pages();
        let index = usize::try_from(page).ok().and_then(|p| p.checked_sub(1)).context("Страницы нумеруются с 1")?;
        let page = pages.get(index).ok_or_else(|| anyhow!("В PDF {} страниц, нет страницы {}", pages.len(), index + 1))?;
        let (width, height) = page.render_dimensions();
        if !(width > 0.0 && height > 0.0)
        {
            bail!("Страница {} нулевого размера", index + 1);
        }
        let mut scale = dpi as f32 / 72.0;
        let side = width.max(height) * scale;
        if side > MAX_SIDE
        {
            scale *= MAX_SIDE / side;
        }
        let pixmap = render(page, &RenderCache::new(), &InterpreterSettings::default(), &RenderSettings::default(),
            &PixmapSettings { x_scale: scale, y_scale: scale, bg_color: WHITE });
        // фон белый и непрозрачный - premultiplied RGBA совпадает с обычным, яркость по BT.601.
        // Пробовали серый по максимальному каналу (цветные штампы и гербы светлеют) - из герба получается мусор
        let pixels = pixmap.data_as_u8_slice()
            .as_chunks::<4>().0
            .iter()
            .map(|[r, g, b, _]| ((u32::from(*r) * 299 + u32::from(*g) * 587 + u32::from(*b) * 114) / 1000) as u8)
            .collect();
        Ok(GrayPage { pixels, width: u32::from(pixmap.width()), height: u32::from(pixmap.height()), ppi: (scale * 72.0).round() as u32 })
    }
}

/// Отрисованная страница: 8 бит на пиксель, строки подряд
pub struct GrayPage
{
    pub pixels: Vec<u8>,
    pub width: u32,
    pub height: u32,
    pub ppi: u32,
}

impl GrayPage
{
    pub fn image(&self) -> crate::GrayImage<'_>
    {
        crate::GrayImage { pixels: &self.pixels, width: self.width, height: self.height, ppi: self.ppi }
    }

    /// Фрагмент страницы: `rect` - левый, верхний, правый, нижний край в долях страницы (обрезается по ее краям)
    pub fn crop(&self, rect: [f32; 4]) -> anyhow::Result<GrayPage>
    {
        let (w, h) = (self.width as f32, self.height as f32);
        let px = |v: f32, size: f32| (v.clamp(0.0, 1.0) * size).round() as usize;
        let (left, right) = (px(rect[0], w), px(rect[2], w));
        let (top, bottom) = (px(rect[1], h), px(rect[3], h));
        if left >= right || top >= bottom
        {
            bail!("Пустой фрагмент страницы {:?}", rect);
        }
        let mut pixels = Vec::with_capacity((right - left) * (bottom - top));
        for row in self.pixels.chunks_exact(self.width as usize).skip(top).take(bottom - top)
        {
            pixels.extend_from_slice(&row[left..right]);
        }
        Ok(GrayPage { pixels, width: (right - left) as u32, height: (bottom - top) as u32, ppi: self.ppi })
    }

    /// PNG в оттенках серого (8 бит)
    pub fn to_png(&self) -> anyhow::Result<Vec<u8>>
    {
        use zune_png::zune_core::{bit_depth::BitDepth, colorspace::ColorSpace, options::EncoderOptions};
        let options = EncoderOptions::new(self.width as usize, self.height as usize, ColorSpace::Luma, BitDepth::Eight);
        let mut png = Vec::with_capacity(self.pixels.len() / 4);
        zune_png::PngEncoder::new(&self.pixels, options).encode(&mut png).map_err(|e| anyhow!("Не удалось закодировать PNG: {:?}", e))?;
        Ok(png)
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    fn fixture(name: &str) -> PdfDocument
    {
        let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
        PdfDocument::open(Bytes::from(std::fs::read(path).unwrap())).unwrap()
    }

    #[test]
    fn renders_scans()
    {
        // сканы 300 dpi: CCITT G4 и JBIG2
        for name in ["ccitt_page.pdf", "jbig2_page.pdf"]
        {
            let pdf = fixture(name);
            assert_eq!(pdf.page_count(), 1);
            let page = pdf.render_gray(1, 300).unwrap();
            assert_eq!(page.ppi, 300);
            assert!(page.width > 2400 && page.height > 3400, "{name}: {}x{}", page.width, page.height);
            assert_eq!(page.pixels.len(), (page.width * page.height) as usize);
            let ink = page.pixels.iter().filter(|&&p| p < 128).count();
            assert!(ink > page.pixels.len() / 200, "{name}: на странице есть текст, темных пикселей {ink}");
        }
    }

    #[test]
    fn crops_to_png()
    {
        let page = fixture("ccitt_page.pdf").render_gray(1, 100).unwrap();
        let part = page.crop([0.1, 0.2, 0.6, 0.3]).unwrap();
        assert_eq!((part.width, part.height), (((0.6 - 0.1) * page.width as f32).round() as u32, ((0.3 - 0.2) * page.height as f32).round() as u32));
        // строка фрагмента - кусок строки страницы
        let top = (0.2 * page.height as f32).round() as usize;
        let left = (0.1 * page.width as f32).round() as usize;
        assert_eq!(&part.pixels[..part.width as usize], &page.pixels[top * page.width as usize + left..][..part.width as usize]);
        // края за страницей обрезаются, пустой фрагмент - ошибка
        assert_eq!(page.crop([-1.0, -1.0, 2.0, 2.0]).unwrap().pixels, page.pixels);
        assert!(page.crop([0.5, 0.5, 0.5, 0.6]).is_err());
        // PNG читается обратно
        let png = part.to_png().unwrap();
        let mut decoder = zune_png::PngDecoder::new(zune_png::zune_core::bytestream::ZCursor::new(&png));
        assert_eq!(decoder.decode_raw().unwrap(), part.pixels);
    }

    #[test]
    fn rejects_bad_input()
    {
        assert!(PdfDocument::open(Bytes::from_static(b"<html>502 Bad Gateway</html>")).is_err());
        let pdf = fixture("ccitt_page.pdf");
        assert!(pdf.render_gray(0, 300).is_err());
        assert!(pdf.render_gray(2, 300).is_err());
    }
}
