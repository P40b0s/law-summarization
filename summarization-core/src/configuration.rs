use serde::{Deserialize, Serialize};
pub use ai_core::AiConfiguration;

/// Настройки суммаризации: секции `[ai]`, `[processing]`, `[storage]`, `[ocr]` и `[prompts]` файла config.toml
#[derive(Serialize, Deserialize, Debug, Clone)]
pub struct CoreConfiguration
{
    pub ai: AiConfiguration,
    #[serde(default)]
    pub processing: ProcessingConfiguration,
    #[serde(default)]
    pub storage: StorageConfiguration,
    #[serde(default)]
    pub ocr: OcrConfiguration,
    #[serde(default)]
    pub prompts: PromptsConfiguration,
}

/// `[prompts]` - тексты запросов к модели. Реквизиты документа («начни дословно со слов ...») и сам текст
/// добавляются сервисом, в промптах их нет
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct PromptsConfiguration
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

impl Default for PromptsConfiguration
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

impl PromptsConfiguration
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

    fn validate(&self, errors: &mut Vec<String>)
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

/// `[ocr]` - распознавание текста страниц для суммаризации и проверок: Tesseract по сканам 300 dpi из PDF
/// документа (замер в TODO.md: точнее и в разы быстрее модели). PDF не получен или больше `max_pdf_mb` - ошибка
/// документа. Модель - подстраховка отдельных страниц: распознает по изображению ~78 dpi, если Tesseract не справился
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct OcrConfiguration
{
    /// потоков Tesseract (страниц одновременно), 0 - половина ядер, но не больше 8.
    /// Память: ~45 МБ на поток (страница A4 при 300 dpi)
    pub threads: usize,
    /// PDF больше (МБ) не скачивается - ошибка документа.
    /// PDF держится в памяти, пока распознается документ (суммаризация и проверка - по одному одновременно)
    pub max_pdf_mb: u64,
}

impl Default for OcrConfiguration
{
    fn default() -> Self
    {
        Self { threads: 0, max_pdf_mb: 200 }
    }
}

impl OcrConfiguration
{
    /// число потоков с учетом `threads = 0`
    pub fn threads(&self) -> usize
    {
        match self.threads
        {
            0 => std::thread::available_parallelism().map_or(1, |n| n.get() / 2).clamp(1, 8),
            n => n,
        }
    }
}

/// `[processing]` - расписание и ограничения обработки
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct ProcessingConfiguration
{
    /// период проверки новых документов, мин
    pub check_period_min: u64,
    /// сколько дней назад проверять при старте
    pub retro_days: u64,
    /// документы с большим количеством страниц не обрабатываются
    pub max_pages: usize,
    /// сколько раз пытаться обработать документ, завершающийся ошибкой
    pub max_attempts: usize,
}

/// `[storage]` - база данных
#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(default)]
pub struct StorageConfiguration
{
    /// путь к файлу базы SQLite, относительный - от рабочей директории
    pub database: String,
    /// сколько дней хранить распознанный текст страниц
    pub page_cache_days: u32,
}

impl Default for ProcessingConfiguration
{
    fn default() -> Self
    {
        Self
        {
            check_period_min: 30,
            retro_days: 5,
            max_pages: 300,
            max_attempts: 3,
        }
    }
}
impl Default for StorageConfiguration
{
    fn default() -> Self
    {
        Self
        {
            database: "law_summaries.sq3".to_owned(),
            page_cache_days: 30,
        }
    }
}

impl CoreConfiguration
{
    /// Конфигурация с умолчаниями, модель задается явно
    pub fn new(model: &str) -> Self
    {
        Self
        {
            ai: AiConfiguration::new(model),
            processing: ProcessingConfiguration::default(),
            storage: StorageConfiguration::default(),
            ocr: OcrConfiguration::default(),
            prompts: PromptsConfiguration::default(),
        }
    }

    /// Проверка значений, которые нельзя выразить типами. Возвращает все найденные ошибки сразу
    pub fn validate(&self) -> Vec<String>
    {
        let mut errors = Vec::new();
        self.ai.validate(&mut errors);
        let mut check = |ok: bool, message: &str| if !ok { errors.push(message.to_owned()) };
        check(self.processing.check_period_min > 0, "processing.check_period_min должен быть больше 0");
        check(self.processing.max_pages > 0, "processing.max_pages должен быть больше 0");
        check(self.processing.max_attempts > 0, "processing.max_attempts должен быть больше 0");
        check(!self.storage.database.trim().is_empty(), "storage.database не задан");
        check(self.ocr.threads <= 64, "ocr.threads больше 64 - вероятно опечатка");
        check(self.ocr.max_pdf_mb > 0, "ocr.max_pdf_mb должен быть больше 0");
        self.prompts.validate(&mut errors);
        errors
    }
}

/// Конфигурация для тестов, которые ходят в llama: модель qwen3.6
#[cfg(test)]
pub fn test_configuration() -> CoreConfiguration
{
    CoreConfiguration::new("qwen3.6")
}

#[cfg(test)]
mod tests
{
    use super::*;
    use figment::{Figment, providers::{Format, Toml}};

    fn parse(toml: &str) -> Result<CoreConfiguration, Box<figment::Error>>
    {
        Figment::new().merge(Toml::string(toml)).extract().map_err(Box::new)
    }

    #[test]
    fn defaults_and_required_fields()
    {
        let config = parse("[ai]\nmodel = \"qwen\"").unwrap();
        assert_eq!(config.processing.check_period_min, 30);
        assert_eq!(config.storage.database, "law_summaries.sq3");
        assert!(config.ocr.threads() >= 1);
        assert_eq!(config.ocr.max_pdf_mb, 200);
        let config = parse("[ai]\nmodel = \"qwen\"\n[ocr]\nthreads = 3").unwrap();
        assert_eq!(config.ocr.threads(), 3);
        assert!(config.validate().is_empty());
        // модель обязательна
        assert!(parse("[ai]\nurl = \"http://127.0.0.1:8080\"").is_err());
    }

    #[test]
    fn validation_errors()
    {
        let config = parse(r#"
            [ai]
            model = ""
            url = "10.0.0.2:8080"
            [processing]
            check_period_min = 0
        "#).unwrap();
        let errors = config.validate();
        assert_eq!(errors.len(), 3, "{errors:?}");
    }

    #[test]
    fn prompts()
    {
        let config = parse("[ai]\nmodel = \"qwen\"\n[prompts]\nstyle = \"\"").unwrap();
        assert!(config.validate().is_empty(), "style можно отключить");
        assert!(config.prompts.summary.contains("2-6 предложениях"), "остальные - по умолчанию");
        assert_eq!(config.prompts.fragment("Указ № 5", 3, 7, 20).split(". Перескажи").next(), Some("Это фрагмент документа \"Указ № 5\", страницы 3-7 из 20"));
        let config = parse("[ai]\nmodel = \"qwen\"\n[prompts]\nsummary = \" \"\nfragment = \"страницы {first}-{last_page}\"").unwrap();
        let errors = config.validate();
        assert_eq!(errors.len(), 2, "{errors:?}");
        assert!(errors[1].contains("{first}"), "{errors:?}");
    }
}
