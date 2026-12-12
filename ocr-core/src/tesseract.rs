//! Tesseract через его C API (свой FFI, библиотека линкуется в build.rs).
//!
//! Параметры подобраны замером на страницах портала (TODO.md, «Сервер: распознавание страниц»):
//! `rus` из tessdata_fast (зашит в бинарник), только LSTM, `--psm 6` (страница - один блок строк: списки
//! из двух колонок «ФИО - должность» не разрываются), сканы 300 dpi из PDF документа.
//!
//! [`Tesseract`] не потокобезопасен: один экземпляр на поток, инициализация (~20 мс) - один раз на поток

use std::ffi::{CStr, c_char, c_int, c_uchar, c_void};

use anyhow::{Context, bail};

/// `rus.traineddata` из https://github.com/tesseract-ocr/tessdata_fast
static RUS_TRAINEDDATA: &[u8] = include_bytes!("../data/rus.traineddata");

#[allow(non_camel_case_types)]
type TessBaseAPI = c_void;

/// `TessOcrEngineMode::OEM_LSTM_ONLY`
const OEM_LSTM_ONLY: c_int = 1;
/// `TessPageSegMode::PSM_SINGLE_BLOCK`
const PSM_SINGLE_BLOCK: c_int = 6;
/// `TessPageIteratorLevel`
const RIL_TEXTLINE: c_int = 2;
const RIL_WORD: c_int = 3;
const RIL_SYMBOL: c_int = 4;
/// leptonica `L_SEVERITY_ERROR`: только ошибки
const L_SEVERITY_ERROR: c_int = 5;
/// leptonica `L_SEVERITY_NONE`: без сообщений
const L_SEVERITY_NONE: c_int = 6;

/// Предупреждения leptonica не нужны: Tesseract упаковывает картинку каждой строки в PNG в памяти
/// (`ImageData::SetPix`), а статическая leptonica сервера собрана без libpng (build/Containerfile.musl) -
/// на каждую строку `changeFormatForMissingLib: png library missing; output bmp format`. BMP читается
/// обратно так же и дешевле сжатия PNG, распознавание не меняется
///
/// Создание экземпляра - вообще без сообщений: Tesseract в конструкторе (`DebugPixa`) загружает шрифт для отладочных
/// картинок, он встроен в leptonica в TIFF, а libtiff в статической сборке нет - на каждый экземпляр 4 строки
/// `pixReadMemTiff: function not present ... bmfCreate: font pixa not made`. Шрифт распознаванию не нужен.
/// Уровень сообщений leptonica глобальный: создание экземпляров - по одному, под блокировкой
static LEPTONICA_QUIET: std::sync::Mutex<()> = std::sync::Mutex::new(());

#[allow(non_camel_case_types)]
type TessResultIterator = c_void;
#[allow(non_camel_case_types)]
type TessPageIterator = c_void;

unsafe extern "C"
{
    fn TessBaseAPICreate() -> *mut TessBaseAPI;
    fn TessBaseAPIDelete(handle: *mut TessBaseAPI);
    #[allow(clippy::too_many_arguments)]
    fn TessBaseAPIInit5(handle: *mut TessBaseAPI, data: *const c_char, data_size: c_int, language: *const c_char, mode: c_int,
        configs: *mut *mut c_char, configs_size: c_int, vars_vec: *mut *mut c_char, vars_values: *mut *mut c_char,
        vars_vec_size: usize, set_only_non_debug_params: c_int) -> c_int;
    fn TessBaseAPISetVariable(handle: *mut TessBaseAPI, name: *const c_char, value: *const c_char) -> c_int;
    fn TessBaseAPISetPageSegMode(handle: *mut TessBaseAPI, mode: c_int);
    fn TessBaseAPISetImage(handle: *mut TessBaseAPI, imagedata: *const c_uchar, width: c_int, height: c_int,
        bytes_per_pixel: c_int, bytes_per_line: c_int);
    fn TessBaseAPISetSourceResolution(handle: *mut TessBaseAPI, ppi: c_int);
    fn TessBaseAPIGetUTF8Text(handle: *mut TessBaseAPI) -> *mut c_char;
    fn TessBaseAPIMeanTextConf(handle: *mut TessBaseAPI) -> c_int;
    fn TessBaseAPIRecognize(handle: *mut TessBaseAPI, monitor: *mut c_void) -> c_int;
    fn TessBaseAPIGetIterator(handle: *mut TessBaseAPI) -> *mut TessResultIterator;
    fn TessResultIteratorDelete(handle: *mut TessResultIterator);
    fn TessResultIteratorGetPageIterator(handle: *mut TessResultIterator) -> *mut TessPageIterator;
    fn TessResultIteratorNext(handle: *mut TessResultIterator, level: c_int) -> c_int;
    fn TessResultIteratorGetUTF8Text(handle: *const TessResultIterator, level: c_int) -> *mut c_char;
    fn TessPageIteratorIsAtBeginningOf(handle: *const TessPageIterator, level: c_int) -> c_int;
    fn TessPageIteratorBoundingBox(handle: *const TessPageIterator, level: c_int, left: *mut c_int, top: *mut c_int,
        right: *mut c_int, bottom: *mut c_int) -> c_int;
    fn TessBaseAPIClear(handle: *mut TessBaseAPI);
    fn TessDeleteText(text: *const c_char);
    /// leptonica: минимальная важность сообщений в stderr, возвращает прежнюю
    fn setMsgSeverity(newsev: c_int) -> c_int;
}

