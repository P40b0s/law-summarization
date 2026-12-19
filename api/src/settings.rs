//! Параметры, которые меняются из клиента: подбираемые параметры проверок, подписанты и промпты суммаризации.
//! Применяются без перезапуска и сохраняются в config.toml через `toml_edit`: комментарии и остальные
//! параметры остаются как были

use std::{path::{Path, PathBuf}, sync::Arc};

use anyhow::Context;
use checker_core::CheckerService;
use publication_core::{PortalService, SignatoryFilter};
use shared::{CheckerSettings, NamedItem, PromptsResponse, PromptsSettings, SignatoriesSettings, SignatorySettings};
use summarization_core::SummarizationService;
use toml_edit::{Array, DocumentMut, InlineTable, Item, TableLike, Value};
use tracing::{info, warn};

use crate::{adapters::RecognizedPages, configuration};

/// Чей список подписантов
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignatoriesTarget
{
    /// `publication.signatories`
    Summarization,
    /// `checker.signatories`, пусто - все документы дня, `checker.signatories_exclude` - кроме перечисленных
    Checks,
}

pub struct SettingsService
{
    checker: Arc<CheckerService<PortalService, RecognizedPages>>,
    publication: Arc<PortalService>,
    summarization: Arc<SummarizationService>,
    /// файл, в который сохраняются параметры: тот, что читается последним (у него приоритет)
    path: PathBuf,
    /// сохранения по очереди: файл читается, правится и пишется целиком
    save: tokio::sync::Mutex<()>,
}

/// Ошибка сохранения параметров
#[derive(Debug, thiserror::Error)]
pub enum SaveError
{
    #[error("{}", .0.join("; "))]
    Invalid(Vec<String>),
    #[error(transparent)]
    Failed(#[from] anyhow::Error),
}

impl SettingsService
{
    pub fn new(checker: Arc<CheckerService<PortalService, RecognizedPages>>, publication: Arc<PortalService>, summarization: Arc<SummarizationService>) -> Self
    {
        Self { checker, publication, summarization, path: configuration::writable_file(), save: tokio::sync::Mutex::new(()) }
    }

    pub fn checker(&self) -> CheckerSettings
    {
        self.checker.settings()
    }

    /// Проверяет, сохраняет в файл и применяет. Файл пишется до применения: не сохранилось - не применяется,
    /// чтобы после перезапуска не вернулись старые значения незаметно для оператора
    pub async fn save_checker(&self, settings: CheckerSettings) -> Result<CheckerSettings, SaveError>
    {
        let mut errors = Vec::new();
        settings.validate(&mut errors);
        if !errors.is_empty()
        {
            return Err(SaveError::Invalid(errors));
        }
        self.edit_file(|document| write_checker(document, &settings)).await?;
        self.checker.set_settings(settings.clone());
        info!("Параметры проверок сохранены в {}", self.path.display());
        warn_env_overrides("APP_CHECKER__");
        Ok(settings)
    }

    pub fn prompts(&self) -> PromptsResponse
    {
        PromptsResponse { prompts: PromptsSettings::clone(&self.summarization.prompts()), defaults: PromptsSettings::default() }
    }

    /// Проверяет, сохраняет в файл и применяет со следующего запроса к модели
    pub async fn save_prompts(&self, prompts: PromptsSettings) -> Result<PromptsResponse, SaveError>
    {
        let mut errors = Vec::new();
        prompts.validate(&mut errors);
        if !errors.is_empty()
        {
            return Err(SaveError::Invalid(errors));
        }
        self.edit_file(|document| write_prompts(document, &prompts)).await?;
        self.summarization.set_prompts(prompts);
        info!("Промпты суммаризации сохранены в {}", self.path.display());
        warn_env_overrides("APP_PROMPTS__");
        Ok(self.prompts())
    }

