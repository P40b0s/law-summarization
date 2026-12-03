//! Ориентация страницы: сканы альбомных страниц (таблицы приложений) бывают положены в PDF боком
//! без `/Rotate`. Ориентация определяется по уверенности Tesseract: у страницы, распознанной боком или
//! вверх ногами, она 15..37, у правильной - 74..95 (таблицы 44..57). Сначала пробуется поворот на 90 -
//! так повернуты все найденные на портале. Детектор по проекциям строк
//! пробовали - узкие списки и таблицы с вертикальными линиями сетки он принимает за повернутые

use crate::{GrayPage, Recognized, Tesseract};

/// уверенность, ниже которой страница пробуется в других ориентациях. Замер (TODO.md): повернутые страницы
/// как есть 15..37, обычные таблицы 44..57, текст 80..95. Таблицы лишними проходами не замедляются; если
/// повернутая таблица окажется выше порога - не страшно, суммаризировать в таблицах обычно нечего
const LOW_CONFIDENCE: i32 = 40;
/// уверенность правильной ориентации (после поворота 74..94): остальные повороты не пробуются
const UPRIGHT_CONFIDENCE: i32 = 60;
/// поворот принимается, если уверенность выше исходной хотя бы на столько: у альбомной таблицы с
/// вертикальными заголовками колонок поворот на 90 дает 57 против 44 - это не повод поворачивать
const ROTATION_GAIN: i32 = 25;

/// Поворот изображения по часовой стрелке
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rotation
{
    None,
    Cw90,
    Cw180,
    Cw270,
}

impl GrayPage
{
    /// Страница, повернутая по часовой стрелке на `rotation`
    pub fn rotated(&self, rotation: Rotation) -> GrayPage
    {
        let (w, h) = (self.width as usize, self.height as usize);
        let src = &self.pixels;
        let mut pixels = vec![0u8; src.len()];
        match rotation
        {
            Rotation::None => pixels.copy_from_slice(src),
            Rotation::Cw180 =>
            {
                pixels.copy_from_slice(src);
                pixels.reverse();
            }
            // новая ширина - старая высота: строка y исходного становится столбцом h-1-y (90) или y (270)
            Rotation::Cw90 | Rotation::Cw270 =>
            {
                for (y, row) in src.chunks_exact(w).enumerate()
                {
                    for (x, &p) in row.iter().enumerate()
                    {
                        let (nx, ny) = if rotation == Rotation::Cw90 { (h - 1 - y, x) } else { (y, w - 1 - x) };
                        pixels[ny * h + nx] = p;
                    }
                }
            }
        }
        let (width, height) = match rotation
        {
            Rotation::Cw90 | Rotation::Cw270 => (self.height, self.width),
            _ => (self.width, self.height),
        };
        GrayPage { pixels, width, height, ppi: self.ppi }
    }
}

/// Текст страницы в правильной ориентации и поворот, который для этого понадобился
pub fn recognize_upright(tesseract: &mut Tesseract, page: &GrayPage) -> anyhow::Result<(Recognized, Rotation)>
{
    let mut best = (tesseract.recognize(&page.image())?, Rotation::None);
    if best.0.confidence >= LOW_CONFIDENCE
    {
        return Ok(best);
    }
    let original = best.0.confidence;
    for rotation in [Rotation::Cw90, Rotation::Cw270, Rotation::Cw180]
    {
        let recognized = tesseract.recognize(&page.rotated(rotation).image())?;
        if recognized.confidence >= original + ROTATION_GAIN && recognized.confidence > best.0.confidence
        {
            best = (recognized, rotation);
            // правильная ориентация видна сразу, остальные не нужны
            if best.0.confidence >= UPRIGHT_CONFIDENCE
            {
                break;
            }
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests
{
    use super::*;
    use crate::PdfDocument;

    fn fixture(name: &str) -> GrayPage
    {
        let path = format!("{}/tests/fixtures/{}", env!("CARGO_MANIFEST_DIR"), name);
        PdfDocument::open(bytes::Bytes::from(std::fs::read(path).unwrap())).unwrap().render_gray(1, 300).unwrap()
    }

    fn words(text: &str) -> String
    {
        text.split_whitespace().collect::<Vec<_>>().join(" ")
    }

    /// настоящая страница портала: таблица приложения отсканирована боком, `/Rotate` нет
    /// (документ 2301202612020002, страница 30)
    #[test]
    fn rotated_table_is_turned_upright()
    {
        let mut tesseract = Tesseract::new().unwrap();
        let (recognized, rotation) = recognize_upright(&mut tesseract, &fixture("rotated_table.pdf")).unwrap();
        assert_eq!(rotation, Rotation::Cw90);
        assert!(words(&recognized.text).contains("Основанием для отказа гражданину РФ в приеме к рас- смотрению заявления"), "{}", recognized.text);
        assert!(recognized.confidence >= UPRIGHT_CONFIDENCE, "{}", recognized.confidence);
    }

    /// обычная страница, искусственно повернутая (скан боком или вверх ногами), возвращается в исходную ориентацию
    #[test]
    fn turned_page_is_restored()
    {
        let mut tesseract = Tesseract::new().unwrap();
        let page = fixture("ccitt_page.pdf");
        let (upright, rotation) = recognize_upright(&mut tesseract, &page).unwrap();
        assert_eq!(rotation, Rotation::None, "обычная страница не поворачивается");
        let expected = words(&upright.text);
        assert!(expected.contains("О признании утратившим силу пункта 34"), "{expected}");
        for (turn, undo) in [(Rotation::Cw90, Rotation::Cw270), (Rotation::Cw270, Rotation::Cw90), (Rotation::Cw180, Rotation::Cw180)]
        {
            let (recognized, rotation) = recognize_upright(&mut tesseract, &page.rotated(turn)).unwrap();
            assert_eq!(rotation, undo, "повернутая на {turn:?}");
            assert_eq!(words(&recognized.text), expected, "повернутая на {turn:?}");
        }
    }

    fn page() -> GrayPage
    {
        let (w, h) = (3u32, 2u32);
        GrayPage { pixels: vec![1, 2, 3, 4, 5, 6], width: w, height: h, ppi: 300 }
    }

    #[test]
    fn rotates()
    {
        // 1 2 3      по часовой на 90:  4 1
        // 4 5 6                         5 2
        //                               6 3
        let r = page().rotated(Rotation::Cw90);
        assert_eq!((r.width, r.height, r.pixels), (2, 3, vec![4, 1, 5, 2, 6, 3]));
        let r = page().rotated(Rotation::Cw270);
        assert_eq!((r.width, r.height, r.pixels), (2, 3, vec![3, 6, 2, 5, 1, 4]));
        let r = page().rotated(Rotation::Cw180);
        assert_eq!((r.width, r.height, r.pixels), (3, 2, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(page().rotated(Rotation::None).pixels, page().pixels);
        // 90 + 270 - исходная
        assert_eq!(page().rotated(Rotation::Cw90).rotated(Rotation::Cw270).pixels, page().pixels);
    }
}