/// Изображение страницы: 8 бит на пиксель (оттенки серого), строки подряд без выравнивания
pub struct GrayImage<'a>
{
    pub pixels: &'a [u8],
    pub width: u32,
    pub height: u32,
    /// разрешение скана: Tesseract по нему оценивает размер шрифта
    pub ppi: u32,
}

/// Результат распознавания страницы
pub struct Recognized
{
    /// строки через `\n`, абзацы через пустую строку
    pub text: String,
    /// средняя уверенность по словам, 0..100: у страницы, распознанной боком или вверх ногами, низкая
    pub confidence: i32,
}

/// Распознанная страница с рамками символов
pub struct Layout
{
    /// текст из символов: слова через пробел, строки через `\n`
    pub text: String,
    pub confidence: i32,
    pub symbols: Vec<Symbol>,
}

/// Символ: где он в тексте [`Layout::text`] и где на изображении
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Symbol
{
    /// байтовое смещение в тексте
    pub offset: u32,
    /// рамка в пикселях изображения: левый, верхний, правый, нижний край
    pub rect: [u32; 4],
}

/// Экземпляр Tesseract с загруженным русским языком
pub struct Tesseract
{
    handle: *mut TessBaseAPI,
}

// экземпляр можно передать в другой поток, но не использовать из нескольких сразу (нет Sync)
unsafe impl Send for Tesseract {}

impl Tesseract
{
    pub fn new() -> anyhow::Result<Self>
    {
        let _quiet = LEPTONICA_QUIET.lock().unwrap_or_else(|e| e.into_inner());
        // SAFETY: глобальная настройка leptonica без указателей; после создания - только ошибки (в том числе при выходе
        // по ошибке ниже)
        unsafe { setMsgSeverity(L_SEVERITY_NONE); }
        struct Restore;
        impl Drop for Restore
        {
            fn drop(&mut self)
            {
                // SAFETY: как выше
                unsafe { setMsgSeverity(L_SEVERITY_ERROR); }
            }
        }
        let _restore = Restore;
        // SAFETY: TessBaseAPICreate без аргументов, NULL проверяется
        let handle = unsafe { TessBaseAPICreate() };
        if handle.is_null()
        {
            bail!("Tesseract: не удалось создать экземпляр");
        }
        // дальше handle освобождается в Drop, в том числе при ошибке инициализации
        let tesseract = Self { handle };
        let size = c_int::try_from(RUS_TRAINEDDATA.len()).context("Tesseract: слишком большой traineddata")?;
        // SAFETY: данные языка статические, Tesseract копирует их при загрузке; строки - литералы с \0
        let code = unsafe
        {
            TessBaseAPIInit5(handle, RUS_TRAINEDDATA.as_ptr().cast(), size, c"rus".as_ptr(), OEM_LSTM_ONLY,
                std::ptr::null_mut(), 0, std::ptr::null_mut(), std::ptr::null_mut(), 0, 0)
        };
        if code != 0
        {
            bail!("Tesseract: не удалось загрузить язык rus (код {})", code);
        }
        // SAFETY: handle инициализирован, строки - литералы с \0
        unsafe
        {
            TessBaseAPISetPageSegMode(handle, PSM_SINGLE_BLOCK);
            // отладочные сообщения Tesseract пишет в stderr, сервису они не нужны
            TessBaseAPISetVariable(handle, c"debug_file".as_ptr(), c"/dev/null".as_ptr());
        }
        Ok(tesseract)
    }