    /// Подписанты суммаризации или проверок с наименованиями из справочника портала
    pub async fn signatories(&self, target: SignatoriesTarget) -> SignatoriesSettings
    {
        let (filters, exclude) = match target
        {
            SignatoriesTarget::Summarization => (self.publication.signatories().to_vec(), false),
            SignatoriesTarget::Checks => self.checker.signatories(),
        };
        self.named(&filters, exclude).await
    }

    /// Проверяет по справочнику, сохраняет в файл и применяет. Суммаризация сразу проверяет прошедшие `retro_days`
    /// дней: документы добавленных подписантов обрабатываются и за них, а не только с сегодняшнего.
    /// Проверки - со следующего прогона, пустой список - все документы дня, `exclude` - все, кроме перечисленных
    pub async fn save_signatories(&self, target: SignatoriesTarget, settings: SignatoriesSettings) -> Result<SignatoriesSettings, SaveError>
    {
        let exclude = settings.exclude;
        let filters: Vec<SignatoryFilter> = settings.signatories.into_iter()
            .map(|s| match s.document_types.is_empty()
            {
                true => SignatoryFilter::All(s.id),
                false => SignatoryFilter::Types { id: s.id, document_types: s.document_types.into_iter().map(|t| t.id).collect() },
            })
            .collect();
        let mut errors = Vec::new();
        if filters.is_empty() && target == SignatoriesTarget::Summarization
        {
            errors.push("Нет подписантов - суммаризации нечего обрабатывать".to_owned());
        }
        if exclude && target == SignatoriesTarget::Summarization
        {
            errors.push("Исключение подписантов есть только у проверок".to_owned());
        }
        if filters.iter().any(|s| s.id().trim().is_empty())
        {
            errors.push("Пустой id подписанта".to_owned());
        }
        for (i, filter) in filters.iter().enumerate()
        {
            if filters[..i].iter().any(|f| f.id() == filter.id())
            {
                errors.push(format!("Подписант {} указан дважды", filter.id()));
            }
        }
        // справочник недоступен - не повод отказывать: id могли взять из него раньше
        if let Ok(directory) = self.publication.signatory_authorities().await
        {
            for filter in &filters
            {
                if !directory.iter().any(|a| a.id == filter.id())
                {
                    errors.push(format!("Подписанта {} нет в справочнике портала", filter.id()));
                }
            }
        }
        if !errors.is_empty()
        {
            return Err(SaveError::Invalid(errors));
        }
        // наименования - в комментарии файла, без них id в config.toml нечитаемы
        let named = self.named(&filters, exclude).await;
        let (section, env) = match target
        {
            SignatoriesTarget::Summarization => ("publication", "APP_PUBLICATION__"),
            SignatoriesTarget::Checks => ("checker", "APP_CHECKER__"),
        };
        self.edit_file(|document|
        {
            let section = table(document.as_table_mut(), section)?;
            write_signatories(section, &filters, &named)?;
            if target == SignatoriesTarget::Checks
            {
                set(section, "signatories_exclude", exclude.into());
            }
            Ok(())
        }).await?;
        match target
        {
            SignatoriesTarget::Summarization =>
            {
                self.publication.set_signatories(filters);
                self.summarization.request_retro_check();
            }
            SignatoriesTarget::Checks => self.checker.set_signatories(filters, exclude),
        }
        info!("Подписанты ({}) сохранены в {}: {}", section, self.path.display(), named.signatories.len());
        warn_env_overrides(env);
        Ok(named)
    }

