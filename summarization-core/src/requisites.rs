//! Реквизиты документа из `complex_name` карточки портала.
//! Формат: первая строка - реквизиты (`Указ Президента Российской Федерации от 12.10.2026 № 730`),
//! вторая (не у всех документов) - наименование в кавычках.

use chrono::{Datelike, NaiveDate};

const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

#[derive(Debug, PartialEq)]
pub struct Requisites
{
    /// реквизиты в формате краткого содержания, сначала дата, потом номер: `Федеральный закон от 12 октября 2026 года № 339-ФЗ`
    pub text: String,
    /// номер документа: `339-ФЗ`
    pub number: String,
}

/// Разбирает первую строку `complex_name` вида `<вид> от ДД.ММ.ГГГГ № <номер>`
pub fn parse(complex_name: &str) -> Option<Requisites>
{
    let line = first_line(complex_name)?;
    let (kind, rest) = line.rsplit_once(" от ")?;
    let (date, number) = rest.split_once(" № ")?;
    let date = NaiveDate::parse_from_str(date.trim(), "%d.%m.%Y").ok()?;
    let (kind, number) = (kind.trim(), number.trim());
    if kind.is_empty() || number.is_empty()
    {
        return None;
    }
    Some(Requisites
    {
        text: format!("{} от {} {} {} года № {}", kind, date.day(), MONTHS[date.month0() as usize], date.year(), number),
        number: number.to_owned(),
    })
}

/// Наименование документа (вторая строка без кавычек), у части актов его нет
pub fn title(complex_name: &str) -> Option<&str>
{
    let title = complex_name.lines().nth(1)?.trim().trim_matches('"').trim();
    (!title.is_empty()).then_some(title)
}

/// Первая строка `complex_name` - реквизиты как они даны на портале
pub fn first_line(complex_name: &str) -> Option<&str>
{
    complex_name.lines().next().map(str::trim).filter(|l| !l.is_empty())
}

/// Инструкция для итогового краткого содержания: `base` (`prompts.summary`) и реквизиты документа
pub fn summary_instruction(base: &str, complex_name: &str) -> String
{
    let title = title(complex_name).map(|t| format!(" Наименование документа: \"{}\".", t)).unwrap_or_default();
    match (parse(complex_name), first_line(complex_name))
    {
        (Some(requisites), _) => format!("{} Начни краткое содержание дословно со слов \"{}\" и продолжи изложением сути документа.{}", base, requisites.text, title),
        (None, Some(line)) => format!("{} Начни с вида, даты и номера документа, реквизиты документа: \"{}\".{}", base, line, title),
        (None, None) => format!("{} Начни с вида документа, его даты и номера, если они указаны в тексте, не придумывай их.", base),
    }
}

/// Если модель не указала номер документа - добавляет реквизиты в начало краткого содержания
pub fn ensure_requisites(complex_name: &str, summary: String) -> String
{
    match parse(complex_name)
    {
        Some(requisites) if !summary.contains(&requisites.number) => format!("{}. {}", requisites.text, summary.trim()),
        _ => summary,
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    const LAW: &str = "Федеральный закон от 12.10.2026 № 339-ФЗ\n \"О ратификации Соглашения между Правительством Российской Федерации и Правительством Республики Индии\"";
    const NO_TITLE: &str = "Постановление Правительства Российской Федерации от 01.03.2026 № 245";

    #[test]
    fn parses_requisites()
    {
        assert_eq!(parse(LAW), Some(Requisites { text: "Федеральный закон от 12 октября 2026 года № 339-ФЗ".to_owned(), number: "339-ФЗ".to_owned() }));
        assert_eq!(parse(NO_TITLE).unwrap().text, "Постановление Правительства Российской Федерации от 1 марта 2026 года № 245");
        assert_eq!(parse("Указ Президента Российской Федерации от 12.10.2026 № 375-рп").unwrap().number, "375-рп");
        assert_eq!(parse("что-то без реквизитов"), None);
        assert_eq!(parse(""), None);
    }

    #[test]
    fn title_is_optional()
    {
        assert_eq!(title(LAW), Some("О ратификации Соглашения между Правительством Российской Федерации и Правительством Республики Индии"));
        assert_eq!(title(NO_TITLE), None);
    }

    #[test]
    fn instruction_contains_requisites()
    {
        let instruction = summary_instruction("Составь.", LAW);
        assert!(instruction.starts_with("Составь. "));
        assert!(instruction.contains("дословно со слов \"Федеральный закон от 12 октября 2026 года № 339-ФЗ\""));
        assert!(instruction.contains("Наименование документа"));
        assert!(!summary_instruction("Составь.", NO_TITLE).contains("Наименование документа"));
        assert!(summary_instruction("Составь.", "").contains("не придумывай"));
    }

    #[test]
    fn adds_missing_requisites()
    {
        let ok = "Федеральный закон от 12 октября 2026 года № 339-ФЗ ратифицирует соглашение.".to_owned();
        assert_eq!(ensure_requisites(LAW, ok.clone()), ok);
        assert_eq!(ensure_requisites(LAW, "Ратифицирует соглашение.".to_owned()), "Федеральный закон от 12 октября 2026 года № 339-ФЗ. Ратифицирует соглашение.");
        assert_eq!(ensure_requisites("", "Текст.".to_owned()), "Текст.");
    }
}
