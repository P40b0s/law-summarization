//! Слова наименования, которых нет в словаре русского языка. Подсказка, а не решение: слово не из словаря - и
//! опечатка в карточке, и редкий термин или имя собственное, а опечатка может дать и другое верное слово
//! («субсидий» вместо «субсидии»). Используется перед мнением модели: слова называются ей в запросе и оператору
//! в сообщении, решение по-прежнему за моделью.
//!
//! Словарь - ru_RU из LibreOffice (А. И. Лебедев, лицензия в `dictionaries/README_ru_RU.txt`), встроен в бинарник

use std::sync::LazyLock;

use spellbook::Dictionary;
use tracing::warn;

const AFF: &str = include_str!("../../dictionaries/ru_RU.aff");
const DIC: &str = include_str!("../../dictionaries/ru_RU.dic");

/// Разбирается при первом обращении (~сотни мс), ошибка разбора - проверки орфографии нет
static DICTIONARY: LazyLock<Option<Dictionary>> = LazyLock::new(||
{
    // в словаре часть слов только с «ё» (учёт), в карточках пишут «е» - такие слова добавляются и с «е»
    let mut dic = String::with_capacity(DIC.len() + DIC.len() / 16);
    for line in DIC.lines()
    {
        dic.push_str(line);
        dic.push('\n');
        if line.contains('ё')
        {
            dic.push_str(&line.replace('ё', "е"));
            dic.push('\n');
        }
    }
    Dictionary::new(AFF, &dic)
        .inspect_err(|e| warn!("Словарь ru_RU не загружен, проверки орфографии нет: {}", e))
        .ok()
});

/// Загрузка словаря заранее, вне асинхронного потока
pub async fn load()
{
    let _ = tokio::task::spawn_blocking(|| LazyLock::force(&DICTIONARY).is_some()).await;
}

/// Слова `text`, которые задевают байтовые диапазоны `spans` (пустой диапазон на границе слова задевает его) и
/// которых нет в словаре. Проверяются только кириллические слова от 3 букв, не аббревиатуры (все заглавные);
/// слова через дефис - по частям. Порядок как в тексте, без повторов
pub fn unknown_words<'a>(text: &'a str, spans: &[(usize, usize)]) -> Vec<&'a str>
{
    let Some(dictionary) = DICTIONARY.as_ref() else { return Vec::new() };
    let mut unknown: Vec<&str> = Vec::new();
    for (start, word) in words(text)
    {
        let end = start + word.len();
        if !spans.iter().any(|&(s, e)| s <= end && e >= start) || !checkable(word) || unknown.contains(&word)
        {
            continue;
        }
        if !dictionary.check(word) && !dictionary.check(&word.replace('ё', "е"))
        {
            unknown.push(word);
        }
    }
    unknown
}

/// Слова из букв (дефис разделяет) с байтовым смещением
fn words(text: &str) -> impl Iterator<Item = (usize, &str)>
{
    text.split(|c: char| !c.is_alphabetic())
        .filter(|w| !w.is_empty())
        .map(move |w| (w.as_ptr() as usize - text.as_ptr() as usize, w))
}

fn checkable(word: &str) -> bool
{
    word.chars().count() >= 3
        && word.chars().all(|c| matches!(c, 'а'..='я' | 'А'..='Я' | 'ё' | 'Ё'))
        && word.chars().any(char::is_lowercase)
}

#[cfg(test)]
mod tests
{
    use super::*;

    fn all(text: &str) -> Vec<&str>
    {
        unknown_words(text, &[(0, text.len())])
    }

    #[test]
    fn finds_misspelled_words()
    {
        let start = std::time::Instant::now();
        assert!(DICTIONARY.is_some());
        println!("словарь загружен за {:?}", start.elapsed());
        assert!(all("О внесении изменений в постановление Правительства Российской Федерации от 12 мая 2026 г.").is_empty());
        assert!(all("Об утверждении Правил предоставления субсидий из федерального бюджета").is_empty());
        // «е» вместо «ё», дефис, аббревиатура
        assert!(all("Об учете объектов Кабардино-Балкарской Республики в ФНС России").is_empty());
        assert_eq!(all("О внесении изменеий в порядок предоставлния субсидий"), ["изменеий", "предоставлния"]);
        // верное, но другое слово словарь не замечает - решает модель
        assert!(all("Правил предоставления субсидии").is_empty());
    }

    #[test]
    fn only_words_touching_differences()
    {
        let text = "О внесении изменеий в порядок предоставлния субсидий";
        let at = text.find("предоставлния").unwrap();
        assert_eq!(unknown_words(text, &[(at + 4, at + 5)]), ["предоставлния"]);
        // пустое отличие (пропущен символ) на границе слова
        assert_eq!(unknown_words(text, &[(at, at)]), ["предоставлния"]);
        assert!(unknown_words(text, &[]).is_empty());
    }
}
