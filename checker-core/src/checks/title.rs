//! Наименование из `complex_name` карточки против первой страницы документа.
//!
//! Сравнивается только наименование: оно всегда на первой странице. Номер и дата не сравниваются - они стоят
//! где угодно (у законов и указов в конце, у министерств в полях бланка рядом со штампом регистрации Минюста
//! со своими номером и датой) и дают ложные ошибки.
//!
//! Первая страница распознается моделью с `Priority::Low` (результат попадает в кэш страниц суммаризации).
//! Сравнение без ИИ: тексты нормализуются (нижний регистр, `ё` -> `е`, латинские двойники -> кириллица, только
//! буквы и цифры) и наименование ищется нечетко - расстояние Левенштейна до ближайшего фрагмента страницы.
//!
//! Сомнительный результат (`warning`) решает модель: ей показывается изображение первой страницы, наименование
//! из карточки и найденные отличия. Так отличаются ошибки распознавания от настоящих расхождений.

use chrono::NaiveDate;
use publication_core::PublicationDocumentCard;
use serde::Deserialize;
use shared::{CheckDetails, CheckKind, CheckStatus, TitleDifference, TitleModelVerdict};

use std::fmt::Write;
use tracing::warn;

use crate::{PageModel, PdfDocument, checks::Outcome, configuration::TitleConfiguration};

const MONTHS: [&str; 12] = ["января", "февраля", "марта", "апреля", "мая", "июня", "июля", "августа", "сентября", "октября", "ноября", "декабря"];

pub async fn run<T: PageModel>(model: &T, card: &PublicationDocumentCard, pdf: &PdfDocument, cfg: &TitleConfiguration, fresh: bool) -> Outcome
{
    // без наименования сравнивать нечего, страница не распознается
    let Some(title) = title(&card.complex_name)
    else
    {
        return Outcome::new(CheckKind::Title, CheckStatus::Skipped, Some("У документа нет наименования".to_owned()), None);
    };
    let raw_page = match model.page_text(card, pdf, 1, fresh).await
    {
        Ok(text) => text,
        Err(e) => return Outcome::new(CheckKind::Title, CheckStatus::Error, Some(format!("Не удалось распознать первую страницу: {:#}", e)), None),
    };
    let expected = Normalized::new(title);
    let mut page = Normalized::new(&raw_page);
    let [fail_below, pass_from] = cfg.warning_similarity;
    let mut found = find(&expected.chars, &page.chars, fail_below);
    // наименование не найдено в тексте из кэша - распознается заново: в кэше бывает текст, распознанный
    // суммаризацией сразу после публикации (на портале потом заменили файл) или испорченный ответ модели.
    // Повторная проверка вручную (без кэша) таких находила на 100%
    let mut raw_page = raw_page;
    if found.similarity < fail_below && !fresh
    {
        match model.page_text(card, pdf, 1, true).await
        {
            Ok(text) =>
            {
                let again = Normalized::new(&text);
                let retry = find(&expected.chars, &again.chars, fail_below);
                warn!("Документ {}: наименование в кэшированном тексте первой страницы совпадает на {:.1}%, после повторного \
                    распознавания на {:.1}%. Текст из кэша ({} символов): {:?}", card.eo_number, found.similarity * 100.0,
                    retry.similarity * 100.0, raw_page.chars().count(), raw_page.chars().take(300).collect::<String>());
                (raw_page, page, found) = (text, again, retry);
            }
            Err(e) => warn!("Документ {}: не удалось повторно распознать первую страницу: {:#}", card.eo_number, e),
        }
    }
    // отличия ищутся только у похожих наименований, у чужого документа отличается все
    let differences = if found.similarity < 1.0 && found.similarity >= fail_below
    {
        differences(&expected.chars, &page.chars[found.start..found.end])
            .into_iter()
            .map(|d| TitleDifference
            {
                card: expected.fragment(title, d.pattern),
                page: page.fragment(&raw_page, (d.text.0 + found.start, d.text.1 + found.start)),
            })
            .collect()
    }
    else
    {
        Vec::new()
    };
    let similarity = found.similarity;
    let details = |differences, model| Some(CheckDetails::Title { title_similarity: similarity, differences, model, model_error: None });
    if similarity >= pass_from
    {
        return Outcome::new(CheckKind::Title, CheckStatus::Passed, None, details(differences, None));
    }
    // вниз до десятых: одна опечатка в длинном наименовании не должна выглядеть как 100%
    let mut message = format!("Наименование совпадает с первой страницей на {}%", (similarity * 1000.0).floor() / 10.0);
    write_differences(&mut message, &differences);
    if similarity < fail_below || !cfg.model_second_opinion
    {
        let status = if similarity < fail_below { CheckStatus::Failed } else { CheckStatus::Warning };
        return Outcome::new(CheckKind::Title, status, Some(message), details(differences, None));
    }
    match model_verdict(model, card, title, &differences).await
    {
        Ok(verdict) if verdict.matches =>
        {
            message.push_str(". Модель по изображению страницы: совпадает, отличия - ошибки распознавания");
            Outcome::new(CheckKind::Title, CheckStatus::Passed, Some(message), details(differences, Some(verdict)))
        }
        Ok(verdict) =>
        {
            let mut message = String::from("Модель по изображению страницы: наименование не совпадает с карточкой");
            write_differences(&mut message, if verdict.differences.is_empty() { &differences } else { &verdict.differences });
            Outcome::new(CheckKind::Title, CheckStatus::Failed, Some(message), details(differences, Some(verdict)))
        }
        Err(e) =>
        {
            let error = format!("{:#}", e);
            warn!("Документ {}: мнение модели по наименованию не получено: {}", card.eo_number, error);
            let _ = write!(message, ". Мнение модели не получено: {}", error);
            Outcome::new(CheckKind::Title, CheckStatus::Warning, Some(message),
                Some(CheckDetails::Title { title_similarity: similarity, differences, model: None, model_error: Some(error) }))
        }
    }
}