    /// Текст страницы и уверенность распознавания
    pub fn recognize(&mut self, image: &GrayImage) -> anyhow::Result<Recognized>
    {
        self.set_image(image)?;
        // SAFETY: изображение установлено set_image и живет до конца вызова; Clear - в этой же функции
        unsafe
        {
            let text = TessBaseAPIGetUTF8Text(self.handle);
            let result = if text.is_null()
            {
                Err(anyhow::anyhow!("Tesseract: не удалось распознать страницу"))
            }
            else
            {
                let owned = CStr::from_ptr(text).to_string_lossy().into_owned();
                TessDeleteText(text);
                // после GetUTF8Text страница уже распознана, уверенность считается по ее словам
                Ok(Recognized { text: owned, confidence: TessBaseAPIMeanTextConf(self.handle) })
            };
            // изображение и результаты страницы освобождаются сразу, язык остается загруженным
            TessBaseAPIClear(self.handle);
            result
        }
    }

    /// Текст страницы с рамками символов (для подсветки отличий на изображении). Медленнее [`Self::recognize`]
    /// на проход по символам - только там, где рамки нужны
    pub fn recognize_layout(&mut self, image: &GrayImage) -> anyhow::Result<Layout>
    {
        self.set_image(image)?;
        // SAFETY: изображение установлено set_image и живет до конца вызова; итератор удаляется до Clear,
        // строки символов освобождаются TessDeleteText сразу после копирования
        unsafe
        {
            let result = if TessBaseAPIRecognize(self.handle, std::ptr::null_mut()) != 0
            {
                Err(anyhow::anyhow!("Tesseract: не удалось распознать страницу"))
            }
            else
            {
                let mut layout = Layout { text: String::new(), confidence: TessBaseAPIMeanTextConf(self.handle), symbols: Vec::new() };
                let iter = TessBaseAPIGetIterator(self.handle);
                // пустая страница - итератора нет
                if !iter.is_null()
                {
                    let page = TessResultIteratorGetPageIterator(iter);
                    loop
                    {
                        let symbol = TessResultIteratorGetUTF8Text(iter, RIL_SYMBOL);
                        if !symbol.is_null()
                        {
                            if !layout.text.is_empty()
                            {
                                if TessPageIteratorIsAtBeginningOf(page, RIL_TEXTLINE) != 0 { layout.text.push('\n'); }
                                else if TessPageIteratorIsAtBeginningOf(page, RIL_WORD) != 0 { layout.text.push(' '); }
                            }
                            let (mut left, mut top, mut right, mut bottom) = (0, 0, 0, 0);
                            TessPageIteratorBoundingBox(page, RIL_SYMBOL, &raw mut left, &raw mut top, &raw mut right, &raw mut bottom);
                            let rect = [left, top, right, bottom].map(|v| u32::try_from(v).unwrap_or(0));
                            layout.symbols.push(Symbol { offset: layout.text.len() as u32, rect });
                            layout.text.push_str(&CStr::from_ptr(symbol).to_string_lossy());
                            TessDeleteText(symbol);
                        }
                        if TessResultIteratorNext(iter, RIL_SYMBOL) == 0
                        {
                            break;
                        }
                    }
                    TessResultIteratorDelete(iter);
                }
                Ok(layout)
            };
            TessBaseAPIClear(self.handle);
            result
        }
    }

    /// Изображение для распознавания: проверка размера, буфер читается Tesseract до `TessBaseAPIClear`
    fn set_image(&mut self, image: &GrayImage) -> anyhow::Result<()>
    {
        let expected = image.width as usize * image.height as usize;
        if image.width == 0 || image.height == 0 || image.pixels.len() != expected
        {
            bail!("Tesseract: размер изображения {}x{} не совпадает с числом пикселей {}", image.width, image.height, image.pixels.len());
        }
        let width = c_int::try_from(image.width).context("Tesseract: слишком широкое изображение")?;
        let height = c_int::try_from(image.height).context("Tesseract: слишком высокое изображение")?;
        let ppi = c_int::try_from(image.ppi).unwrap_or(300);
        // SAFETY: буфер проверен на размер width*height, 1 байт на пиксель; вызывающий освобождает изображение
        // TessBaseAPIClear, пока image жив
        unsafe
        {
            TessBaseAPISetImage(self.handle, image.pixels.as_ptr(), width, height, 1, width);
            TessBaseAPISetSourceResolution(self.handle, ppi);
        }
        Ok(())
    }
}

