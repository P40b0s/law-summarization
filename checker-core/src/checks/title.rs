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
use tracing::{info, warn};

use crate::{PageLayout, PageModel, PdfDocument, checks::{Outcome, spelling}, configuration::TitleConfiguration};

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
    let expected = Normalized::card(title);
    let zone = TitleZone::new(cfg);
    let mut page = Normalized::new(&raw_page);
    let [fail_below, pass_from] = cfg.warning_similarity;
    let mut found = locate(&expected, &page, &raw_page, &zone, fail_below);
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
                let retry = locate(&expected, &again, &text, &zone, fail_below);
                warn!("Документ {}: наименование в кэшированном тексте первой страницы совпадает на {:.1}%, после повторного \
                    распознавания на {:.1}%. Текст из кэша ({} символов): {:?}", card.eo_number, found.similarity * 100.0,
                    retry.similarity * 100.0, raw_page.chars().count(), raw_page.chars().take(300).collect::<String>());
                (raw_page, page, found) = (text, again, retry);
            }
            Err(e) => warn!("Документ {}: не удалось повторно распознать первую страницу: {:#}", card.eo_number, e),
        }
    }
    // результат смотрит оператор: рамки символов для подсветки отличий, и заодно - текст по колонкам
    let mut rects = if found.similarity < pass_from
    {
        match page_layout(model, card, pdf, cfg).await
        {
            Some(layout) => match by_columns(&layout, &expected, &zone, fail_below).filter(|(_, _, f)| f.similarity > found.similarity)
            {
                // штамп рядом с наименованием: текст по колонкам, наименование без вклеенного штампа
                Some((ordered, normalized, better)) =>
                {
                    info!("Документ {}: наименование по колонкам совпадает на {:.1}% вместо {:.1}%", card.eo_number,
                        better.similarity * 100.0, found.similarity * 100.0);
                    raw_page = ordered.text.clone();
                    page = normalized;
                    found = better;
                    Some(PageRects { offsets: page.offsets.clone(), layout: ordered })
                }
                None =>
                {
                    let normalized = Normalized::new(&layout.text);
                    if normalized.chars == page.chars
                    {
                        Some(PageRects { layout, offsets: normalized.offsets })
                    }
                    else
                    {
                        // текст из кэша распознан не этой раскладкой: моделью (до перехода на Tesseract или
                        // подстраховка страницы) - рамки к нему не подходят. Сравнение - по свежему тексту
                        // Tesseract, если наименование в нем находится не хуже
                        let fresh = locate(&expected, &normalized, &layout.text, &zone, fail_below);
                        if fresh.similarity >= found.similarity
                        {
                            info!("Документ {}: текст первой страницы из кэша не совпал с раскладкой Tesseract, наименование \
                                сравнивается по раскладке: {:.1}% вместо {:.1}%", card.eo_number, fresh.similarity * 100.0, found.similarity * 100.0);
                            raw_page = layout.text.clone();
                            found = fresh;
                            page = normalized;
                            Some(PageRects { layout, offsets: page.offsets.clone() })
                        }
                        else
                        {
                            warn!("Документ {}: в раскладке Tesseract наименование совпадает хуже, чем в тексте из кэша ({:.1}% против {:.1}%), \
                                отличия без рамок", card.eo_number, fresh.similarity * 100.0, found.similarity * 100.0);
                            None
                        }
                    }
                }
            },
            None => None,
        }
    }
    else
    {
        None
    };
    // вырезка наименования, найденная детектором: штамп и соседние колонки в нее не попадают
    if found.similarity < pass_from
    {
        if let Some((layout, normalized, better)) = title_crop(model, card, pdf, cfg, &expected, fail_below).await.filter(|(_, _, f)| f.similarity > found.similarity)
        {
            info!("Документ {}: наименование по вырезке совпадает на {:.1}% вместо {:.1}%", card.eo_number,
                better.similarity * 100.0, found.similarity * 100.0);
            raw_page = layout.text.clone();
            page = normalized;
            found = better;
            rects = Some(PageRects { offsets: page.offsets.clone(), layout });
        }
    }
    // с какой похожести - мнение модели: совпадение в зоне наименования ниже `fail_below` - тоже (Tesseract потерял
    // строку наименования, а повтор в тексте ниже уже не ищется); вне зоны - только похожие
    let model_from = if found.in_zone && cfg.model_second_opinion { cfg.model_from_similarity.min(fail_below) } else { fail_below };
    // отличия ищутся только у похожих наименований, у чужого документа отличается все
    let found_differences = if found.similarity < 1.0 && found.similarity >= model_from
    {
        // начала или хвоста наименования карточки на странице нет - совпадение без соседнего текста страницы
        let (from, to) = missing_edges(&expected.chars, &page.chars[found.start..found.end]);
        (found.start, found.end) = (found.start + from, found.start + to);
        differences(&expected.chars, &page.chars[found.start..found.end])
    }
    else
    {
        Vec::new()
    };
    // места отличий в наименовании карточки - по ним ищутся слова не из словаря
    let card_spans: Vec<(usize, usize)> = found_differences.iter().map(|d| expected.span(title, d.pattern)).collect();
    let differences = found_differences.into_iter()
        .map(|d|
        {
            let on_page = (d.text.0 + found.start, d.text.1 + found.start);
            TitleDifference
            {
                card: expected.fragment(title, d.pattern, (0, expected.chars.len())),
                page: page.fragment(&raw_page, on_page, (found.start, found.end)),
                card_span: card_span(&card.complex_name, title, expected.span(title, d.pattern)),
                page_rects: rects.as_ref().map(|r| r.rects(on_page)).unwrap_or_default(),
            }
        })
        .collect::<Vec<_>>();
    let similarity = found.similarity;
    let details = |differences, model| Some(CheckDetails::Title { title_similarity: similarity, differences, model, model_error: None });
    if similarity >= pass_from
    {
        return Outcome::new(CheckKind::Title, CheckStatus::Passed, None, details(differences, None));
    }
    // вниз до десятых: одна опечатка в длинном наименовании не должна выглядеть как 100%
    // слова карточки не из словаря: подсказка модели и оператору, статус по-прежнему решает модель
    spelling::load().await;
    let unknown = spelling::unknown_words(title, &card_spans);
    let mut message = format!("Наименование совпадает с первой страницей на {}%", (similarity * 1000.0).floor() / 10.0);
    write_differences(&mut message, &differences);
    write_unknown(&mut message, &unknown);
    if similarity < model_from || !cfg.model_second_opinion
    {
        let status = if similarity < fail_below { CheckStatus::Failed } else { CheckStatus::Warning };
        return Outcome::new(CheckKind::Title, status, Some(message), details(differences, None));
    }
    // блок наименования на странице - модели показывается он, крупно, а не вся страница
    let region = rects.as_ref().and_then(|r| r.region((found.start, found.end)).map(|rect| (rect, r.layout.rotation)));
    match model_verdict(model, card, pdf, region, title, &differences, &unknown).await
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
            write_unknown(&mut message, &unknown);
            Outcome::new(CheckKind::Title, CheckStatus::Failed, Some(message), details(differences, Some(verdict)))
        }
        Err(e) =>
        {
            let error = format!("{:#}", e);
            warn!("Документ {}: мнение модели по наименованию не получено: {}", card.eo_number, error);
            let _ = write!(message, ". Мнение модели не получено: {}", error);
            let status = if similarity < fail_below { CheckStatus::Failed } else { CheckStatus::Warning };
            Outcome::new(CheckKind::Title, status, Some(message),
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

fn write_unknown(message: &mut String, unknown: &[&str])
{
    if !unknown.is_empty()
    {
        let _ = write!(message, "; слов из карточки нет в словаре: {}", quoted(unknown));
    }
}

fn quoted(words: &[&str]) -> String
{
    words.iter().map(|w| format!("«{}»", w)).collect::<Vec<_>>().join(", ")
}

/// разрешение фрагмента с наименованием для модели: строка заголовка ~50 пикселей, токенов изображения
/// примерно как у всей страницы портала (640x905), а буквы в 2.5 раза крупнее
const VERDICT_DPI: u32 = 200;
/// поля вокруг наименования во фрагменте (доли страницы): по бокам и сверху-снизу (~строка)
const VERDICT_MARGIN: [f32; 2] = [0.03, 0.025];

/// Второе мнение модели: наименование из карточки против изображения. Есть место наименования на странице
/// (`region`: рамка в долях страницы и поворот скана) - модели показывается фрагмент с ним из PDF,
/// иначе вся первая страница портала
async fn model_verdict<T: PageModel>(model: &T, card: &PublicationDocumentCard, pdf: &PdfDocument, region: Option<([f32; 4], ocr_core::Rotation)>,
    title: &str, differences: &[TitleDifference], unknown: &[&str]) -> anyhow::Result<TitleModelVerdict>
{
    if let Some((rect, rotation)) = region
    {
        match title_image(pdf, rect, rotation).await
        {
            Ok(png) =>
            {
                let answer = model.ask_image(card, png, &verdict_prompt(VerdictImage::TitleFragment, title, differences, unknown), Some(&VERDICT_SCHEMA)).await?;
                return parse_verdict(&answer, title);
            }
            Err(e) => warn!("Документ {}: фрагмент с наименованием не получен, модели - вся страница: {:#}", card.eo_number, e),
        }
    }
    let answer = model.ask_page(card, 1, &verdict_prompt(VerdictImage::Page, title, differences, unknown), Some(&VERDICT_SCHEMA)).await?;
    parse_verdict(&answer, title)
}

/// Схема ответа модели ([`parse_verdict`]): llama-server не дает выйти за нее - нет ответов текстом,
/// в блоке кода или с обрезанным JSON. Промпт формат по-прежнему описывает: схема не объясняет смысл полей
static VERDICT_SCHEMA: std::sync::LazyLock<serde_json::Value> = std::sync::LazyLock::new(|| serde_json::json!({
    "type": "object",
    "properties": {
        "match": { "type": "boolean" },
        "differences": {
            "type": "array",
            "maxItems": 5,
            "items": {
                "type": "object",
                "properties": { "card": { "type": "string" }, "page": { "type": "string" } },
                "required": ["card", "page"],
                "additionalProperties": false
            }
        }
    },
    "required": ["match"],
    "additionalProperties": false
}));

/// Фрагмент первой страницы с наименованием в PNG: отрисовка PDF в `VERDICT_DPI`, поля, поворот как при распознавании
async fn title_image(pdf: &PdfDocument, rect: [f32; 4], rotation: ocr_core::Rotation) -> anyhow::Result<Vec<u8>>
{
    let pdf = pdf.clone();
    let [mx, my] = VERDICT_MARGIN;
    tokio::task::spawn_blocking(move ||
    {
        let page = pdf.render_gray(1, VERDICT_DPI)?;
        page.crop([rect[0] - mx, rect[1] - my, rect[2] + mx, rect[3] + my])?.rotated(rotation).to_png()
    })
    .await?
}

/// что показано модели
#[derive(Clone, Copy)]
enum VerdictImage
{
    Page,
    TitleFragment,
}

/// `unknown` - слова карточки из отличий, которых нет в словаре ([`spelling`])
fn verdict_prompt(image: VerdictImage, title: &str, differences: &[TitleDifference], unknown: &[&str]) -> String
{
    let what = match image
    {
        VerdictImage::Page => "первая страница правового акта",
        VerdictImage::TitleFragment => "фрагмент первой страницы правового акта с его наименованием",
    };
    let mut prompt = format!("На изображении {}. Наименование документа в карточке:\n«{}»\n\n\
        Автоматическое сравнение с распознанным текстом этой страницы нашло отличия (отличие в квадратных скобках, \
        пустые скобки - символов нет):\n", what, title);
    for d in differences
    {
        let _ = writeln!(prompt, "- в карточке «{}», в распознанном тексте «{}»", d.card, d.page);
    }
    if !unknown.is_empty()
    {
        // нейтрально: не из словаря бывает и редкое слово или имя собственное
        let _ = writeln!(prompt, "\nСлов {} из карточки нет в словаре русского языка. Это может быть опечатка в карточке, \
            а может быть редкое слово или имя собственное - сверь их написание с изображением особенно внимательно.", quoted(unknown));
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
    Some(TitleDifference { card: cut(&card_words), page: cut(&page_words), card_span: None, page_rects: Vec::new() })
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
    let quotes = |c| c == '"' || c == '«' || c == '»' || c == ' ';
    let second = lines.next()
        .filter(|l| !l.starts_with('('))
        .map(|t| t.trim_matches(quotes))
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

/// римская `III` в наименовании карточки ([`Normalized::card`]): совпадает с `ш`
const ROMAN_III: char = '\u{E003}';
/// римская `II` в наименовании карточки: совпадает с `п`
const ROMAN_II: char = '\u{E002}';

/// Отдельно стоящие латинские `III` или `II` с позиции `offset`: (длина в байтах, символ сравнения)
fn roman_token(text: &str, offset: usize) -> Option<(usize, char)>
{
    let alnum_before = text[..offset].chars().next_back().is_some_and(char::is_alphanumeric);
    [("III", ROMAN_III), ("II", ROMAN_II)].into_iter()
        .find(|(token, _)| !alnum_before && text[offset..].starts_with(token)
            && !text[offset + token.len()..].chars().next().is_some_and(char::is_alphanumeric))
        .map(|(token, mark)| (token.len(), mark))
}

/// Символ наименования карточки `card` совпадает с символом страницы `page`. Римские цифры: Tesseract распознает
/// только русский язык, латинскую `I` читает как `1`, `l`, `Г`, `Т`, `І`, `V` - как `У`, `III` - `Ш`, `II` - `П`
/// (`X` и так приводится к `х`). Только со стороны карточки: в ней латинская `i` - почти всегда римская цифра,
/// а русские слова страницы с `г`, `ш`, `п` от этого не меняются
#[inline]
fn same(card: char, page: char) -> bool
{
    card == page || match card
    {
        'i' => matches!(page, '1' | 'l' | 'г' | 'т' | 'і'),
        'v' => page == 'у',
        ROMAN_III => page == 'ш',
        ROMAN_II => page == 'п',
        _ => false,
    }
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
    // надстрочные цифры не после цифры - сноски, в карточке их нет
    (c.is_alphanumeric() && !is_superscript_digit(c)).then_some(c)
}

#[inline]
fn is_superscript_digit(c: char) -> bool
{
    matches!(c, '⁰' | '¹' | '²' | '³' | '⁴' | '⁵' | '⁶' | '⁷' | '⁸' | '⁹')
}

/// маркер надстрочного индекса номера в нормализованном тексте
const SUPERSCRIPT: char = '^';

/// Надстрочный индекс сразу после цифры (`rest` начинается за ней): длина в байтах или `None`.
/// В карточке `статья 9-1`, на странице `9¹`, у модели `9^1` / `9<sup>1</sup>`, а Tesseract индекс не видит
/// и оставляет знак: `9!`, `9'`, `9’`, `9?`, `9°`, `9*`. Значение индекса не сравнивается - его не прочитать.
/// Через дефис - только 1-2 цифры: диапазоны лет `2026-2030` остаются как есть
fn superscript(rest: &str) -> Option<usize>
{
    let digits = |s: &str, max: usize| -> Option<usize>
    {
        let n = s.bytes().take_while(u8::is_ascii_digit).count();
        (1..=max).contains(&n).then_some(n)
    };
    let first = rest.chars().next()?;
    match first
    {
        '-' | '^' => digits(&rest[1..], 2).map(|n| 1 + n),
        '!' | '\'' | '’' | '?' | '°' | '*' => Some(first.len_utf8()),
        c if is_superscript_digit(c) => Some(rest.chars().take_while(|&c| is_superscript_digit(c)).map(char::len_utf8).sum()),
        '<' =>
        {
            let open = "<sup>";
            let close = "</sup>";
            let tag = rest.get(..open.len()).filter(|t| t.eq_ignore_ascii_case(open))?;
            let n = digits(&rest[tag.len()..], 3)?;
            let after = &rest[tag.len() + n..];
            after.get(..close.len()).filter(|t| t.eq_ignore_ascii_case(close)).map(|_| tag.len() + n + close.len())
        }
        _ => None,
    }
}

/// Текст для сравнения: нижний регистр, `ё` -> `е`, латинские буквы-двойники -> кириллица, только буквы и цифры;
/// надстрочный индекс номера (`9-1`, `9¹`, `9!` от Tesseract, см. [`superscript`]) -> `9^`, сноски `¹` и теги
/// `<sup>` в других местах вырезаются.
/// Пробелы и переносы убираются: `П О С Т А Н О В Л Е Н И Е` и `измене-\nний` сравниваются как слитные слова.
/// Для каждого символа хранится его байтовое смещение в исходном тексте - отличия показываются в исходном виде
struct Normalized
{
    chars: Vec<char>,
    offsets: Vec<usize>,
}

impl Normalized
{
    /// Текст страницы
    fn new(text: &str) -> Self
    {
        Self::build(text, false)
    }

    /// Наименование из карточки: отдельные римские `III` и `II` - один символ ([`ROMAN_III`], [`ROMAN_II`]),
    /// Tesseract (только русский язык) читает их как `Ш` и `П`
    fn card(text: &str) -> Self
    {
        Self::build(text, true)
    }

    fn build(text: &str, roman: bool) -> Self
    {
        let mut chars = Vec::with_capacity(text.len() / 2);
        let mut offsets = Vec::with_capacity(text.len() / 2);
        let mut iter = text.char_indices().peekable();
        let mut after_digit = false;
        while let Some((offset, c)) = iter.next()
        {
            let skip = if after_digit
            {
                superscript(&text[offset..]).inspect(|_|
                {
                    chars.push(SUPERSCRIPT);
                    offsets.push(offset);
                })
            }
            else
            {
                // тег без индекса после цифры: содержимое остается, тег вырезается
                ["<sup>", "</sup>"].into_iter().find(|tag| text[offset..].get(..tag.len()).is_some_and(|t| t.eq_ignore_ascii_case(tag))).map(str::len)
            };
            let skip = skip.or_else(|| if roman { roman_token(text, offset).map(|(len, mark)| { chars.push(mark); offsets.push(offset); len }) } else { None });
            if let Some(len) = skip
            {
                let end = offset + len;
                while iter.next_if(|&(o, _)| o < end).is_some() {}
                after_digit = false;
                continue;
            }
            after_digit = c.is_ascii_digit();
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
    /// Байтовый диапазон отличия `range` (в символах `chars`) в исходном тексте, пустое отличие - пустой диапазон
    fn span(&self, raw: &str, range: (usize, usize)) -> (usize, usize)
    {
        let byte = |i: usize| if i < self.offsets.len() { self.offsets[i] } else { raw.len() };
        let byte_end = |i: usize| raw[self.offsets[i]..].chars().next().map_or(raw.len(), |c| self.offsets[i] + c.len_utf8());
        if range.0 < range.1 { (byte(range.0), byte_end(range.1 - 1)) } else { (byte(range.0), byte(range.0)) }
    }

    /// `bounds` - найденный фрагмент (в символах `chars`): контекст за его края не выходит, иначе у отличия
    /// в первом символе наименования в контекст попадают дата и номер над ним
    fn fragment(&self, raw: &str, range: (usize, usize), bounds: (usize, usize)) -> String
    {
        let byte = |i: usize| if i < self.offsets.len() { self.offsets[i] } else { raw.len() };
        // конец символа i в исходном тексте
        let byte_end = |i: usize| raw[self.offsets[i]..].chars().next().map_or(raw.len(), |c| self.offsets[i] + c.len_utf8());
        let bounds_end = bounds.1.min(self.chars.len());
        let (lower, upper) = (byte(bounds.0), if bounds_end == 0 { 0 } else { byte_end(bounds_end - 1) });
        let context_start = byte(range.0.saturating_sub(DIFF_CONTEXT).max(bounds.0));
        let context_end = match (range.1 + DIFF_CONTEXT).min(bounds_end)
        {
            0 => 0,
            end => byte_end(end - 1),
        };
        // контекст расширяется до границ слов, но не за найденный фрагмент
        let context_start = raw[lower..context_start].rfind(char::is_whitespace)
            .map_or(lower, |i| lower + i + raw[lower + i..].chars().next().map_or(1, char::len_utf8));
        let context_end = raw[context_end..upper.max(context_end)].find(char::is_whitespace).map_or(upper.max(context_end), |i| context_end + i);
        let (diff_start, diff_end) = self.span(raw, range);
        let mut out = String::with_capacity(context_end.saturating_sub(context_start) + 2);
        push_collapsed(&mut out, &raw[context_start..diff_start]);
        out.push('[');
        push_collapsed(&mut out, &raw[diff_start..diff_end]);
        out.push(']');
        push_collapsed(&mut out, &raw[diff_end..context_end.max(diff_end)]);
        out.trim().to_owned()
    }
}

/// Рамки символов первой страницы, согласованные с текстом сравнения `page`
struct PageRects
{
    layout: PageLayout,
    /// байтовые смещения нормализованных символов в `layout.text` (как `Normalized::offsets`)
    offsets: Vec<usize>,
}

/// Рамки символов первой страницы - от распознавания Tesseract. Без них отличия показываются без подсветки
async fn page_layout<T: PageModel>(model: &T, card: &PublicationDocumentCard, pdf: &PdfDocument, cfg: &TitleConfiguration) -> Option<PageLayout>
{
    model.page_layout(pdf, 1, cleanup(cfg)).await
        .inspect_err(|e| warn!("Документ {}: рамки символов первой страницы не получены: {:#}", card.eo_number, e))
        .ok()
}

/// Очистка первой страницы перед распознаванием: штампы в рамке (`[checker.title.stamps]`), уголки вокруг
/// наименования (`erase_corners`) и пыль скана (`speck_mm`)
/// Лучшая из распознанных вырезок наименования (детектор): совпадение в вырезке - в зоне наименования
async fn title_crop<T: PageModel>(model: &T, card: &PublicationDocumentCard, pdf: &PdfDocument, cfg: &TitleConfiguration, expected: &Normalized, acceptable: f32)
    -> Option<(PageLayout, Normalized, Found)>
{
    let layouts = model.title_layouts(pdf, 1, cleanup(cfg)).await
        .inspect_err(|e| warn!("Документ {}: вырезка наименования не распознана: {:#}", card.eo_number, e))
        .ok()?;
    layouts.into_iter()
        .map(|layout|
        {
            let normalized = Normalized::new(&layout.text);
            let found = find(&expected.chars, &normalized.chars, acceptable);
            (layout, normalized, Found { in_zone: true, ..found })
        })
        .max_by(|a, b| a.2.similarity.total_cmp(&b.2.similarity))
}

fn cleanup(cfg: &TitleConfiguration) -> crate::PageCleanup
{
    crate::PageCleanup { frames: frame_settings(cfg), speck_inch: cfg.speck_mm / 25.4, corners: cfg.erase_corners }
}

/// Штампы в рамке на первой странице (`[checker.title.stamps]`), выключены - `None`
fn frame_settings(cfg: &TitleConfiguration) -> Option<crate::FrameSettings>
{
    let s = &cfg.stamps;
    s.enabled.then(|| crate::FrameSettings
    {
        min_size: [s.min_width_percent / 100.0, s.min_height_percent / 100.0],
        max_size: [s.max_width_percent / 100.0, s.max_height_percent / 100.0],
        edge_share: s.edge_percent / 100.0,
        side_fill: s.side_fill_percent / 100.0,
        min_sides: s.min_sides,
        gap_inch: s.gap_mm / 25.4,
    })
}

/// Наименование в тексте страницы по колонкам ([`PageLayout::reading_order`]); колонок нет - `None`
fn by_columns(layout: &PageLayout, expected: &Normalized, zone: &TitleZone, acceptable: f32) -> Option<(PageLayout, Normalized, Found)>
{
    let ordered = layout.reading_order()?;
    let normalized = Normalized::new(&ordered.text);
    let found = locate(expected, &normalized, &ordered.text, zone, acceptable);
    Some((ordered, normalized, found))
}

/// Границы зоны наименования из настроек ([`TitleConfiguration::preamble`], [`TitleConfiguration::operative`])
struct TitleZone<'a>
{
    /// начало преамбулы с новой строки, с учетом регистра: строка наименования с таких слов не начинается
    /// (перенос внутри наименования - со строчной)
    preamble: &'a [String],
    /// постановляющая часть, нормализованная: без пробелов, разрядка `П Р И К А З Ы В А Ю` и переносы слитно
    operative: Vec<Vec<char>>,
}

impl<'a> TitleZone<'a>
{
    fn new(cfg: &'a TitleConfiguration) -> Self
    {
        let operative = cfg.operative.iter().map(|w| Normalized::new(w).chars).filter(|w| !w.is_empty()).collect();
        Self { preamble: &cfg.preamble, operative }
    }

    /// Конец зоны наименования в символах `page`: начало преамбулы или постановляющей части, нет их - `None`
    fn end(&self, page: &Normalized, raw: &str) -> Option<usize>
    {
        let mut line_start = 0;
        let preamble = raw.split_inclusive('\n')
            .find_map(|line|
            {
                let start = line_start;
                line_start += line.len();
                // markdown распознавания моделью: `**В соответствии`
                let text = line.trim_start_matches(|c: char| !c.is_alphanumeric());
                self.preamble.iter().any(|p| text.starts_with(p.trim())).then_some(start + (line.len() - text.len()))
            })
            .map(|byte| page.offsets.partition_point(|&o| o < byte));
        // строка с постановляющим словом - целиком не наименование: «Правительство Магаданской области
        // п о с т а н о в л я е т:» - иначе хвост наименования карточки выравнивается на слова этой строки
        let operative = self.operative.iter()
            .filter_map(|word| page.chars.windows(word.len()).position(|w| w == word.as_slice()))
            .min()
            .map(|at|
            {
                let line = raw[..page.offsets[at]].rfind('\n').map_or(0, |n| n + 1);
                page.offsets.partition_point(|&o| o < line)
            });
        preamble.into_iter().chain(operative).min()
    }
}

/// Наименование на странице. Оно всегда вверху: после органа, вида документа, даты и номера (бывает - рядом
/// со штампом регистрации), до преамбулы и постановляющей части. Ниже его повторяет текст: «1. Внести в приказ ...»,
/// «Признать утратившим силу ...», ссылки преамбулы на другие акты. Испорченное распознаванием наименование
/// (выпала строка, вклеен штамп) совпадает хуже повтора - поэтому ищется только в зоне наименования, лучшее
/// совпадение в ней: худшее совпадение там, где наименование действительно напечатано, честнее хорошего с
/// чужим текстом, и модель с оператором смотрят на нужное место.
/// Зона не найдена (законы, договоры без преамбулы) или в ней наименованию не уместиться - вся страница, [`find`]
fn locate(expected: &Normalized, page: &Normalized, raw: &str, zone: &TitleZone, acceptable: f32) -> Found
{
    let Some(end) = zone.end(page, raw).filter(|&end| end as f32 >= expected.chars.len() as f32 * acceptable)
    else
    {
        return find(&expected.chars, &page.chars, acceptable);
    };
    // точное совпадение - первое, иначе лучшее в зоне
    Found { in_zone: true, ..find(&expected.chars, &page.chars[..end], 1.0) }
}

impl PageRects
{
    /// Рамки отличия `range` (нормализованные символы страницы), соседние символы строки - одной рамкой.
    /// Пустое отличие (на странице символов нет) - узкая рамка между соседними символами
    fn rects(&self, range: (usize, usize)) -> Vec<[f32; 4]>
    {
        let symbols = &self.layout.symbols;
        // символ раскладки, в который попадает нормализованный символ i
        let symbol = |i: usize| -> Option<usize>
        {
            let byte = *self.offsets.get(i)? as u32;
            symbols.partition_point(|s| s.offset <= byte).checked_sub(1)
        };
        if range.0 == range.1
        {
            let before = range.0.checked_sub(1).and_then(symbol).map(|s| symbols[s].rect);
            let after = symbol(range.0).map(|s| symbols[s].rect);
            return match (before, after)
            {
                (Some(b), Some(a)) if same_line(&b, &a) && b[2] <= a[0] => vec![[b[2], b[1].min(a[1]), a[0].max(b[2] + 0.002), b[3].max(a[3])]],
                (_, Some(a)) => vec![[a[0] - 0.002, a[1], a[0] + 0.002, a[3]]],
                (Some(b), None) => vec![[b[2] - 0.002, b[1], b[2] + 0.002, b[3]]],
                (None, None) => Vec::new(),
            };
        }
        let mut rects: Vec<[f32; 4]> = Vec::new();
        let mut last = None;
        for s in (range.0..range.1).filter_map(symbol)
        {
            if last == Some(s)
            {
                continue;
            }
            last = Some(s);
            let r = symbols[s].rect;
            match rects.last_mut()
            {
                Some(prev) if same_line(prev, &r) => *prev = [prev[0].min(r[0]), prev[1].min(r[1]), prev[2].max(r[2]), prev[3].max(r[3])],
                _ => rects.push(r),
            }
        }
        rects
    }
}

impl PageRects
{
    /// Рамка всех символов диапазона `range` (найденное наименование)
    fn region(&self, range: (usize, usize)) -> Option<[f32; 4]>
    {
        let symbols = &self.layout.symbols;
        let rects = (range.0..range.1)
            .filter_map(|i| self.offsets.get(i))
            .filter_map(|&byte| symbols.partition_point(|s| s.offset as usize <= byte).checked_sub(1))
            .map(|s| symbols[s].rect);
        rects.reduce(|a, b| [a[0].min(b[0]), a[1].min(b[1]), a[2].max(b[2]), a[3].max(b[3])])
    }
}

/// рамки на одной строке: перекрываются по высоте больше чем на половину меньшей
fn same_line(a: &[f32; 4], b: &[f32; 4]) -> bool
{
    let overlap = a[3].min(b[3]) - a[1].max(b[1]);
    overlap > 0.5 * (a[3] - a[1]).min(b[3] - b[1])
}

/// Диапазон отличия в `complex_name` для подсветки в клиенте: `title` - срез `complex_name` ([`title`]),
/// `span` - байты в `title`. Результат в единицах UTF-16
fn card_span(complex_name: &str, title: &str, span: (usize, usize)) -> Option<[u32; 2]>
{
    let offset = (title.as_ptr() as usize).checked_sub(complex_name.as_ptr() as usize)?;
    // title обязан быть срезом complex_name, иначе смещение бессмысленно
    complex_name.get(offset..offset + title.len()).filter(|t| t.as_ptr() == title.as_ptr())?;
    let utf16 = |bytes: usize| complex_name.get(..offset + bytes).map(|s| s.encode_utf16().count() as u32);
    Some([utf16(span.0)?, utf16(span.1)?])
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
    /// найдено в зоне наименования ([`TitleZone`]), а не по всей странице
    in_zone: bool,
}

/// Поиск `pattern` в `text` с ошибками (алгоритм Селлерса), O(|pattern| * |text|), одна строка таблицы.
/// Берется первое совпадение с похожестью не ниже `acceptable` - наименование, а не его повтор в тексте ниже
/// (в первом пункте наименование часто повторяется дословно), если такого нет - лучшее
fn find(pattern: &[char], text: &[char], acceptable: f32) -> Found
{
    let allowed = ((1.0 - acceptable) * pattern.len() as f32) as usize;
    if pattern.is_empty()
    {
        return Found { similarity: 1.0, start: 0, end: 0, in_zone: false };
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
            let replace = (diag.0 + usize::from(!same(pattern[i - 1], t)), diag.1);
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
    Found { similarity: 1.0 - distance as f32 / pattern.len() as f32, start, end, in_zone: false }
}

/// отличие на краю наименования от стольких символов карточки - пропуск
const MISSING_EDGE: usize = 8;
/// столько символов подряд совпало - наименование на странице точно здесь (случайные совпадения букв короче)
const SOLID_RUN: usize = 4;

/// Начала или хвоста наименования карточки на странице нет (приписка портала «(принят ..., подписан ...)»): выравнивание
/// сопоставляет его с соседним текстом страницы - случайные совпадения букв дешевле пропуска, и выделение уезжает
/// на следующие строки («Статья 1. Внести ...»). Совпадение обрезается по первой и последней серии из [`SOLID_RUN`]
/// совпавших символов, если за ней остается не меньше [`MISSING_EDGE`] символов карточки - они пропуск.
/// Возвращает новые границы во фрагменте `text`
fn missing_edges(pattern: &[char], text: &[char]) -> (usize, usize)
{
    let (mut pi, mut ti, mut run) = (0, 0, 0);
    // (символов карточки, символов страницы) до начала первой и после конца последней серии
    let (mut first, mut last): (Option<(usize, usize)>, Option<(usize, usize)>) = (None, None);
    for (same, dp, dt) in alignment(pattern, text)
    {
        pi += dp;
        ti += dt;
        run = if same { run + 1 } else { 0 };
        if run >= SOLID_RUN
        {
            first.get_or_insert((pi - run, ti - run));
            last = Some((pi, ti));
        }
    }
    let from = first.filter(|&(p, _)| p >= MISSING_EDGE).map_or(0, |(_, t)| t);
    let to = last.filter(|&(p, _)| pattern.len() - p >= MISSING_EDGE).map_or(text.len(), |(_, t)| t);
    if from < to { (from, to) } else { (0, text.len()) }
}

/// Отличие: диапазоны символов в наименовании и во фрагменте страницы (пустой - символы отсутствуют)
#[derive(Debug, PartialEq)]
struct Difference
{
    pattern: (usize, usize),
    text: (usize, usize),
}

/// Выравнивание Левенштейна `pattern` и `text` по порядку: (символы совпали, символов карточки, символов страницы)
fn alignment(pattern: &[char], text: &[char]) -> Vec<(bool, usize, usize)>
{
    let (n, m) = (pattern.len(), text.len());
    let width = m + 1;
    let mut d = vec![0u32; (n + 1) * width];
    for i in 0..=n { d[i * width] = i as u32; }
    for (j, cell) in d[..width].iter_mut().enumerate() { *cell = j as u32; }
    for i in 1..=n
    {
        for j in 1..=m
        {
            let replace = d[(i - 1) * width + j - 1] + u32::from(!same(pattern[i - 1], text[j - 1]));
            d[i * width + j] = replace.min(d[(i - 1) * width + j] + 1).min(d[i * width + j - 1] + 1);
        }
    }
    // обратный проход: true - символы совпали
    let mut ops = Vec::with_capacity(n.max(m));
    let (mut i, mut j) = (n, m);
    while i > 0 || j > 0
    {
        let here = d[i * width + j];
        if i > 0 && j > 0 && here == d[(i - 1) * width + j - 1] + u32::from(!same(pattern[i - 1], text[j - 1]))
        {
            ops.push((same(pattern[i - 1], text[j - 1]), 1, 1));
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
    ops.reverse();
    ops
}

/// Отличия `pattern` от `text` по выравниванию Левенштейна, близкие отличия объединяются
fn differences(pattern: &[char], text: &[char]) -> Vec<Difference>
{
    let mut result: Vec<Difference> = Vec::new();
    let (mut pi, mut ti) = (0, 0);
    for (same, dp, dt) in alignment(pattern, text)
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
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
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
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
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
        // скобки в самом наименовании остаются
        assert_eq!(title("Приказ от 01.01.2026 № 1\n \"О перечне (списке) организаций (учреждений)\""), Some("О перечне (списке) организаций (учреждений)"));
    }

    /// в кэше испорченный текст, распознанная заново страница правильная
    struct Stale;
    impl crate::PageModel for Stale
    {
        async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, fresh: bool) -> anyhow::Result<String>
        {
            Ok(if fresh { DECREE_PAGE } else { "| | | |\n| | | |\n| | | |" }.to_owned())
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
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
    fn card_span_in_complex_name()
    {
        let title = title(DECREE).unwrap();
        // "О" - первый символ наименования; пустой диапазон - место вставки
        let start = DECREE.encode_utf16().position(|u| u == u16::from(b'"')).unwrap() as u32 + 1;
        assert_eq!(card_span(DECREE, title, (0, "О".len())), Some([start, start + 1]));
        assert_eq!(card_span(DECREE, title, (2, 2)), Some([start + 1, start + 1]));
        // не срез complex_name - диапазона нет
        assert_eq!(card_span(DECREE, "О внесении", (0, 2)), None);
    }

    #[test]
    fn superscripts()
    {
        let card = normalize("О внесении изменений в статью 20-1 Закона");
        assert_eq!(card.iter().filter(|&&c| c == SUPERSCRIPT).count(), 1);
        // как это выдают Tesseract (страницы портала) и модель
        for page in ["статью 20¹ Закона", "статью 20<sup>1</sup> Закона", "статью 20^1 Закона", "статью 20<SUP>1</SUP> Закона",
            "статью 20! Закона", "статью 20' Закона", "статью 20’ Закона", "статью 20? Закона", "статью 20° Закона", "статью 20-1 Закона"]
        {
            assert_eq!(normalize(&format!("О внесении изменений в {page}")), card, "{page}");
        }
        // диапазоны лет и номера с буквами не трогаются
        assert_eq!(normalize("на 2026-2030 годы"), normalize("на 20262030 годы"));
        assert_eq!(normalize("№ 339-ФЗ"), normalize("339ФЗ"));
        // сноска после слова и тег без индекса - вырезаются, прочие "<" не мешают
        assert_eq!(normalize("Закона¹ о <sup>налоге</sup>"), normalize("Закона о налоге"));
        assert_eq!(normalize("a<b> x<3"), normalize("ab x3"));
        // отличие показывается в исходном виде
        let raw = "статью 20! Закона";
        let page = Normalized::new(raw);
        let at = page.chars.iter().position(|&c| c == SUPERSCRIPT).unwrap();
        assert_eq!(page.fragment(raw, (at, at + 1), (0, page.chars.len())), "статью 20[!] Закона");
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
            .map(|d| (expected.fragment(title, d.pattern, (0, expected.chars.len())), page.fragment(raw, (d.text.0 + found.start, d.text.1 + found.start), (found.start, found.end))))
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
        // место отличия в complex_name - для подсветки в клиенте (UTF-16)
        let [start, end] = differences[0].card_span.unwrap();
        let utf16: Vec<u16> = DECREE.encode_utf16().collect();
        assert_eq!(String::from_utf16(&utf16[start as usize..end as usize]).unwrap(), "н");
        assert_eq!(String::from_utf16(&utf16[..start as usize]).unwrap().rsplit('"').next(), Some("О внесении измене"));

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
        let difference = [TitleDifference { card: "измене[н]ий".to_owned(), page: "измене[и]ий".to_owned(), card_span: None, page_rects: Vec::new() }];
        let prompt = verdict_prompt(VerdictImage::Page, "О внесении изменений", &difference, &[]);
        assert!(prompt.contains("«О внесении изменений»"));
        assert!(prompt.contains("в карточке «измене[н]ий», в распознанном тексте «измене[и]ий»"));
        assert!(prompt.contains(r#"{"match": true}"#));
        assert!(!prompt.contains("словаре"));
        let prompt = verdict_prompt(VerdictImage::Page, "О внесении изменеий", &difference, &["изменеий"]);
        assert!(prompt.contains("Слов «изменеий» из карточки нет в словаре русского языка"), "{prompt}");
    }

    #[tokio::test]
    async fn card_words_not_in_dictionary_are_named()
    {
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.99], ..TitleConfiguration::default() };
        // опечатка в карточке, на странице верно
        let card_typo = DECREE.replace("изменений", "изменеий");
        let page = "О внесении изменений в некоторые акты Правительства Российской Федерации";
        let outcome = run(&Page(page, None), &card(&card_typo), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Warning);
        assert!(outcome.message.as_deref().unwrap().contains("; слов из карточки нет в словаре: «изменеий»"), "{:?}", outcome.message);
        // ошибка распознавания: в карточке слово верное - подсказки нет
        let outcome = run(&Page("О внесении изменеиий в некоторые акты Правительства Российской Федерации", None), &card(DECREE), &pdf(), &cfg, false).await;
        assert!(!outcome.message.as_deref().unwrap().contains("словаре"), "{:?}", outcome.message);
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
    /// Страницы распознает Tesseract (как в сервисе, без кэша), модели нет
    struct TesseractPages;
    impl crate::PageModel for TesseractPages
    {
        async fn page_text(&self, _: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, _: bool) -> anyhow::Result<String>
        {
            let image = pdf.render_gray(page, 300)?;
            Ok(ocr_core::recognize_upright(&mut ocr_core::Tesseract::new()?, &image)?.0.text)
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            anyhow::bail!("без модели")
        }
        async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: crate::PageCleanup) -> anyhow::Result<crate::PageLayout>
        {
            let mut image = pdf.render_gray(page, 300)?;
            cleanup.apply(&mut image);
            ocr_core::layout_upright(&mut ocr_core::Tesseract::new()?, &image)
        }
        /// детектор наименования - если задан TITLE_DETECTOR=<путь к .onnx>
        async fn title_layouts(&self, pdf: &PdfDocument, page: u32, cleanup: crate::PageCleanup) -> anyhow::Result<Vec<crate::PageLayout>>
        {
            static DETECTOR: std::sync::LazyLock<Option<ocr_core::TitleDetector>> = std::sync::LazyLock::new(||
                std::env::var("TITLE_DETECTOR").ok().filter(|p| !p.is_empty()).map(|path| ocr_core::TitleDetector::load(std::path::Path::new(&path)).unwrap()));
            let Some(detector) = DETECTOR.as_ref() else { return Ok(Vec::new()) };
            let mut image = pdf.render_gray(page, 300)?;
            ocr_core::title_layouts(&mut ocr_core::Tesseract::new()?, detector, &mut image, &cleanup)
        }
    }

    /// Текст страницы в кэше распознан не раскладкой Tesseract (моделью - до перехода на Tesseract или
    /// подстраховка): размечен markdown и со штампом, которого в раскладке нет
    struct CachedByModel;
    impl crate::PageModel for CachedByModel
    {
        async fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, fresh: bool) -> anyhow::Result<String>
        {
            Ok(format!("**Документ подписан электронной подписью**\n\n{}", TesseractPages.page_text(card, pdf, page, fresh).await?))
        }
        async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
        {
            anyhow::bail!("без модели")
        }
        async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: crate::PageCleanup) -> anyhow::Result<crate::PageLayout>
        {
            TesseractPages.page_layout(pdf, page, cleanup).await
        }
    }

    const LOCATED_CARD: &str = "Распоряжение Президента Российской Федерации от 01.12.2026 № 1\n \"О признании утратившим силу пункта 35 \
        перечня российских кредитных организаций, в отношении которых установлен запрет на сделки (операции) с акциями, \
        долями (вкладами), составляющими их уставные капиталы, утвержденногоо распоряжением Президента Российской \
        Федерации от 26 октября 2022 г. № 357-рп\"";

    /// Рамки отличий на изображении: настоящий скан (распоряжение), в карточке «35» вместо «34» и лишняя «о»
    #[tokio::test]
    async fn differences_are_located_on_page()
    {
        assert_located(&TesseractPages).await;
    }

    /// Текст из кэша не совпадает с раскладкой (распознан моделью) - сравнение по раскладке, рамки есть
    #[tokio::test]
    async fn differences_are_located_when_cache_is_from_model()
    {
        assert_located(&CachedByModel).await;
    }

    async fn assert_located(model: &impl crate::PageModel)
    {
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.999], model_second_opinion: false, ..TitleConfiguration::default() };
        let outcome = run(model, &card(LOCATED_CARD), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Warning, "{:?}", outcome.message);
        let Some(CheckDetails::Title { differences, .. }) = &outcome.details else { panic!("{:?}", outcome.details) };
        let shown: Vec<_> = differences.iter().map(|d| (d.card.as_str(), d.page.as_str(), &d.page_rects)).collect();
        assert_eq!(differences.len(), 2, "{shown:?}");
        // «4» в «пункта 34»: одна рамка размером с цифру, в строке наименования (верхняя треть страницы)
        let [digit] = differences[0].page_rects[..] else { panic!("{shown:?}") };
        let [l, t, r, b] = digit;
        assert!(r - l > 0.005 && r - l < 0.03 && b - t > 0.005 && b - t < 0.03 && b < 0.35, "{digit:?}");
        // лишняя «о» в карточке - на странице символа нет: узкая рамка на той же строке, ниже первой
        let [gap] = differences[1].page_rects[..] else { panic!("{shown:?}") };
        assert!(gap[2] - gap[0] < 0.02 && gap[1] > t && gap[3] < 0.45, "{gap:?}");
    }

    /// Мнение модели - по фрагменту с наименованием из PDF, а не по всей странице портала
    #[tokio::test]
    async fn model_sees_title_fragment()
    {
        struct Model(std::sync::Mutex<Option<Vec<u8>>>);
        impl crate::PageModel for Model
        {
            async fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, fresh: bool) -> anyhow::Result<String>
            {
                TesseractPages.page_text(card, pdf, page, fresh).await
            }
            async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: crate::PageCleanup) -> anyhow::Result<crate::PageLayout>
            {
                TesseractPages.page_layout(pdf, page, cleanup).await
            }
            async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
            {
                anyhow::bail!("вся страница не нужна")
            }
            async fn ask_image(&self, _: &PublicationDocumentCard, png: Vec<u8>, prompt: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
            {
                assert!(prompt.starts_with("На изображении фрагмент первой страницы"), "{prompt}");
                *self.0.lock().unwrap() = Some(png);
                Ok(r#"{"match": false, "differences": [{"card": "пункта 35", "page": "пункта 34"}]}"#.to_owned())
            }
        }
        const CARD: &str = "Распоряжение Президента Российской Федерации от 01.12.2026 № 1\n \"О признании утратившим силу пункта 35 \
            перечня российских кредитных организаций, в отношении которых установлен запрет на сделки (операции) с акциями, \
            долями (вкладами), составляющими их уставные капиталы, утвержденного распоряжением Президента Российской \
            Федерации от 26 октября 2022 г. № 357-рп\"";
        let model = Model(std::sync::Mutex::new(None));
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.999], ..TitleConfiguration::default() };
        let outcome = run(&model, &card(CARD), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Failed, "{:?}", outcome.message);
        let png = model.0.lock().unwrap().take().expect("модели показан фрагмент");
        let mut decoder = zune_png::PngDecoder::new(zune_png::zune_core::bytestream::ZCursor::new(&png));
        decoder.decode_headers().unwrap();
        let (w, h) = decoder.dimensions().unwrap();
        // страница при 200 dpi ~1650x2340: фрагмент - блок наименования из 7 строк, широкий и невысокий
        assert!(w > 800 && w < 1650 && h > 200 && h < 800, "{w}x{h}");
        if let Ok(path) = std::env::var("CHECK_SAVE_FRAGMENT")
        {
            std::fs::write(path, &png).unwrap();
        }
    }

    /// Выгрузка запросов мнения модели для сравнения «вся страница портала» против «фрагмент с наименованием»:
    /// CHECK_EO="..." CHECK_DUMP=каталог. Случаи: `real` - как есть (если есть отличия), `card` - опечатка в карточке
    /// (ответ должен быть match=false), `ocr` - ошибка распознавания, карточка верная (match=true)
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: CHECK_EO=\"...\" CHECK_DUMP=/tmp/verdicts cargo test -p checker-core --release dump_verdict_requests -- --ignored --nocapture"]
    async fn dump_verdict_requests()
    {
        struct Recorder
        {
            /// ошибка распознавания: замена в тексте страницы (той же длины - смещения рамок не сдвигаются)
            inject: Option<(String, String)>,
            fragment: std::sync::Mutex<Option<(String, Vec<u8>)>>,
        }
        impl Recorder
        {
            fn inject(&self, text: String) -> String
            {
                match &self.inject { Some((from, to)) => text.replacen(from.as_str(), to, 1), None => text }
            }
        }
        impl crate::PageModel for Recorder
        {
            async fn page_text(&self, card: &PublicationDocumentCard, pdf: &PdfDocument, page: u32, fresh: bool) -> anyhow::Result<String>
            {
                Ok(self.inject(TesseractPages.page_text(card, pdf, page, fresh).await?))
            }
            async fn page_layout(&self, pdf: &PdfDocument, page: u32, cleanup: crate::PageCleanup) -> anyhow::Result<crate::PageLayout>
            {
                let mut layout = TesseractPages.page_layout(pdf, page, cleanup).await?;
                layout.text = self.inject(std::mem::take(&mut layout.text));
                Ok(layout)
            }
            async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
            {
                Ok(r#"{"match": true}"#.to_owned())
            }
            async fn ask_image(&self, _: &PublicationDocumentCard, png: Vec<u8>, prompt: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
            {
                *self.fragment.lock().unwrap() = Some((prompt.to_owned(), png));
                Ok(r#"{"match": true}"#.to_owned())
            }
        }
        /// опечатка в слове: средняя гласная заменяется другой
        fn typo(word: &str) -> Option<String>
        {
            let chars: Vec<char> = word.chars().collect();
            let i = (chars.len() / 2..chars.len() - 1).find(|&i| "оаеи".contains(chars[i]))?;
            let mut out = chars.clone();
            out[i] = match chars[i] { 'о' => 'а', 'а' => 'о', 'е' => 'и', _ => 'е' };
            Some(out.into_iter().collect())
        }

        let dir = std::path::PathBuf::from(std::env::var("CHECK_DUMP").unwrap());
        std::fs::create_dir_all(&dir).unwrap();
        // схема ответа, как ее получает llama-server (`ai.structured_output`)
        std::fs::write(dir.join("schema.json"), VERDICT_SCHEMA.to_string()).unwrap();
        let service = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        let cfg = TitleConfiguration { warning_similarity: [0.5, 0.9999], ..TitleConfiguration::default() };
        for eo in std::env::var("CHECK_EO").unwrap().split_whitespace()
        {
            // портал иногда обрывает ответ - документ пропускается, а не весь прогон
            let Ok(card) = service.fetch_document(eo).await else { println!("{eo}: карточка не получена"); continue };
            let Ok(publication_core::PdfDownload::Loaded(data)) = service.get_pdf(&card, 200 << 20).await else { println!("{eo}: PDF не получен"); continue };
            let pdf = PdfDocument::open(data).unwrap();
            std::fs::write(dir.join(format!("{eo}.page.png")), service.get_png(&card.id, 1).await.unwrap()).unwrap();
            let title = title(&card.complex_name).unwrap().to_owned();
            // слово для опечатки: первое длинное в наименовании, которое есть в тексте страницы
            let page_text = TesseractPages.page_text(&card, &pdf, 1, true).await.unwrap();
            let word = title.split(|c: char| !c.is_alphabetic()).find(|w| w.chars().count() >= 7 && page_text.contains(w) && typo(w).is_some());
            let mut cases = vec![("real", card.clone(), None, None)];
            if let Some(word) = word
            {
                let wrong = typo(word).unwrap();
                let mut bad_card = card.clone();
                let (head, tail) = card.complex_name.split_once('\n').unwrap_or((&card.complex_name, ""));
                bad_card.complex_name = format!("{}\n{}", head, tail.replacen(word, &wrong, 1));
                cases.push(("card", bad_card, None, Some(false)));
                cases.push(("ocr", card.clone(), Some((word.to_owned(), wrong)), Some(true)));
            }
            for (case, card, inject, expected) in cases
            {
                let model = Recorder { inject, fragment: std::sync::Mutex::new(None) };
                let outcome = run(&model, &card, &pdf, &cfg, true).await;
                let Some(CheckDetails::Title { differences, .. }) = &outcome.details else { continue };
                let Some((fragment_prompt, png)) = model.fragment.lock().unwrap().take() else
                {
                    println!("{eo} {case}: фрагмента нет ({:?}, отличий {})", outcome.status, differences.len());
                    continue;
                };
                let name = format!("{eo}.{case}");
                std::fs::write(dir.join(format!("{name}.fragment.png")), png).unwrap();
                std::fs::write(dir.join(format!("{name}.fragment.txt")), &fragment_prompt).unwrap();
                // тот же запрос (со словами не из словаря), но про всю страницу
                let page_prompt = fragment_prompt.replace("фрагмент первой страницы правового акта с его наименованием", "первая страница правового акта");
                std::fs::write(dir.join(format!("{name}.page.txt")), page_prompt).unwrap();
                // real: ожидание неизвестно заранее (у 1300202612020012 - ошибка карточки)
                std::fs::write(dir.join(format!("{name}.expected")), expected.map_or("?".to_owned(), |e| e.to_string())).unwrap();
                println!("{eo} {case}: {:?} {:?}", outcome.status, differences.iter().map(|d| (&d.card, &d.page)).collect::<Vec<_>>());
            }
        }
    }

    /// Набор данных для детектора YOLO (классы: 0 - наименование, 1 - штамп в рамке) по первым страницам документов
    /// разных органов: YOLO_DIR=... YOLO_DAYS="05.03.2026 11.03.2026" [YOLO_LIMIT=200] [YOLO_PER_AUTHORITY=2].
    /// Наименование - рамка его символов в раскладке Tesseract, только если совпало не меньше чем на 98%, штампы -
    /// [`ocr_core::erase_frames`]. Не уверены (наименование < 98%) - в `manual/` с предложенной разметкой для правки.
    /// `preview/` - страницы с нарисованными рамками для проверки глазами
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: YOLO_DIR=... YOLO_DAYS=\"...\" cargo test -p checker-core --release export_yolo_dataset -- --ignored --nocapture"]
    async fn export_yolo_dataset()
    {
        /// разрешение картинок набора: страница ~1240x1754, обучение на 1024
        const DPI: u32 = 150;
        let root = std::path::PathBuf::from(std::env::var("YOLO_DIR").unwrap());
        let limit: usize = std::env::var("YOLO_LIMIT").ok().and_then(|v| v.parse().ok()).unwrap_or(200);
        let per_authority: usize = std::env::var("YOLO_PER_AUTHORITY").ok().and_then(|v| v.parse().ok()).unwrap_or(2);
        for dir in ["images/train", "images/val", "labels/train", "labels/val", "manual/images", "manual/labels", "preview"]
        {
            std::fs::create_dir_all(root.join(dir)).unwrap();
        }
        let service = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        let mut cards = Vec::new();
        let mut per: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
        for day in std::env::var("YOLO_DAYS").unwrap().split_whitespace()
        {
            let date = utilites::Date::parse(day).unwrap();
            let Ok(found) = service.search_all_documents(&date).await else { println!("{day}: список не получен"); continue };
            for card in found
            {
                let n = per.entry(card.signatory_authority_id.clone()).or_default();
                if *n < per_authority && title(&card.complex_name).is_some()
                {
                    *n += 1;
                    cards.push(card);
                }
            }
        }
        // равномерно по всем дням, а не первые по порядку
        if cards.len() > limit
        {
            let all = std::mem::take(&mut cards);
            cards = (0..limit).map(|i| all[i * all.len() / limit].clone()).collect();
        }
        println!("документов {}, органов {}", cards.len(), per.len());
        /// запас вокруг рамки наименования: символы Tesseract облегают текст и срезают края букв
        const TITLE_PAD_INCH: f32 = 0.05;
        let cfg = TitleConfiguration::default();
        let zone = TitleZone::new(&cfg);
        let mut tesseract = ocr_core::Tesseract::new().unwrap();
        let (mut auto, mut manual) = (0, 0);
        for (i, card) in cards.iter().enumerate()
        {
            let eo = &card.eo_number;
            let Ok(publication_core::PdfDownload::Loaded(data)) = service.get_pdf(card, 200 << 20).await else { println!("{eo}: PDF нет"); continue };
            let Ok(pdf) = PdfDocument::open(data) else { continue };
            let (Ok(mut page), Ok(small)) = (pdf.render_gray(1, 300), pdf.render_gray(1, DPI)) else { continue };
            let (w, h) = (page.width as f32, page.height as f32);
            // штампы в рамке: прямоугольники до очистки, раскладка - по очищенной странице (как в проверке)
            let frames = ocr_core::erase_frames(&mut page, &frame_settings(&cfg).unwrap());
            let mut rest = cleanup(&cfg);
            rest.frames = None;
            rest.apply(&mut page);
            let Ok(layout) = ocr_core::layout_upright(&mut tesseract, &page) else { continue };
            if layout.rotation != ocr_core::Rotation::None { println!("{eo}: повернута, пропуск"); continue }
            // приписка о принятии закона есть только в карточке: для поиска рамки на странице ее отрезаем
            let name = title(&card.complex_name).unwrap();
            let name = ["(принят", "(одобрен", "(подписан"].iter().filter_map(|n| name.find(n)).min().map_or(name, |i| name[..i].trim_end());
            let expected = Normalized::card(name);
            let normalized = Normalized::new(&layout.text);
            let found = locate(&expected, &normalized, &layout.text, &zone, cfg.warning_similarity[0]);
            let rects = PageRects { offsets: normalized.offsets.clone(), layout };
            let mut labels = String::new();
            let mut boxes: Vec<(u8, [f32; 4])> = Vec::new();
            if let Some(r) = rects.region((found.start, found.end)).filter(|_| found.similarity >= cfg.warning_similarity[0])
            {
                let (px, py) = (TITLE_PAD_INCH * 300.0 / w, TITLE_PAD_INCH * 300.0 / h);
                boxes.push((0, [(r[0] - px).max(0.0), (r[1] - py).max(0.0), (r[2] + px).min(1.0), (r[3] + py).min(1.0)]));
            }
            boxes.extend(frames.iter().map(|f| (1, [f[0] as f32 / w, f[1] as f32 / h, (f[2] + 1) as f32 / w, (f[3] + 1) as f32 / h])));
            for (class, [l, t, r, b]) in &boxes
            {
                let _ = writeln!(labels, "{class} {:.6} {:.6} {:.6} {:.6}", (l + r) / 2.0, (t + b) / 2.0, r - l, b - t);
            }
            let confident = found.similarity >= 0.98;
            let (images, label_dir) = if !confident { manual += 1; ("manual/images", "manual/labels") }
                else if i % 5 == 4 { auto += 1; ("images/val", "labels/val") } else { auto += 1; ("images/train", "labels/train") };
            std::fs::write(root.join(format!("{images}/{eo}.png")), small.to_png().unwrap()).unwrap();
            std::fs::write(root.join(format!("{label_dir}/{eo}.txt")), &labels).unwrap();
            // проверка глазами: наименование - черная рамка, штамп - серая
            let mut preview = small;
            for (class, [l, t, r, b]) in &boxes
            {
                let (pw, ph) = (preview.width as f32, preview.height as f32);
                let [l, t, r, b] = [l * pw, t * ph, r * pw, b * ph].map(|v| v as i64);
                let ink = if *class == 0 { 0 } else { 140 };
                for k in 0..4
                {
                    for x in l..=r { for y in [t - k, b + k] { set(&mut preview, x, y, ink) } }
                    for y in t..=b { for x in [l - k, r + k] { set(&mut preview, x, y, ink) } }
                }
            }
            std::fs::write(root.join(format!("preview/{}{eo}.png", if confident { "" } else { "manual_" })), preview.to_png().unwrap()).unwrap();
            println!("{eo}: наименование {:.3}, штампов {}{}", found.similarity, frames.len(), if confident { "" } else { " -> manual" });
        }
        std::fs::write(root.join("data.yaml"), format!("path: {}\ntrain: images/train\nval: images/val\nnames:\n  0: title\n  1: stamp\n", root.display())).unwrap();
        println!("ИТОГ: автоматически {auto}, на ручную разметку {manual}");

        fn set(page: &mut ocr_core::GrayPage, x: i64, y: i64, v: u8)
        {
            if x >= 0 && y >= 0 && (x as u32) < page.width && (y as u32) < page.height
            {
                page.pixels[y as usize * page.width as usize + x as usize] = v;
            }
        }
    }

    /// Наименования документов портала против первой страницы, распознанной Tesseract, без модели:
    /// CHECK_EO="0001202612010024 ..." (номера через пробел)
    #[tokio::test]
    #[ignore = "ходит на pravo.gov.ru, запуск: CHECK_EO=\"...\" cargo test -p checker-core --release tesseract_titles -- --ignored --nocapture"]
    async fn tesseract_titles()
    {
        let service = publication_core::PortalService::create_reqwest_service(publication_core::test_configuration());
        // CHECK_PASS_SIMILARITY=0.9999 - отличия и рамки и у почти совпавших
        let pass = std::env::var("CHECK_PASS_SIMILARITY").ok().and_then(|s| s.parse().ok());
        let defaults = TitleConfiguration::default();
        let cfg = TitleConfiguration { model_second_opinion: false, warning_similarity: [defaults.warning_similarity[0], pass.unwrap_or(defaults.warning_similarity[1])], ..defaults };
        for eo in std::env::var("CHECK_EO").unwrap().split_whitespace()
        {
            // портал иногда обрывает ответ - документ пропускается, а не весь прогон
            let Ok(card) = service.fetch_document(eo).await else { println!("{eo}: карточка не получена"); continue };
            let Ok(publication_core::PdfDownload::Loaded(data)) = service.get_pdf(&card, 200 << 20).await else { println!("{eo}: PDF не получен"); continue };
            let pdf = PdfDocument::open(data).unwrap();
            let outcome = run(&TesseractPages, &card, &pdf, &cfg, true).await;
            // текст по колонкам (штамп рядом с наименованием): сколько было бы без них
            if let (Some(title), Ok(layout)) = (title(&card.complex_name), TesseractPages.page_layout(&pdf, 1, cleanup(&cfg)).await)
            {
                let expected = Normalized::card(title);
                let plain = find(&expected.chars, &Normalized::new(&layout.text).chars, cfg.warning_similarity[0]).similarity;
                let columns = by_columns(&layout, &expected, &TitleZone::new(&cfg), cfg.warning_similarity[0]).map(|(_, _, f)| f.similarity);
                println!("{eo}: по строкам {plain:.4}, по колонкам {columns:?}");
            }
            let detail = match &outcome.details
            {
                Some(CheckDetails::Title { title_similarity, differences, .. }) =>
                    format!("{:.4} {:?} doc_id={} rects={:?}", title_similarity, differences.iter().map(|d| (&d.card, &d.page)).collect::<Vec<_>>(),
                        card.id, differences.iter().map(|d| &d.page_rects).collect::<Vec<_>>()),
                _ => String::new(),
            };
            println!("{eo}: {:?} {} {}", outcome.status, detail, outcome.message.unwrap_or_default());
        }
    }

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
            async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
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

    /// Отличие в первом символе наименования: дата и номер над ним в контекст не попадают
    #[test]
    fn context_stays_within_found_title()
    {
        let title = "О распределении бюджетам муниципальных образований субсидии";
        let raw = "ПОСТАНОВЛЕНИЕ\n06.03.2026 № 120\n6 распределении бюджетам\nмуниципальных образований субсидии\nВ соответствии";
        let (expected, page) = (Normalized::new(title), Normalized::new(raw));
        let found = find(&expected.chars, &page.chars, 0.75);
        let diffs = differences(&expected.chars, &page.chars[found.start..found.end]);
        let shown = page.fragment(raw, (diffs[0].text.0 + found.start, diffs[0].text.1 + found.start), (found.start, found.end));
        assert_eq!(shown, "[6] распределении");
    }

    /// Римские цифры карточки и как их читает Tesseract (только русский): `I` - `Г`/`1`, `III` - `Ш`, `V` - `У`;
    /// русские слова страницы не затронуты
    #[test]
    fn roman_numerals_match_russian_ocr()
    {
        let similarity = |card: &str, page: &str|
        {
            let (card, page) = (Normalized::card(card), Normalized::new(page));
            find(&card.chars, &page.chars, 0.5).similarity
        };
        let card = "селище Околица I\", III тыс. до н.э., 2–ая пол. I тыс. н.э.";
        assert!(similarity(card, "селище Околица 1›, Ш тыс. до н.э., 2—ая пол. Г тыс. н.э.") == 1.0);
        assert!(similarity("Глава IV и раздел II", "Глава ГУ и раздел П") == 1.0);
        // буква «ш» в карточке - не римская цифра: «III» на странице ей не равно, и наоборот кириллица не латиница
        assert!(similarity("школа", "Шкала") < 1.0);
        assert!(similarity("Пункт III", "Пункт ПП") < 1.0);
        // III внутри латинского слова - не цифра
        assert_eq!(Normalized::card("IIIrd").chars.len(), 5);
    }

    /// Хвоста карточки на странице нет: отличие - пропуск, а не соседний текст страницы
    #[test]
    fn missing_tail_is_not_matched_to_next_lines()
    {
        let card = normalize("О внесении изменения в статью 1 Закона (принят Законодательным Собранием 04.03.2026, подписан Губернатором 06.03.2026)");
        let page = normalize("ЗАКОН\nО внесении изменения в статью 1 Закона\nПринят Законодательным Собранием 4 марта 2026 года\nСтатья 1\nВнести в пункт 2 статьи 1 изменение");
        let found = find(&card, &page, 0.5);
        let (from, to) = missing_edges(&card, &page[found.start..found.end]);
        let kept: String = page[found.start + from..found.start + to].iter().collect();
        assert!(kept.ends_with("2026") && !kept.contains("статья1"), "{kept}");
        // ошибка распознавания в конце - не пропуск
        let card = normalize("О внесении изменений в акты Правительства Российской Федерации");
        let page = normalize("О внесении изменений в акты Правительства Российской Федерацни");
        assert_eq!(missing_edges(&card, &page), (0, page.len()));
    }

    /// Строка с постановляющим словом не входит в зону: в карточке длиннее (название изменяемого акта), отличия -
    /// хвост карточки, а не слова строки «Правительство Магаданской области постановляет»
    #[test]
    fn operative_line_is_outside_zone()
    {
        let raw = "ПРАВИТЕЛЬСТВО МАГАДАНСКОЙ ОБЛАСТИ\nПОСТАНОВЛЕНИЕ\nот «2» марта 2026 г. № 92-пп\nг. Магадан\n\
            О внесении изменений в постановление\nПравительства Магаданской области\nот 13 февраля 2025 г. № 43-пп\n\
            Правительство Магаданской области п о с т а н о в л я е т:\n1. Внести в постановление";
        let cfg = TitleConfiguration::default();
        let page = Normalized::new(raw);
        let end = TitleZone::new(&cfg).end(&page, raw).unwrap();
        assert!(page.chars[..end].iter().collect::<String>().ends_with("43пп"), "{:?}", page.chars[..end].iter().collect::<String>());
    }

    /// Штамп вклеен в строки наименования, вырезка детектора - без штампа: берется вырезка, рамки - ее символов
    #[tokio::test]
    async fn title_crop_replaces_glued_stamp()
    {
        struct Cropped(&'static str);
        impl crate::PageModel for Cropped
        {
            async fn page_text(&self, _: &PublicationDocumentCard, _: &PdfDocument, _: u32, _: bool) -> anyhow::Result<String>
            {
                Ok("ПОСТАНОВЛЕНИЕ\nО внесении изменений в ЗАРЕГИСТРИРОВАНО некоторые акты\nПравительства № 12345 Российской Федерации\nВ соответствии".to_owned())
            }
            async fn ask_page(&self, _: &PublicationDocumentCard, _: u32, _: &str, _: Option<&serde_json::Value>) -> anyhow::Result<String>
            {
                anyhow::bail!("без модели")
            }
            async fn title_layouts(&self, _: &PdfDocument, _: u32, _: crate::PageCleanup) -> anyhow::Result<Vec<PageLayout>>
            {
                let symbols = self.0.char_indices().enumerate()
                    .map(|(i, (offset, _))| ocr_core::PageSymbol { offset: offset as u32, rect: [0.1 + i as f32 * 0.001, 0.2, 0.1 + i as f32 * 0.001 + 0.001, 0.22] })
                    .collect();
                Ok(vec![PageLayout { text: "ЗАРЕГИСТРИРОВАНО".to_owned(), symbols: Vec::new(), rotation: ocr_core::Rotation::None },
                    PageLayout { text: self.0.to_owned(), symbols, rotation: ocr_core::Rotation::None }])
            }
        }
        let cfg = TitleConfiguration { model_second_opinion: false, ..TitleConfiguration::default() };
        let outcome = run(&Cropped("О внесении изменений в некоторые акты\nПравительства Российской Федерации"), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Passed, "{:?}", outcome.message);
        // ошибка распознавания в вырезке: отличие с рамкой символа вырезки
        let outcome = run(&Cropped("О внесении изменений в некоторые акты\nПравительства Российской Федерацни"), &card(DECREE), &pdf(), &cfg, false).await;
        let Some(CheckDetails::Title { title_similarity, differences, .. }) = &outcome.details else { panic!("{:?}", outcome.details) };
        assert!(*title_similarity > 0.95 && differences.len() == 1 && differences[0].page_rects.len() == 1, "{title_similarity} {differences:?}");
    }

    /// Tesseract потерял строку наименования: совпадение в зоне ниже `warning_similarity[0]` решает модель,
    /// вне зоны (нет преамбулы и постановляющей части) - сразу failed
    #[tokio::test]
    async fn lost_title_line_goes_to_model()
    {
        let lost = "ПРАВИТЕЛЬСТВО РОССИЙСКОЙ ФЕДЕРАЦИИ\nПОСТАНОВЛЕНИЕ\nот 25 ноября 2026 г. № 1576\nМОСКВА\n\
            О внесении изменений в акты Правительства\nВ соответствии с законом постановляю:";
        let cfg = TitleConfiguration { warning_similarity: [0.75, 0.99], ..TitleConfiguration::default() };
        let outcome = run(&Page(lost, Some(r#"{"match": true}"#)), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Passed, "{:?}", outcome.message);
        let Some(CheckDetails::Title { title_similarity, model: Some(verdict), differences, .. }) = &outcome.details else { panic!("{:?}", outcome.details) };
        assert!((0.5..0.75).contains(title_similarity) && verdict.matches && !differences.is_empty(), "{title_similarity}");

        let answer = r#"{"match": false, "differences": [{"card": "некоторые акты", "page": "отдельные акты"}]}"#;
        assert_eq!(run(&Page(lost, Some(answer)), &card(DECREE), &pdf(), &cfg, false).await.status, CheckStatus::Failed);
        // ответа нет - не warning: совпадение ниже нижней границы
        assert_eq!(run(&Page(lost, None), &card(DECREE), &pdf(), &cfg, false).await.status, CheckStatus::Failed);
        // порог равен нижней границе - выключено, модель не спрашивается
        let off = TitleConfiguration { model_from_similarity: 0.75, ..cfg.clone() };
        let outcome = run(&Page(lost, Some(r#"{"match": true}"#)), &card(DECREE), &pdf(), &off, false).await;
        assert_eq!(outcome.status, CheckStatus::Failed);
        // зоны нет - модель не спрашивается
        let outside = lost.replace("В соответствии с законом постановляю:", "");
        let outside: &'static str = Box::leak(outside.into_boxed_str());
        let outcome = run(&Page(outside, Some(r#"{"match": true}"#)), &card(DECREE), &pdf(), &cfg, false).await;
        assert_eq!(outcome.status, CheckStatus::Failed, "{:?}", outcome.message);
    }

    /// Испорченное распознаванием наименование вверху, а ниже его почти дословно повторяют пункт 1 и ссылка
    /// преамбулы: сравнивается то, что вверху
    #[test]
    fn title_is_searched_above_preamble()
    {
        let title = "О признании утратившим силу приказа Министерства природных ресурсов и экологии Чувашской Республики от 11 апреля 2019 г. № 276";
        let raw = "МИНИСТЕРСТВО ПРИРОДНЫХ РЕСУРСОВ\nП Р И К А З\nО признании утратившим силу ЗАРЕГИСТРИРОВАНО\nприказа Министерства природных\n\
            ресурсов и экологии Чувашской\nРеспублики от 11 апреля 2019 г.\n\
            В связи с изданием приказа «О признании утратившим силу приказа Министерства природных ресурсов и экологии \
            Российской Федерации от 12 июля 2017 г. № 403», п р и к а з ы в а ю:\n\
            1. Признать утратившим силу приказ Министерства природных ресурсов и экологии Чувашской Республики от 11 апреля 2019 г. № 276";
        let (expected, page) = (Normalized::new(title), Normalized::new(raw));
        let cfg = TitleConfiguration::default();
        let zone = TitleZone::new(&cfg);
        let found = locate(&expected, &page, raw, &zone, 0.75);
        let text: String = page.chars[found.start..found.end].iter().collect();
        assert!(text.starts_with("опризнании") && text.ends_with("2019г"), "{text}");
        assert!(found.in_zone);
        // слова границ зоны - из настроек: без них зоны нет, вся страница - первое приемлемое совпадение
        let empty = TitleConfiguration { preamble: Vec::new(), operative: Vec::new(), ..TitleConfiguration::default() };
        let found = locate(&expected, &page, raw, &TitleZone::new(&empty), 0.75);
        assert!(!found.in_zone && page.chars[found.start..found.end].starts_with(&['о']), "{found:?}");
        // без преамбулы и постановляющей части - вся страница, первое приемлемое совпадение
        let law = "ЗАКОН\nО признании утратившим силу приказа Министерства природных ресурсов и экологии Чувашской Республики от 11 апреля 2019 г. № 276\nСтатья 1";
        let page = Normalized::new(law);
        assert_eq!(locate(&expected, &page, law, &zone, 0.75).similarity, 1.0);
    }
}