fn write_differences(message: &mut String, differences: &[TitleDifference])
{
    for d in differences.iter().take(MESSAGE_DIFFERENCES)
    {
        let _ = write!(message, "; в карточке «{}», на странице «{}»", d.card, d.page);
    }
    if differences.len() > MESSAGE_DIFFERENCES
    {
        let _ = write!(message, "; еще отличий: {}", differences.len() - MESSAGE_DIFFERENCES);
    }
}

/// Второе мнение модели: наименование из карточки против изображения первой страницы
async fn model_verdict<T: PageModel>(model: &T, card: &PublicationDocumentCard, title: &str, differences: &[TitleDifference]) -> anyhow::Result<TitleModelVerdict>
{
    let answer = model.ask_page(card, 1, &verdict_prompt(title, differences)).await?;
    parse_verdict(&answer, title)
}

fn verdict_prompt(title: &str, differences: &[TitleDifference]) -> String
{
    let mut prompt = format!("На изображении первая страница правового акта. Наименование документа в карточке:\n«{}»\n\n\
        Автоматическое сравнение с распознанным текстом этой страницы нашло отличия (отличие в квадратных скобках, \
        пустые скобки - символов нет):\n", title);
    for d in differences
    {
        let _ = writeln!(prompt, "- в карточке «{}», в распознанном тексте «{}»", d.card, d.page);
    }
    // модель путала распознанный текст с карточкой (0300202611240013: «в карточке Бурятии» - так было
    // в распознанном тексте), поэтому роли полей и источник сравнения описаны явно
    prompt.push_str("\nРаспознавание могло ошибиться, распознанный текст не источник истины. Найди наименование документа \
        на изображении, прочитай его внимательно и сравни с наименованием из карточки буква в букву. Регистр, пробелы, \
        переносы строк, кавычки и разрядка не важны.\n\
        Ответь только JSON без пояснений. Если наименования совпадают: {\"match\": true}\n\
        Если не совпадают: {\"match\": false, \"differences\": [{\"card\": \"слово из карточки\", \"page\": \"как это слово написано на изображении\"}]}\n\
        card - слово точно как в наименовании из карточки выше, page - как оно напечатано на изображении (не из распознанного \
        текста). Без квадратных скобок. В differences только отличающиеся слова, не больше трех слов в фрагменте, \
        наименование целиком не переписывай.");
    prompt
}

/// Ответ модели: JSON, возможно в блоке кода или с текстом вокруг
/// `title` - наименование из карточки: отличия модели, которых в нем нет, - выдумка или перепутанные поля
fn parse_verdict(answer: &str, title: &str) -> anyhow::Result<TitleModelVerdict>
{
    #[derive(Deserialize)]
    struct Answer
    {
        #[serde(rename = "match")]
        matches: bool,
        #[serde(default)]
        differences: Vec<TitleDifference>,
    }
    let json = answer.find('{').zip(answer.rfind('}')).filter(|(start, end)| start < end).map(|(start, end)| &answer[start..=end]);
    let Some(json) = json
    else
    {
        anyhow::bail!("в ответе нет JSON: {}", answer.chars().take(200).collect::<String>());
    };
    let answer: Answer = serde_json::from_str(json).map_err(|e| anyhow::anyhow!("некорректный JSON ({}): {}", e, json.chars().take(200).collect::<String>()))?;
    // "не совпадает", а приведенные отличия одинаковы - ответ противоречивый, это не мнение
    if !answer.matches && !answer.differences.is_empty()
        && answer.differences.iter().all(|d| Normalized::new(&d.card).chars == Normalized::new(&d.page).chars)
    {
        anyhow::bail!("модель ответила «не совпадает», но приведенные ею фрагменты одинаковы");
    }
    // «в карточке» должно быть взято из карточки. Модель путала поля и приписывала карточке распознанный текст:
    // «не совпадает» с такими отличиями - противоречие, решает оператор (остается warning)
    let card_text = Normalized::new(title).chars;
    let in_card = |fragment: &str|
    {
        let fragment = Normalized::new(fragment).chars;
        fragment.is_empty() || card_text.windows(fragment.len()).any(|w| w == fragment)
    };
    if !answer.matches && !answer.differences.is_empty() && !answer.differences.iter().any(|d| in_card(&d.card))
    {
        anyhow::bail!("модель ответила «не совпадает», но приведенных ею фрагментов «в карточке» в карточке нет: {}",
            answer.differences.iter().map(|d| format!("«{}»", d.card)).collect::<Vec<_>>().join(", "));
    }
    // модель часто переписывает наименование целиком: остаются только отличающиеся слова с контекстом
    let differences = answer.differences.iter()
        .filter(|d| in_card(&d.card))
        .filter_map(|d| shorten(&d.card, &d.page))
        .take(MODEL_DIFFERENCES)
        .collect();
    Ok(TitleModelVerdict { matches: answer.matches, differences })
}