    /// Наименования подписантов и видов документов. Ошибка справочника - пустые наименования, не ошибка
    async fn named(&self, filters: &[SignatoryFilter], exclude: bool) -> SignatoriesSettings
    {
        let directory = match self.publication.signatory_authorities().await
        {
            Ok(directory) => Some(directory),
            Err(e) =>
            {
                warn!("{:#}", e);
                None
            }
        };
        let mut signatories = Vec::with_capacity(filters.len());
        for filter in filters
        {
            let name = directory.as_ref()
                .and_then(|d| d.iter().find(|a| a.id == filter.id()))
                .map(|a| a.name.clone())
                .unwrap_or_default();
            let document_types = match filter
            {
                SignatoryFilter::Types { id, document_types } if !document_types.is_empty() =>
                {
                    let known = self.publication.document_types(id).await.unwrap_or_else(|e| { warn!("{:#}", e); Vec::new() });
                    document_types.iter()
                        .map(|t| NamedItem { name: known.iter().find(|k| &k.id == t).map(|k| k.name.clone()).unwrap_or_default(), id: t.clone() })
                        .collect()
                }
                _ => Vec::new(),
            };
            signatories.push(SignatorySettings { id: filter.id().to_owned(), name, document_types });
        }
        SignatoriesSettings { signatories, exclude }
    }

    pub async fn directory_signatories(&self) -> anyhow::Result<Vec<NamedItem>>
    {
        Ok(self.publication.signatory_authorities().await?.iter().map(|a| NamedItem { id: a.id.clone(), name: a.name.clone() }).collect())
    }

    pub async fn directory_document_types(&self, signatory_id: &str) -> anyhow::Result<Vec<NamedItem>>
    {
        Ok(self.publication.document_types(signatory_id).await?.into_iter().map(|t| NamedItem { id: t.id, name: t.name }).collect())
    }

