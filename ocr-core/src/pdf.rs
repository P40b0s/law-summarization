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
    fn rejects_bad_input()
    {
        assert!(PdfDocument::open(Bytes::from_static(b"<html>502 Bad Gateway</html>")).is_err());
        let pdf = fixture("ccitt_page.pdf");
        assert!(pdf.render_gray(0, 300).is_err());
        assert!(pdf.render_gray(2, 300).is_err());
    }
}