/// сколько отличий модели сохранять
const MODEL_DIFFERENCES: usize = 3;
/// сколько совпадающих слов оставлять вокруг отличия в ответе модели
const MODEL_CONTEXT_WORDS: usize = 2;

/// Отличие из ответа модели без совпадающих слов в начале и в конце (кроме [`MODEL_CONTEXT_WORDS`] контекста),
/// обрезанные места - `…`. Фрагменты без отличий (с точностью до регистра и знаков) - `None`
fn shorten(card: &str, page: &str) -> Option<TitleDifference>
{
    fn words(text: &str) -> Vec<(&str, Vec<char>)>
    {
        text.split_whitespace().map(|w| (w, Normalized::new(w).chars)).collect()
    }
    let (card_words, page_words) = (words(card), words(page));
    let same = |a: &(&str, Vec<char>), b: &(&str, Vec<char>)| a.1 == b.1;
    let max = card_words.len().min(page_words.len());
    let prefix = card_words.iter().zip(&page_words).take_while(|(a, b)| same(a, b)).count();
    let suffix = card_words.iter().rev().zip(page_words.iter().rev()).take(max - prefix).take_while(|(a, b)| same(a, b)).count();
    if prefix == max && card_words.len() == page_words.len()
    {
        return None;
    }
    let start = prefix.saturating_sub(MODEL_CONTEXT_WORDS);
    let cut = |words: &[(&str, Vec<char>)]|
    {
        let end = (words.len() - suffix + MODEL_CONTEXT_WORDS).min(words.len());
        let mut fragment = String::new();
        if start > 0 { fragment.push_str("… "); }
        for (i, (word, _)) in words[start..end].iter().enumerate()
        {
            if i > 0 { fragment.push(' '); }
            fragment.push_str(word);
        }
        if end < words.len() { fragment.push_str(" …"); }
        fragment
    };
    Some(TitleDifference { card: cut(&card_words), page: cut(&page_words) })
}

/// сколько отличий показывать в сообщении, остальные - только в `details`
const MESSAGE_DIFFERENCES: usize = 3;
/// сколько символов (без пробелов и знаков) показывать вокруг отличия
const DIFF_CONTEXT: usize = 10;
/// отличия, между которыми совпадает меньше символов, объединяются в одно
const DIFF_MERGE_GAP: usize = 4;

/// Наименование из `complex_name` (форматы на портале разные):
/// - `<вид> от ДД.ММ.ГГГГ № <номер>` + наименование в кавычках второй строкой (не у всех);
/// - международные договоры: `<наименование> от Д месяца ГГГГ года` + статус в скобках второй строкой
fn title(complex_name: &str) -> Option<&str>
{
    let mut lines = complex_name.lines().map(str::trim).filter(|l| !l.is_empty());
    let first = lines.next()?;
    // вторая строка в скобках - статус ("вступило в силу ..."), а не наименование
    let second = lines.next()
        .filter(|l| !l.starts_with('('))
        .map(|t| t.trim_matches(|c| c == '"' || c == '«' || c == '»' || c == ' '))
        .filter(|t| !t.is_empty());
    if second.is_some()
    {
        return second;
    }
    // договор: наименование в первой строке перед датой, номера нет
    let (head, tail) = first.rsplit_once(" от ")?;
    (!tail.contains('№') && parse_words_date(tail).is_some()).then_some(head)
}

/// `4 марта 2025 года`
fn parse_words_date(text: &str) -> Option<NaiveDate>
{
    let mut parts = text.split_whitespace();
    let day: u32 = parts.next()?.parse().ok()?;
    let month = parts.next()?.to_lowercase();
    let month = MONTHS.iter().position(|m| *m == month)? as u32 + 1;
    let year: i32 = parts.next()?.parse().ok()?;
    NaiveDate::from_ymd_opt(year, month, day)
}

#[inline]
fn normalize_char(c: char) -> Option<char>
{
    let c = match c
    {
        'ё' => 'е',
        'a' => 'а', 'e' => 'е', 'o' => 'о', 'p' => 'р', 'c' => 'с', 'x' => 'х', 'y' => 'у', 'k' => 'к', 'm' => 'м',
        c => c,
    };
    c.is_alphanumeric().then_some(c)
}