    /// Правка файла конфигурации: чтение, `edit`, запись. Сохранения по очереди
    async fn edit_file(&self, edit: impl FnOnce(&mut DocumentMut) -> anyhow::Result<()>) -> anyhow::Result<()>
    {
        let _guard = self.save.lock().await;
        let text = match tokio::fs::read_to_string(&self.path).await
        {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(anyhow::Error::from(e).context(format!("Не удалось прочитать {}", self.path.display()))),
        };
        let mut document: DocumentMut = text.parse().with_context(|| format!("Не удалось разобрать {}", self.path.display()))?;
        edit(&mut document)?;
        write_file(&self.path, document.to_string()).await
    }
}

/// `signatories` в секции (`publication` или `checker`): строка id - все виды, `{ id, document_types }` -
/// перечисленные. Перед каждым подписантом комментарий с наименованием (и видов документов). Массив заменяется целиком
fn write_signatories(section: &mut dyn TableLike, filters: &[SignatoryFilter], named: &SignatoriesSettings) -> anyhow::Result<()>
{
    let mut array = Array::new();
    for (filter, named) in filters.iter().zip(&named.signatories)
    {
        let mut value = match filter
        {
            SignatoryFilter::All(id) => Value::from(id.as_str()),
            SignatoryFilter::Types { id, document_types } =>
            {
                let mut table = InlineTable::new();
                table.insert("id", id.as_str().into());
                table.insert("document_types", Value::Array(document_types.iter().map(String::as_str).collect()));
                Value::InlineTable(table)
            }
        };
        let mut comment = format!("\n    # {}", if named.name.is_empty() { "(нет в справочнике)" } else { named.name.as_str() });
        if !named.document_types.is_empty()
        {
            let types: Vec<&str> = named.document_types.iter().map(|t| if t.name.is_empty() { t.id.as_str() } else { t.name.as_str() }).collect();
            comment.push_str(&format!(": {}", types.join(", ")));
        }
        comment.push_str("\n    ");
        value.decor_mut().set_prefix(comment);
        array.push_formatted(value);
    }
    array.set_trailing("\n");
    array.set_trailing_comma(true);
    set(section, "signatories", Value::Array(array));
    Ok(())
}

/// Параметры проверок в документ, значения заменяются на месте (комментарий после значения сохраняется)
fn write_checker(document: &mut DocumentMut, settings: &CheckerSettings) -> anyhow::Result<()>
{
    let checker = table(document.as_table_mut(), "checker")?;
    set(checker, "max_pdf_mb", i64::from(settings.max_pdf_mb).into());
    // до лимита по размеру PDF был лимит по страницам, ключ больше не используется
    checker.remove("max_pages");
    let blank = &settings.blank_page;
    let table_blank = table(checker, "blank_page")?;
    set(table_blank, "ink_threshold", i64::from(blank.ink_threshold).into());
    set(table_blank, "min_ink_ratio", float(blank.min_ink_ratio));
    set(table_blank, "margin_percent", i64::from(blank.margin_percent).into());
    set(table_blank, "mark_max_width_percent", float(blank.mark_max_width_percent));
    set(table_blank, "mark_max_height_percent", float(blank.mark_max_height_percent));
    set(table_blank, "pale_enabled", blank.pale_enabled.into());
    set(table_blank, "pale_threshold", i64::from(blank.pale_threshold).into());
    set(table_blank, "pale_dark_percent", float(blank.pale_dark_percent));
    set(table_blank, "pale_pages_percent", float(blank.pale_pages_percent));
    let title = &settings.title;
    // в inline-таблице `title = { ... }` вложенная таблица тоже inline: обычная `[...]` в ней не записывается
    let title_inline = checker.get("title").is_some_and(Item::is_inline_table);
    let table_title = table(checker, "title")?;
    set(table_title, "enabled", title.enabled.into());
    let [from, to] = title.warning_similarity;
    set(table_title, "warning_similarity", Value::Array(Array::from_iter([float(from), float(to)])));
    set(table_title, "model_second_opinion", title.model_second_opinion.into());
    set(table_title, "model_from_similarity", float(title.model_from_similarity));
    let strings = |items: &[String]| Value::Array(items.iter().map(|s| s.trim()).collect());
    set(table_title, "preamble", strings(&title.preamble));
    set(table_title, "operative", strings(&title.operative));
    set(table_title, "speck_mm", float(title.speck_mm));
    set(table_title, "erase_corners", title.erase_corners.into());
    let stamps = &title.stamps;
    let table_stamps = if title_inline { inline_table(table_title, "stamps")? } else { table(table_title, "stamps")? };
    set(table_stamps, "enabled", stamps.enabled.into());
    set(table_stamps, "min_width_percent", float(stamps.min_width_percent));
    set(table_stamps, "min_height_percent", float(stamps.min_height_percent));
    set(table_stamps, "max_width_percent", float(stamps.max_width_percent));
    set(table_stamps, "max_height_percent", float(stamps.max_height_percent));
    set(table_stamps, "edge_percent", float(stamps.edge_percent));
    set(table_stamps, "side_fill_percent", float(stamps.side_fill_percent));
    set(table_stamps, "min_sides", i64::from(stamps.min_sides).into());
    set(table_stamps, "gap_mm", float(stamps.gap_mm));
    let table_pages = table(checker, "pages")?;
    set(table_pages, "rotation", settings.pages.rotation.into());
    Ok(())
}

/// `[prompts]`: промпт, совпадающий со значением по умолчанию, удаляется из файла - тогда улучшение промпта
/// по умолчанию в новой версии сервиса применится без правки config.toml
fn write_prompts(document: &mut DocumentMut, prompts: &PromptsSettings) -> anyhow::Result<()>
{
    let defaults = PromptsSettings::default();
    let section = table(document.as_table_mut(), "prompts")?;
    let all = [
        ("summary", &prompts.summary, &defaults.summary),
        ("style", &prompts.style, &defaults.style),
        ("ocr_note", &prompts.ocr_note, &defaults.ocr_note),
        ("fragment", &prompts.fragment, &defaults.fragment),
        ("combine", &prompts.combine, &defaults.combine),
        ("from_fragments", &prompts.from_fragments, &defaults.from_fragments),
        ("ocr", &prompts.ocr, &defaults.ocr),
    ];
    for (key, value, default) in all
    {
        if value == default
        {
            section.remove(key);
        }
        else
        {
            set(section, key, value.as_str().into());
        }
    }
    Ok(())
}

/// Таблица `key` в `parent`, создается если нет. Обычная `[a.b]`, inline `{ }` и dotted `a.b.c = ` - все подходят
fn table<'a>(parent: &'a mut dyn TableLike, key: &str) -> anyhow::Result<&'a mut dyn TableLike>
{
    parent.entry(key)
        .or_insert_with(toml_edit::table)
        .as_table_like_mut()
        .with_context(|| format!("`{}` в config.toml не таблица", key))
}