impl Drop for Tesseract
{
    fn drop(&mut self)
    {
        // SAFETY: handle создан TessBaseAPICreate и больше нигде не используется
        unsafe { TessBaseAPIDelete(self.handle) };
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    fn fixture() -> (Vec<u8>, u32, u32)
    {
        let png = include_bytes!("../tests/fixtures/title_300dpi.png");
        let mut decoder = zune_png::PngDecoder::new(zune_png::zune_core::bytestream::ZCursor::new(png));
        let pixels = decoder.decode_raw().unwrap();
        let (width, height) = decoder.dimensions().unwrap();
        assert_eq!(pixels.len(), width * height, "фикстура - оттенки серого 8 бит");
        (pixels, width as u32, height as u32)
    }

    #[test]
    fn recognizes_title()
    {
        let (pixels, width, height) = fixture();
        let mut tesseract = Tesseract::new().unwrap();
        let recognized = tesseract.recognize(&GrayImage { pixels: &pixels, width, height, ppi: 300 }).unwrap();
        assert!(recognized.confidence > 80, "уверенность {}", recognized.confidence);
        let text = recognized.text.split_whitespace().collect::<Vec<_>>().join(" ");
        // настоящее расхождение с карточкой документа 1300202612020012: в карточке «субсидий»
        assert!(text.contains("гранта в форме субсидии Федеральному государственному бюджетному"), "{text}");
        // экземпляр переиспользуется
        let again = tesseract.recognize(&GrayImage { pixels: &pixels, width, height, ppi: 300 }).unwrap();
        assert_eq!(again.text.split_whitespace().collect::<Vec<_>>().join(" "), text);
    }

    #[test]
    fn layout_matches_text()
    {
        let (pixels, width, height) = fixture();
        let mut tesseract = Tesseract::new().unwrap();
        let image = GrayImage { pixels: &pixels, width, height, ppi: 300 };
        let plain = tesseract.recognize(&image).unwrap();
        let layout = tesseract.recognize_layout(&image).unwrap();
        // тот же текст, что у recognize (с точностью до пробелов)
        let words = |t: &str| t.split_whitespace().collect::<Vec<_>>().join(" ");
        assert_eq!(words(&layout.text), words(&plain.text));
        assert_eq!(layout.confidence, plain.confidence);
        // у каждого непробельного символа есть рамка, смещения по возрастанию и указывают на начало символа
        assert_eq!(layout.symbols.len(), layout.text.chars().filter(|c| !c.is_whitespace()).count());
        assert!(layout.symbols.windows(2).all(|w| w[0].offset < w[1].offset));
        for s in &layout.symbols
        {
            assert!(layout.text.is_char_boundary(s.offset as usize));
            let [l, t, r, b] = s.rect;
            assert!(l < r && t < b && r <= width && b <= height, "{:?}", s);
        }
        // «М» и «о» из «Мордовия»: соседние буквы одной строки, вторая правее
        let at = layout.text.find("Мордовия").unwrap() as u32;
        let i = layout.symbols.iter().position(|s| s.offset == at).unwrap();
        let (m, o) = (layout.symbols[i].rect, layout.symbols[i + 1].rect);
        assert!(o[0] >= m[2] - 2 && o[0] < m[2] + 40, "{m:?} {o:?}");
        assert!(o[1] < m[3] && m[1] < o[3], "одна строка: {m:?} {o:?}");
    }

    #[test]
    fn rejects_wrong_size()
    {
        let mut tesseract = Tesseract::new().unwrap();
        assert!(tesseract.recognize(&GrayImage { pixels: &[0; 10], width: 4, height: 4, ppi: 300 }).is_err());
    }

    #[test]
    fn instance_moves_between_threads()
    {
        let (pixels, width, height) = fixture();
        let mut tesseract = Tesseract::new().unwrap();
        let text = std::thread::spawn(move || tesseract.recognize(&GrayImage { pixels: &pixels, width, height, ppi: 300 }).unwrap().text)
            .join()
            .unwrap();
        assert!(text.contains("Мордовия"), "{text}");
    }
}