/// Текст для сравнения: нижний регистр, `ё` -> `е`, латинские буквы-двойники -> кириллица, только буквы и цифры.
/// Пробелы и переносы убираются: `П О С Т А Н О В Л Е Н И Е` и `измене-\nний` сравниваются как слитные слова.
/// Для каждого символа хранится его байтовое смещение в исходном тексте - отличия показываются в исходном виде
struct Normalized
{
    chars: Vec<char>,
    offsets: Vec<usize>,
}

impl Normalized
{
    fn new(text: &str) -> Self
    {
        let mut chars = Vec::with_capacity(text.len() / 2);
        let mut offsets = Vec::with_capacity(text.len() / 2);
        for (offset, c) in text.char_indices()
        {
            for c in c.to_lowercase().filter_map(normalize_char)
            {
                chars.push(c);
                offsets.push(offset);
            }
        }
        Self { chars, offsets }
    }

    /// Фрагмент исходного текста вокруг отличия `range` (в символах `chars`), отличие в квадратных скобках,
    /// пробелы и переносы схлопнуты: `внесении измене[н]ий в`. Пустое отличие (символов нет) - `[]`
    fn fragment(&self, raw: &str, range: (usize, usize)) -> String
    {
        let byte = |i: usize| if i < self.offsets.len() { self.offsets[i] } else { raw.len() };
        // конец символа i в исходном тексте
        let byte_end = |i: usize| raw[self.offsets[i]..].chars().next().map_or(raw.len(), |c| self.offsets[i] + c.len_utf8());
        let context_start = byte(range.0.saturating_sub(DIFF_CONTEXT));
        let context_end = match (range.1 + DIFF_CONTEXT).min(self.chars.len())
        {
            0 => 0,
            end => byte_end(end - 1),
        };
        // контекст расширяется до границ слов
        let context_start = raw[..context_start].rfind(char::is_whitespace)
            .map_or(0, |i| i + raw[i..].chars().next().map_or(1, char::len_utf8));
        let context_end = raw[context_end..].find(char::is_whitespace).map_or(raw.len(), |i| context_end + i);
        let (diff_start, diff_end) = if range.0 < range.1 { (byte(range.0), byte_end(range.1 - 1)) } else { (byte(range.0), byte(range.0)) };
        let mut out = String::with_capacity(context_end.saturating_sub(context_start) + 2);
        push_collapsed(&mut out, &raw[context_start..diff_start]);
        out.push('[');
        push_collapsed(&mut out, &raw[diff_start..diff_end]);
        out.push(']');
        push_collapsed(&mut out, &raw[diff_end..context_end.max(diff_end)]);
        out.trim().to_owned()
    }
}

/// Добавляет текст, пробелы и переносы схлопываются в один пробел, markdown-разметка распознавания убирается
fn push_collapsed(out: &mut String, text: &str)
{
    for c in text.chars()
    {
        match c
        {
            '*' | '#' | '`' | '_' => (),
            c if c.is_whitespace() => if !out.ends_with(' ') && !out.ends_with('[') && !out.is_empty() { out.push(' ') },
            c => out.push(c),
        }
    }
}

/// Лучшее совпадение наименования с фрагментом страницы
#[derive(Debug, Clone, Copy)]
struct Found
{
    /// 1 - (расстояние Левенштейна / длина наименования)
    similarity: f32,
    /// фрагмент страницы `start..end` в символах
    start: usize,
    end: usize,
}

/// Поиск `pattern` в `text` с ошибками (алгоритм Селлерса), O(|pattern| * |text|), одна строка таблицы.
/// Берется первое совпадение с похожестью не ниже `acceptable` - наименование, а не его повтор в тексте ниже
/// (в первом пункте наименование часто повторяется дословно), если такого нет - лучшее
fn find(pattern: &[char], text: &[char], acceptable: f32) -> Found
{
    let allowed = ((1.0 - acceptable) * pattern.len() as f32) as usize;
    if pattern.is_empty()
    {
        return Found { similarity: 1.0, start: 0, end: 0 };
    }
    // col[i] - (расстояние, начало фрагмента) для pattern[..i] и лучшего фрагмента, заканчивающегося на текущем символе
    let mut col: Vec<(usize, usize)> = (0..=pattern.len()).map(|i| (i, 0)).collect();
    let mut best = (pattern.len(), 0, 0);
    // первое приемлемое совпадение (расстояние, начало, конец) и позиция, где оно найдено
    let mut first: Option<((usize, usize, usize), usize)> = None;
    for (j, &t) in text.iter().enumerate()
    {
        // фрагмент может начинаться в любом месте текста
        let mut diag = (0, j);
        col[0] = (0, j + 1);
        for i in 1..=pattern.len()
        {
            let up = col[i];
            let replace = (diag.0 + usize::from(pattern[i - 1] != t), diag.1);
            let insert = (col[i - 1].0 + 1, col[i - 1].1);
            let delete = (up.0 + 1, up.1);
            col[i] = if replace.0 <= insert.0 && replace.0 <= delete.0 { replace } else if delete.0 <= insert.0 { delete } else { insert };
            diag = up;
        }
        let (distance, start) = col[pattern.len()];
        if distance < best.0
        {
            best = (distance, start, j + 1);
        }
        // первое приемлемое уточняется, пока не ушли от него дальше длины наименования
        match first
        {
            None if distance <= allowed => first = Some(((distance, start, j + 1), j)),
            Some(((d, _, _), at)) if distance < d && j < at + pattern.len() => first = Some(((distance, start, j + 1), at)),
            _ => (),
        }
    }
    let (distance, start, end) = first.map_or(best, |f| f.0);
    Found { similarity: 1.0 - distance as f32 / pattern.len() as f32, start, end }
}