/// Inline-таблица `key` в inline-таблице `parent`, создается если нет
fn inline_table<'a>(parent: &'a mut dyn TableLike, key: &str) -> anyhow::Result<&'a mut dyn TableLike>
{
    parent.entry(key)
        .or_insert_with(|| Item::Value(Value::InlineTable(InlineTable::new())))
        .as_table_like_mut()
        .with_context(|| format!("`{}` в config.toml не таблица", key))
}

fn set(table: &mut dyn TableLike, key: &str, mut value: Value)
{
    match table.get_mut(key)
    {
        Some(item) =>
        {
            if let Some(old) = item.as_value()
            {
                *value.decor_mut() = old.decor().clone();
            }
            *item = Item::Value(value);
        }
        None =>
        {
            table.insert(key, Item::Value(value));
        }
    }
}

/// f32 -> f64 через десятичную запись: `0.0002`, а не `0.00019999999494757503`
fn float(value: f32) -> Value
{
    value.to_string().parse::<f64>().unwrap_or(f64::from(value)).into()
}

/// Запись через временный файл и переименование: при сбое старый файл цел. Файл, смонтированный в контейнер
/// по отдельности, переименовать нельзя - тогда запись на месте
async fn write_file(path: &Path, text: String) -> anyhow::Result<()>
{
    let tmp = path.with_extension("toml.tmp");
    let renamed = async
    {
        tokio::fs::write(&tmp, text.as_bytes()).await?;
        tokio::fs::rename(&tmp, path).await
    }.await;
    if let Err(e) = renamed
    {
        let _ = tokio::fs::remove_file(&tmp).await;
        warn!("Не удалось заменить {} через временный файл ({}), запись на месте", path.display(), e);
        tokio::fs::write(path, text).await.with_context(|| format!("Не удалось записать {}", path.display()))?;
    }
    Ok(())
}

/// Переменные окружения с префиксом перекрывают файл: после перезапуска будут их значения
fn warn_env_overrides(prefix: &str)
{
    for (key, _) in std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
    {
        if key.starts_with(prefix)
        {
            warn!("Переменная окружения {} перекрывает config.toml, после перезапуска будет ее значение", key);
        }
    }
}

#[cfg(test)]
mod tests
{
    use super::*;
    use checker_core::CheckerConfiguration;
    use figment::{Figment, providers::{Format, Toml}};

    #[derive(serde::Deserialize)]
    struct Config
    {
        checker: CheckerConfiguration,
    }

    fn settings() -> CheckerSettings
    {
        let mut settings = CheckerConfiguration::default().settings();
        settings.max_pdf_mb = 500;
        settings.blank_page.min_ink_ratio = 0.0003;
        settings.blank_page.mark_max_width_percent = 7.5;
        settings.blank_page.pale_dark_percent = 10.0;
        settings.blank_page.pale_pages_percent = 50.0;
        settings.title.warning_similarity = [0.7, 0.92];
        settings.title.model_second_opinion = false;
        settings.title.model_from_similarity = 0.6;
        settings.title.preamble = vec!["В соответствии".to_owned(), "Руководствуясь".to_owned()];
        settings.title.operative.push("решил".to_owned());
        settings.title.stamps.min_sides = 4;
        settings.title.stamps.gap_mm = 0.3;
        settings.title.speck_mm = 0.4;
        settings.title.erase_corners = false;
        settings
    }

