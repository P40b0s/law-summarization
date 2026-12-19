//! Распознавание текста страниц PDF без модели: отрисовка страницы (hayro) и Tesseract.
//!
//! - [`PdfDocument`] - PDF документа, страницы в оттенках серого;
//! - [`Tesseract`] - один экземпляр распознавания (не потокобезопасен);
//! - [`OcrEngine`] - пул потоков с экземплярами Tesseract для сервиса;
//! - [`TitleDetector`] - поиск наименования и штампа на первой странице (YOLO, ONNX)

mod columns;
mod detector;
mod engine;
mod frames;
mod orientation;
mod pdf;
mod tesseract;

pub use detector::{DetectedClass, Detection, TitleDetector, title_layouts};
pub use engine::{OcrEngine, ROTATION_DPI};
pub use frames::{FrameSettings, PageCleanup, despeckle, erase_frames};
pub use orientation::{PageLayout, PageSymbol, Rotation, layout_upright, page_rotation, recognize_upright};
pub use pdf::{GrayPage, PdfDocument};
pub use tesseract::{GrayImage, Layout, Recognized, Symbol, Tesseract};

/// Оценка числа токенов текста для модели (Qwen) без запроса к ней: по замеру на страницах портала
/// 1.84..2.90 символа на токен (в среднем 2.43), берется 1.8 - фрагменты не переполнят контекст.
/// Суммаризация считает токены точно (`/tokenize` llama-server), оценка - если llama недоступна
pub fn estimate_tokens(text: &str) -> usize
{
    (text.chars().count() * 5).div_ceil(9)
}

#[cfg(test)]
mod tests
{
    #[test]
    fn estimates_tokens()
    {
        assert_eq!(super::estimate_tokens(""), 0);
        assert_eq!(super::estimate_tokens("Постановление"), 8);
    }
}