/// Отличие: диапазоны символов в наименовании и во фрагменте страницы (пустой - символы отсутствуют)
#[derive(Debug, PartialEq)]
struct Difference
{
    pattern: (usize, usize),
    text: (usize, usize),
}

/// Отличия `pattern` от `text` по выравниванию Левенштейна, близкие отличия объединяются
fn differences(pattern: &[char], text: &[char]) -> Vec<Difference>
{
    let (n, m) = (pattern.len(), text.len());
    let width = m + 1;
    let mut d = vec![0u32; (n + 1) * width];
    for i in 0..=n { d[i * width] = i as u32; }
    for j in 0..=m { d[j] = j as u32; }
    for i in 1..=n
    {
        for j in 1..=m
        {
            let replace = d[(i - 1) * width + j - 1] + u32::from(pattern[i - 1] != text[j - 1]);
            d[i * width + j] = replace.min(d[(i - 1) * width + j] + 1).min(d[i * width + j - 1] + 1);
        }
    }
    // обратный проход: true - символы совпали
    let mut ops = Vec::with_capacity(n.max(m));
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0
    {
        let here = d[i * width + j];
        if i > 0 && j > 0 && here == d[(i - 1) * width + j - 1] + u32::from(pattern[i - 1] != text[j - 1])
        {
            ops.push((pattern[i - 1] == text[j - 1], 1, 1));
            i -= 1;
            j -= 1;
        }
        else if i > 0 && here == d[(i - 1) * width + j] + 1
        {
            ops.push((false, 1, 0));
            i -= 1;
        }
        else
        {
            ops.push((false, 0, 1));
            j -= 1;
        }
    }
    let mut result: Vec<Difference> = Vec::new();
    let (mut pi, mut ti) = (0, 0);
    for (same, dp, dt) in ops.into_iter().rev()
    {
        if !same
        {
            match result.last_mut()
            {
                Some(last) if pi - last.pattern.1 < DIFF_MERGE_GAP && ti - last.text.1 < DIFF_MERGE_GAP =>
                {
                    last.pattern.1 = pi + dp;
                    last.text.1 = ti + dt;
                }
                _ => result.push(Difference { pattern: (pi, pi + dp), text: (ti, ti + dt) }),
            }
        }
        pi += dp;
        ti += dt;
    }
    result
}

#[cfg(test)]
mod tests
{
    use super::*;

    /// PDF документа для `run`: моки текст страниц из него не берут
    fn pdf() -> PdfDocument
    {
        static PDF: std::sync::OnceLock<PdfDocument> = std::sync::OnceLock::new();
        PDF.get_or_init(|| PdfDocument::open(bytes::Bytes::from_static(include_bytes!("../../../ocr-core/tests/fixtures/ccitt_page.pdf"))).unwrap()).clone()
    }

    const DECREE: &str = "Постановление Правительства Российской Федерации от 25.11.2026 № 1576\n \"О внесении изменений в некоторые акты Правительства Российской Федерации\"";
    const ORDER: &str = "Распоряжение Правительства Российской Федерации от 05.11.2026 № 3507-р";
    const TREATY: &str = "Соглашение между Правительством Российской Федерации и Правительством Объединенной Республики Танзании о воздушном сообщении от 19 июня 2024 года\n(вступило в силу 12 мая 2026 года)";

    /// первая страница постановления, как ее распознает модель (markdown, разрядка, перенос)
    const DECREE_PAGE: &str = "# ПРАВИТЕЛЬСТВО РОССИЙСКОЙ ФЕДЕРАЦИИ\n\n**П О С Т А Н О В Л Е Н И Е**\n\nот 25 ноября 2026 г. № 1576\n\nМОСКВА\n\n**О внесении изменений в некоторые акты Пра-\nвительства Российской Федерации**\n\nПравительство Российской Федерации постановляет:";