    #[test]
    fn writes_into_example_config_keeping_comments()
    {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../config.toml")).unwrap();
        let mut document: DocumentMut = text.parse().unwrap();
        write_checker(&mut document, &settings()).unwrap();
        let written = document.to_string();
        assert!(written.contains("# время ночной проверки (местное), проверяется прошедший день"));
        assert!(written.contains("min_ink_ratio = 0.0003\n"), "{written}");
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.checker.settings(), settings());
        // остальное не тронуто
        assert_eq!(config.checker.report_days, CheckerConfiguration::default().report_days);
    }

    #[test]
    fn writes_signatories_with_names()
    {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../config.toml")).unwrap();
        let mut document: DocumentMut = text.parse().unwrap();
        let filters = vec![
            SignatoryFilter::All("225698f1".to_owned()),
            SignatoryFilter::Types { id: "8005d8c9".to_owned(), document_types: vec!["fd5a8766".to_owned()] },
        ];
        let named = SignatoriesSettings { signatories: vec![
            SignatorySettings { id: "225698f1".to_owned(), name: "Президент Российской Федерации".to_owned(), document_types: vec![] },
            SignatorySettings { id: "8005d8c9".to_owned(), name: "Правительство Российской Федерации".to_owned(),
                document_types: vec![NamedItem { id: "fd5a8766".to_owned(), name: "Постановление".to_owned() }] },
        ], exclude: false };
        write_signatories(table(document.as_table_mut(), "publication").unwrap(), &filters, &named).unwrap();
        let written = document.to_string();
        assert!(written.contains("    # Президент Российской Федерации\n    \"225698f1\","), "{written}");
        assert!(written.contains("    # Правительство Российской Федерации: Постановление\n    { id = \"8005d8c9\", document_types = [\"fd5a8766\"] },"), "{written}");
        // остальной файл не тронут
        assert!(written.contains("# время ночной проверки (местное), проверяется прошедший день"));
        #[derive(serde::Deserialize)]
        struct Config { publication: publication_core::PublicationConfiguration }
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.publication.signatories, filters);
    }

    #[test]
    fn replaces_existing_values_and_inline_tables()
    {
        let mut document: DocumentMut = "[checker]\nmax_pdf_mb = 10 # лимит\nmax_pages = 1000\nreport_days = 7\ntitle = { enabled = true }\n".parse().unwrap();
        write_checker(&mut document, &settings()).unwrap();
        let written = document.to_string();
        assert!(written.contains("max_pdf_mb = 500 # лимит"), "{written}");
        assert!(!written.contains("max_pages"), "старый лимит по страницам удален: {written}");
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.checker.settings(), settings());
        assert_eq!(config.checker.report_days, 7);
    }

    #[test]
    fn writes_only_changed_prompts()
    {
        let text = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/../config.toml")).unwrap();
        let mut document: DocumentMut = text.parse().unwrap();
        let mut prompts = PromptsSettings { style: "Пиши полностью, \"без\" сокращений.\nВторая строка".to_owned(), ..PromptsSettings::default() };
        write_prompts(&mut document, &prompts).unwrap();
        let written = document.to_string();
        // закомментированные значения по умолчанию в примере остались, записан только измененный
        assert!(written.contains("# summary = \"Составь краткое содержание"), "{written}");
        assert!(!written.contains("\nsummary = "), "{written}");
        #[derive(serde::Deserialize)]
        struct Config { #[serde(default)] prompts: PromptsSettings }
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.prompts, prompts);

        // вернули по умолчанию - ключ удаляется
        prompts.style = PromptsSettings::default().style;
        write_prompts(&mut document, &prompts).unwrap();
        let written = document.to_string();
        assert!(!written.contains("\nstyle = "), "{written}");
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.prompts, PromptsSettings::default());
    }
}
