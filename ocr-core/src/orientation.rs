//! Ориентация страницы: сканы альбомных страниц (таблицы приложений) бывают положены в PDF боком
//! без `/Rotate`. Ориентация определяется по уверенности Tesseract: у страницы, распознанной боком или
//! вверх ногами, она 15..37, у правильной - 74..95 (таблицы 44..57). Сначала пробуется поворот на 90 -
//! так повернуты все найденные на портале. Детектор по проекциям строк
//! пробовали - узкие списки и таблицы с вертикальными линиями сетки он принимает за повернутые

use crate::{GrayImage, GrayPage, Recognized, Tesseract};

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
    upright(page, |image| tesseract.recognize(image), |r| r.confidence)
}

/// Поворот, нужный странице для правильной ориентации (текст не нужен): для проверки повернутых страниц.
/// Работает и в пониженном разрешении (`ROTATION_DPI` пула) - пороги уверенности те же
pub fn page_rotation(tesseract: &mut Tesseract, page: &GrayPage) -> anyhow::Result<Rotation>
{
    Ok(upright(page, |image| tesseract.recognize(image), |r| r.confidence)?.1)
}

/// Текст страницы в правильной ориентации с рамками символов - в долях исходной (не повернутой) страницы:
/// подходят к любому изображению этой страницы, в том числе к картинке портала в другом разрешении
pub fn layout_upright(tesseract: &mut Tesseract, page: &GrayPage) -> anyhow::Result<PageLayout>
{
    let (layout, rotation) = upright(page, |image| tesseract.recognize_layout(image), |l| l.confidence)?;
    let (w, h) = (page.width as f32, page.height as f32);
    let symbols = layout.symbols.iter()
        .map(|s|
        {
            let [l, t, r, b] = s.rect.map(|v| v as f32);
            // углы рамки из повернутого изображения в исходное (непрерывные координаты)
            let back = |x: f32, y: f32| match rotation
            {
                Rotation::None => (x, y),
                Rotation::Cw90 => (y, h - x),
                Rotation::Cw180 => (w - x, h - y),
                Rotation::Cw270 => (w - y, x),
            };
            let (x0, y0) = back(l, t);
            let (x1, y1) = back(r, b);
            PageSymbol { offset: s.offset, rect: [x0.min(x1) / w, y0.min(y1) / h, x0.max(x1) / w, y0.max(y1) / h] }
        })
        .collect();
    Ok(PageLayout { text: layout.text, symbols, rotation })
}

/// Страница с рамками символов
pub struct PageLayout
{
    /// слова через пробел, строки через `\n`
    pub text: String,
    pub symbols: Vec<PageSymbol>,
    /// поворот, в котором страница читается (рамки уже в исходной ориентации): фрагмент страницы для показа
    /// нужно повернуть так же
    pub rotation: Rotation,
}

/// Символ страницы: байтовое смещение в [`PageLayout::text`] и рамка в долях страницы (0..1):
/// левый, верхний, правый, нижний край
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PageSymbol
{
    pub offset: u32,
    pub rect: [f32; 4],
}

/// Распознавание в правильной ориентации: как есть, при низкой уверенности - в поворотах
fn upright<T>(page: &GrayPage, mut recognize: impl FnMut(&GrayImage) -> anyhow::Result<T>, confidence: impl Fn(&T) -> i32)
    -> anyhow::Result<(T, Rotation)>
{
    let mut best = (recognize(&page.image())?, Rotation::None);
    let original = confidence(&best.0);
    if original >= LOW_CONFIDENCE
    {
        return Ok(best);
    }
    for rotation in [Rotation::Cw90, Rotation::Cw270, Rotation::Cw180]
    {
        let recognized = recognize(&page.rotated(rotation).image())?;
        let value = confidence(&recognized);
        if value >= original + ROTATION_GAIN && value > confidence(&best.0)
        {
            best = (recognized, rotation);
            // правильная ориентация видна сразу, остальные не нужны
            if value >= UPRIGHT_CONFIDENCE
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

    /// рамки символов повернутой страницы - в исходной ориентации: совпадают с рамками неповернутой
    #[test]
    fn layout_of_turned_page_maps_back()
    {
        let mut tesseract = Tesseract::new().unwrap();
        let page = fixture("ccitt_page.pdf");
        let upright = layout_upright(&mut tesseract, &page).unwrap();
        assert!(!upright.symbols.is_empty());
        for turn in [Rotation::Cw90, Rotation::Cw270, Rotation::Cw180]
        {
            let turned = layout_upright(&mut tesseract, &page.rotated(turn)).unwrap();
            assert_eq!(turned.text, upright.text, "{turn:?}");
            // рамки - в долях повернутой страницы, ее ширина и высота при 90/270 меняются местами;
            // в долях исходной: поворачиваем обратно сами и сравниваем
            let (w, h) = (page.width as f32, page.height as f32);
            for (a, b) in upright.symbols.iter().zip(&turned.symbols)
            {
                let [l, t, r, bottom] = b.rect;
                // доли повернутого изображения -> доли исходного
                let back = |x: f32, y: f32| match turn
                {
                    Rotation::Cw90 => (y, 1.0 - x),
                    Rotation::Cw270 => (1.0 - y, x),
                    _ => (1.0 - x, 1.0 - y),
                };
                let (x0, y0) = back(l, t);
                let (x1, y1) = back(r, bottom);
                let rect = [x0.min(x1), y0.min(y1), x0.max(x1), y0.max(y1)];
                for i in 0..4
                {
                    let tolerance = 3.0 / if i % 2 == 0 { w } else { h };
                    assert!((rect[i] - a.rect[i]).abs() <= tolerance, "{turn:?}: {:?} против {:?}", rect, a.rect);
                }
            }
        }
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