    /// текст страницы и ответ модели по изображению (`None` - модель не отвечает)
    struct Page(&'static str, Option<&'static str>);
    impl crate::PageModel for Page
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            Ok(self.0.to_owned())
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str) -> anyhow::Result<String>
        {
            self.1.map(str::to_owned).ok_or_else(|| anyhow::anyhow!("модель недоступна"))
        }
    }

    /// источник, который нельзя вызывать
    struct NoPages;
    impl crate::PageModel for NoPages
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
        {
            panic!("страница не должна распознаваться")
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str) -> anyhow::Result<String>
        {
            panic!("модель не должна вызываться")
        }
    }

    fn card(complex_name: &str) -> PublicationDocumentCard
    {
        // from_str: даты в карточке десериализуются из заимствованной строки
        let mut card: PublicationDocumentCard = serde_json::from_str(&serde_json::json!({
            "eoNumber": "1", "hasSvg": false, "zipFileLength": null, "publishDateShort": "2026-01-01T00:00:00", "complexName": "",
            "pagesCount": 3, "pdfFileLength": 0, "jdRegNumber": null, "jdRegDate": "", "title": "", "viewDate": "2026-01-01T00:00:00",
            "id": "", "number": "", "documentTypeId": "", "signatoryAuthorityId": "", "documentDate": "2026-01-01T00:00:00"
        }).to_string()).unwrap_or_else(|e| panic!("карточка документа изменилась, поправьте тест: {e}"));
        card.complex_name = complex_name.to_owned();
        card
    }

    #[test]
    fn extracts_title()
    {
        assert_eq!(title(DECREE), Some("О внесении изменений в некоторые акты Правительства Российской Федерации"));
        assert_eq!(title(ORDER), None);
        assert!(title(TREATY).unwrap().ends_with("о воздушном сообщении"));
        // приказ министерства: третья строка - регистрация в Минюсте
        assert_eq!(title("Приказ Минтранса России от 05.11.2026 № 458\n \"Об утверждении Порядка\"\n(Зарегистрирован 23.11.2026 № 89235)"), Some("Об утверждении Порядка"));
        assert_eq!(title(""), None);
    }

    /// в кэше испорченный текст, распознанная заново страница правильная
    struct Stale;
    impl crate::PageModel for Stale
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, fresh: bool) -> anyhow::Result<String>
        {
            Ok(if fresh { DECREE_PAGE } else { "| | | |\n| | | |\n| | | |" }.to_owned())
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str) -> anyhow::Result<String>
        {
            panic!("модель не должна вызываться")
        }
    }

    #[tokio::test]
    async fn stale_cached_page_is_recognized_again()
    {
        let cfg = TitleConfiguration::default();
        let outcome = run(&Stale, &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Passed, "{:?}", outcome.message);
        // наименование действительно не на странице: распознается заново и все равно failed
        let wrong = "Постановление Правительства Российской Федерации от 25.11.2026 № 1576\n \"Об утверждении правил ловли рыбы\"";
        assert_eq!(run(&Page(DECREE_PAGE, None), &card(wrong), &pdf(), &cfg, false).await.status, CheckStatus::Failed);
    }

    #[tokio::test]
    async fn statuses()
    {
        let cfg = TitleConfiguration::default();
        let outcome = run(&Page(DECREE_PAGE, None), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!((outcome.status, outcome.details), (CheckStatus::Passed, Some(CheckDetails::Title { title_similarity: 1.0, differences: vec![], model: None, model_error: None })));

        let wrong = "Постановление от 25.11.2026 № 1576\n\"Об утверждении Правил предоставления субсидий из федерального бюджета\"";
        assert_eq!(run(&Page(DECREE_PAGE, None), &card(wrong), &pdf(), &cfg, false).await.status, CheckStatus::Failed);

        // без наименования страница не распознается
        assert_eq!(run(&NoPages, &card(ORDER), &pdf(), &cfg, false).await.status, CheckStatus::Skipped);
    }

    fn normalize(text: &str) -> Vec<char>
    {
        Normalized::new(text).chars
    }

    fn similarity(pattern: &[char], text: &[char]) -> f32
    {
        find(pattern, text, 0.75).similarity
    }

    #[test]
    fn shows_differences()
    {
        let title = "О внесении изменений в некоторые акты Правительства Российской Федерации";
        let raw = "ПОСТАНОВЛЕНИЕ\n\n**О внесении изменеиий в некоторые\nакты Правительства Россиской Федерации**\n\nТекст";
        let (expected, page) = (Normalized::new(title), Normalized::new(raw));
        let found = find(&expected.chars, &page.chars, 0.75);
        let diffs = differences(&expected.chars, &page.chars[found.start..found.end]);
        let shown: Vec<_> = diffs.iter()
            .map(|d| (expected.fragment(title, d.pattern), page.fragment(raw, (d.text.0 + found.start, d.text.1 + found.start))))
            .collect();
        assert_eq!(shown, [
            ("внесении измене[н]ий в некоторые".to_owned(), "внесении измене[и]ий в некоторые".to_owned()),
            ("Правительства Росси[й]ской Федерации".to_owned(), "Правительства Росси[]ской Федерации".to_owned()),
        ]);
    }

    #[test]
    fn title_repeated_in_text_uses_first_occurrence()
    {
        // наименование распознано с повтором, а ниже повторяется в тексте дословно
        let title = normalize("О внесении изменения в Положение, утвержденное Указом от 12 июля 2000 г. № 1292");
        let page = normalize("УКАЗ\nО внесении изменения в Положение, утвержденное утвержденное Указом от 12 июля 2000 г. № 1292\n1. Внести в Положение, утвержденное Указом от 12 июля 2000 г. № 1292, изменение");
        let found = find(&title, &page, 0.75);
        assert_eq!(page[found.start..found.start + 5].iter().collect::<String>(), "овнес");
        assert!(found.similarity < 1.0);
    }

    /// страница с ошибкой распознавания: похожесть в диапазоне warning
    const TYPO_PAGE: &str = "О внесении изменеиий в некоторые акты Правительства Российской Федерации";

    #[tokio::test]
    async fn model_decides_warning()
    {
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.99], ..TitleConfiguration::default() };
        // модель видит на изображении то же наименование - ошибка распознавания
        let outcome = run(&Page(TYPO_PAGE, Some("```json\n{\"match\": true}\n```")), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Passed, "{:?}", outcome.message);
        let Some(CheckDetails::Title { model: Some(verdict), differences, .. }) = &outcome.details else { panic!("{:?}", outcome.details) };
        assert!(verdict.matches && !differences.is_empty());

        // реальное расхождение
        let answer = r#"{"match": false, "differences": [{"card": "некоторые акты", "page": "отдельные акты"}]}"#;
        let outcome = run(&Page(TYPO_PAGE, Some(answer)), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Failed);
        assert!(outcome.message.as_deref().unwrap().contains("в карточке «некоторые акты», на странице «отдельные акты»"), "{:?}", outcome.message);

        // непонятный, противоречивый ответ (так отвечает слабая 2B) и недоступная модель - остается warning
        let contradictory = r#"{"match": false, "differences": [{"card": "некоторые акты", "page": "Некоторые [ак]ты"}]}"#;
        for page in [Page(TYPO_PAGE, Some("наименования совпадают")), Page(TYPO_PAGE, Some(contradictory)), Page(TYPO_PAGE, None)]
        {
            let outcome = run(&page, &card(DECREE), &pdf(), &cfg, false).await;
            assert_eq!(outcome.status, CheckStatus::Warning);
            assert!(outcome.message.as_deref().unwrap().contains("Мнение модели не получено"), "{:?}", outcome.message);
            // причина отдельным полем: в клиенте сообщение со списком отличий не показывается
            let Some(CheckDetails::Title { model: None, model_error: Some(error), .. }) = &outcome.details else { panic!("{:?}", outcome.details) };
            assert!(!error.is_empty());
        }

        // второе мнение выключено - модель не вызывается
        let cfg = TitleConfiguration { model_second_opinion: false, ..cfg };
        assert_eq!(run(&Page(TYPO_PAGE, Some("{\"match\": true}")), &card(DECREE), &pdf(), &cfg, false).await.status, CheckStatus::Warning);
    }

    #[test]
    fn model_differences_are_shortened()
    {
        let d = shorten("О внесении изменений в Федеральный закон об образовании", "О внесении изменении в Федеральный закон об образовании").unwrap();
        assert_eq!(d.card, "О внесении изменений в Федеральный …");
        assert_eq!(d.page, "О внесении изменении в Федеральный …");
        let d = shorten("Об утверждении порядка ведения реестра лицензий", "Об утверждении правил ведения реестра лицензий").unwrap();
        assert_eq!((d.card.as_str(), d.page.as_str()), ("Об утверждении порядка ведения реестра …", "Об утверждении правил ведения реестра …"));
        assert!(shorten("О ВНЕСЕНИИ изменений", "о внесении, изменений").is_none());
        let verdict = parse_verdict(r#"{"match": false, "differences": [
            {"card": "О порядке выдачи разрешений на строительство объектов", "page": "О порядке выдачи разрешений на снос объектов"},
            {"card": "одинаково", "page": "Одинаково"}]}"#, "О порядке выдачи разрешений на строительство объектов одинаково").unwrap();
        assert_eq!(verdict.differences.len(), 1);
        assert_eq!(verdict.differences[0].card, "… разрешений на строительство объектов");
    }

    /// 0300202611240013: на странице «Республики Бурятия», распознано «Бурятии», модель приписала распознанное карточке
    #[test]
    fn model_differences_not_from_card_are_contradiction()
    {
        let title = "О внесении изменений в постановление Правительства Республики Бурятия от 01.12.2025 № 705";
        let swapped = r#"{"match": false, "differences": [{"card": "Буряти[]и", "page": "Бурятия"}]}"#;
        let e = parse_verdict(swapped, title).unwrap_err();
        assert!(e.to_string().contains("в карточке нет"), "{e}");
        // настоящая опечатка: фрагмент карточки есть в карточке
        let verdict = parse_verdict(r#"{"match": false, "differences": [{"card": "Бурятия", "page": "Бурятии"}]}"#, title).unwrap();
        assert_eq!((verdict.matches, verdict.differences.len()), (false, 1));
        // выдуманное отличие рядом с настоящим отбрасывается
        let verdict = parse_verdict(r#"{"match": false, "differences": [{"card": "Бурятия", "page": "Бурятии"}, {"card": "Калмыкия", "page": "Калмыкии"}]}"#, title).unwrap();
        assert_eq!(verdict.differences.len(), 1);
        assert!(parse_verdict(r#"{"match": true}"#, title).unwrap().matches);
    }

    #[test]
    fn prompt_contains_title_and_differences()
    {
        let prompt = verdict_prompt("О внесении изменений", &[TitleDifference { card: "измене[н]ий".to_owned(), page: "измене[и]ий".to_owned() }]);
        assert!(prompt.contains("«О внесении изменений»"));
        assert!(prompt.contains("в карточке «измене[н]ий», в распознанном тексте «измене[и]ий»"));
        assert!(prompt.contains(r#"{"match": true}"#));
    }

    #[tokio::test]
    async fn warning_message_contains_differences()
    {
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.99], ..TitleConfiguration::default() };
        let page = "О внесении изменеиий в некоторые акты Правительства Российской Федерации";
        let outcome = run(&Page(page, None), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Warning);
        assert!(outcome.message.as_deref().unwrap().contains("в карточке «внесении измене[н]ий в некоторые», на странице «внесении измене[и]ий в некоторые»"), "{:?}", outcome.message);
        let Some(CheckDetails::Title { differences, .. }) = outcome.details else { panic!() };
        assert_eq!(differences.len(), 1);
    }

    #[test]
    fn similarity_tolerates_ocr_errors()
    {
        let title = normalize("О внесении изменений в некоторые акты Правительства Российской Федерации");
        // ошибки распознавания и латинские буквы
        let page = normalize("постановляет: О внeсении измeнений в нeкоторые aкты Правитeльства Российскои Фeдерации. Далее текст");
        let s = similarity(&title, &page);
        assert!(s > 0.95, "{s}");
        let wrong = normalize("Об утверждении Правил предоставления субсидий из федерального бюджета");
        assert!(similarity(&title, &wrong) < 0.6);
    }

    #[test]
    fn normalizes()
    {
        assert_eq!(normalize("П О С Т А Н О В Л Е Н И Е").iter().collect::<String>(), "постановление");
        assert_eq!(normalize("«Ёлка» из-\nменений № 339-ФЗ").iter().collect::<String>(), "елкаизменений339фз");
    }

    /// Проверка на страницах из кэша распознавания (таблица `pages` базы сервиса): CHECK_DB=law_summaries.sq3,
    /// CHECK_SHIFT=1 - каждому документу дается complex_name соседнего, все проверки должны не пройти,
    /// CHECK_PASS_SIMILARITY - верхняя граница warning_similarity (порог прохождения)
    #[tokio::test]
    #[ignore = "нужна база с распознанными страницами, запуск: CHECK_DB=... cargo test -p checker-core cached_pages -- --ignored --nocapture"]
    async fn cached_pages()
    {
        use sqlx::Row;
        use std::collections::HashMap;

        struct Cached(HashMap<String, String>);
        impl crate::PageModel for Cached
        {
            async fn page_text(&self, card: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
            {
                self.0.get(&card.eo_number).cloned().ok_or_else(|| anyhow::anyhow!("первая страница не распознана"))
            }
            async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str) -> anyhow::Result<String>
            {
                anyhow::bail!("без модели: остается warning")
            }
        }

        let pool = sqlx::SqlitePool::connect(&format!("sqlite://{}?mode=ro", std::env::var("CHECK_DB").unwrap())).await.unwrap();
        let docs = sqlx::query("SELECT d.eo_number, d.complex_name, p.text FROM documents d JOIN pages p ON p.eo_number = d.eo_number AND p.page = 1 ORDER BY d.eo_number")
            .fetch_all(&pool).await.unwrap();
        let texts = Cached(docs.iter().map(|r| (r.get(0), r.get(2))).collect());
        // CHECK_PASS_SIMILARITY=0.99 - посмотреть отличия у документов с ошибками распознавания
        let mut cfg = TitleConfiguration::default();
        if let Some(pass) = std::env::var("CHECK_PASS_SIMILARITY").ok().and_then(|s| s.parse().ok())
        {
            cfg.warning_similarity[1] = pass;
        }
        let shift: usize = std::env::var("CHECK_SHIFT").ok().and_then(|s| s.parse().ok()).unwrap_or(0);
        let names: Vec<String> = docs.iter().map(|r| r.get(1)).collect();
        for (i, row) in docs.iter().enumerate()
        {
            let mut card = card(&names[(i + shift) % names.len()]);
            card.eo_number = row.get(0);
            let outcome = run(&texts, &card, &pdf(), &cfg, false).await;
            println!("{} {:?} {:?} {:?}\n  {}", card.eo_number, outcome.status, outcome.message, outcome.details, card.complex_name.lines().next().unwrap_or(""));
        }
    }
}
