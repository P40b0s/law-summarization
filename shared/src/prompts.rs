//! Тексты запросов к модели при суммаризации (`[prompts]` config.toml сервера)
use serde::{Deserialize, Serialize};

/// `[prompts]` - тексты запросов к модели. Реквизиты документа («начни дословно со слов ...») и сам текст
/// добавляются сервисом, в промптах их нет
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(default)]
pub struct PromptsSettings
{
    /// инструкция итогового краткого содержания
    pub summary: String,
    /// требования к изложению: добавляются к краткому содержанию, пересказу фрагмента и объединению пересказов
    pub style: String,
    /// примечание о мусоре распознавания: к краткому содержанию и пересказу фрагмента (текст от Tesseract)
    pub ocr_note: String,
    /// пересказ фрагмента большого документа; подстановки `{document}` (реквизиты), `{first_page}`,
    /// `{last_page}`, `{pages}` (всего страниц)
    pub fragment: String,
    /// объединение пересказов фрагментов, когда все вместе не помещаются в контекст
    pub combine: String,
    /// итоговое краткое содержание по пересказам фрагментов (после `summary`)
    pub from_fragments: String,
    /// распознавание страницы моделью (подстраховка Tesseract)
    pub ocr: String,
}

impl Default for PromptsSettings
{
    fn default() -> Self
    {
        Self
        {
            summary: "Составь краткое содержание этого документа в 2-6 предложениях. Не указывай кем подписан, принят или одобрен документ, нужно только краткое содержание текста.".to_owned(),
            style: "Наименования государств, органов власти, организаций и документов пиши полностью, как в тексте документа: «Российская Федерация», «Правительство Российской Федерации», а не «РФ», «Правительство РФ». Не сокращай слова и не вводи аббревиатуры, которых нет в тексте.".to_owned(),
            ocr_note: "Текст получен автоматическим распознаванием скана: в нем бывают ошибки распознавания и бессмысленные наборы символов (обрывки таблиц, печатей, подписей, штампов электронной подписи). Пропускай такие фрагменты, не пересказывай и не домысливай их; таблицы излагай по смыслу строк, если он понятен.".to_owned(),
            fragment: "Это фрагмент документа \"{document}\", страницы {first_page}-{last_page} из {pages}. Перескажи его содержание подробно, но сжато: сохрани все существенные положения, изменения, сроки и суммы. Без комментариев, только пересказ.".to_owned(),
            combine: "Ниже пересказы последовательных частей одного документа. Объедини их в один связный пересказ, сохрани вид документа, номер и дату если они есть, все существенные положения, изменения, сроки и суммы. Без комментариев, только пересказ.".to_owned(),
            from_fragments: "Ниже приведены пересказы последовательных частей одного документа, сделай итоговое краткое содержание всего документа на их основе.".to_owned(),
            ocr: "Распознай весь текст с этого изображения дословно, без исправлений и пересказа. Запиши его в markdown формате, используй заголовки, списки и таблицы. Без комментариев, закончи, когда текст на изображении кончится".to_owned(),
        }
    }
}

impl PromptsSettings
{
    /// Запрос пересказа фрагмента с подстановками
    pub fn fragment(&self, document: &str, first_page: u32, last_page: u32, pages: u32) -> String
    {
        self.fragment
            .replace("{document}", document)
            .replace("{first_page}", &first_page.to_string())
            .replace("{last_page}", &last_page.to_string())
            .replace("{pages}", &pages.to_string())
    }

    /// Ошибки в `errors`: пустой обязательный промпт, неизвестная подстановка в `fragment`
    pub fn validate(&self, errors: &mut Vec<String>)
    {
        let all = [("summary", &self.summary), ("style", &self.style), ("ocr_note", &self.ocr_note), ("fragment", &self.fragment),
            ("combine", &self.combine), ("from_fragments", &self.from_fragments), ("ocr", &self.ocr)];
        for (name, text) in all
        {
            // style и ocr_note можно отключить пустой строкой, без остальных запрос теряет смысл
            if text.trim().is_empty() && name != "style" && name != "ocr_note"
            {
                errors.push(format!("prompts.{} не задан", name));
            }
        }
        // опечатка в подстановке ушла бы в модель как есть
        let mut rest = self.fragment.as_str();
        while let Some(start) = rest.find('{')
        {
            let Some(len) = rest[start..].find('}') else { break };
            let name = &rest[start + 1..start + len];
            if !["document", "first_page", "last_page", "pages"].contains(&name)
            {
                errors.push(format!("prompts.fragment: неизвестная подстановка {{{}}} (есть {{document}}, {{first_page}}, {{last_page}}, {{pages}})", name));
            }
            rest = &rest[start + len + 1..];
        }
    }
}

/// Текущие промпты и значения по умолчанию (для кнопки «по умолчанию» в клиенте)
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct PromptsResponse
{
    pub prompts: PromptsSettings,
    pub defaults: PromptsSettings,
}
