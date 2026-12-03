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
    fn TessBaseAPIClear(handle: *mut TessBaseAPI);
    fn TessDeleteText(text: *const c_char);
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
        let expected = image.width as usize * image.height as usize;
        if image.width == 0 || image.height == 0 || image.pixels.len() != expected
        {
            bail!("Tesseract: размер изображения {}x{} не совпадает с числом пикселей {}", image.width, image.height, image.pixels.len());
        }
        let width = c_int::try_from(image.width).context("Tesseract: слишком широкое изображение")?;
        let height = c_int::try_from(image.height).context("Tesseract: слишком высокое изображение")?;
        let ppi = c_int::try_from(image.ppi).unwrap_or(300);
        // SAFETY: буфер проверен на размер width*height, 1 байт на пиксель; Tesseract читает его только до
        // TessBaseAPIClear в этой же функции, а image живет дольше вызова
        unsafe
        {
            TessBaseAPISetImage(self.handle, image.pixels.as_ptr(), width, height, 1, width);
            TessBaseAPISetSourceResolution(self.handle, ppi);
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
