//! Подбираемые параметры проверок: чтение, применение без перезапуска и сохранение в config.toml.
//! Файл правится через `toml_edit`: комментарии и остальные параметры остаются как были

use std::{path::{Path, PathBuf}, sync::Arc};

use anyhow::Context;
use checker_core::CheckerService;
use publication_core::PortalService;
use shared::CheckerSettings;
use toml_edit::{Array, DocumentMut, Item, TableLike, Value};
use tracing::{info, warn};

use crate::{adapters::RecognizedPages, configuration};

pub struct SettingsService
{
    checker: Arc<CheckerService<PortalService, RecognizedPages>>,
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
    pub fn new(checker: Arc<CheckerService<PortalService, RecognizedPages>>) -> Self
    {
        Self { checker, path: configuration::writable_file(), save: tokio::sync::Mutex::new(()) }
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
        let _guard = self.save.lock().await;
        let text = match tokio::fs::read_to_string(&self.path).await
        {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(anyhow::Error::from(e).context(format!("Не удалось прочитать {}", self.path.display())).into()),
        };
        let mut document: DocumentMut = text.parse().with_context(|| format!("Не удалось разобрать {}", self.path.display()))?;
        write_checker(&mut document, &settings)?;
        write_file(&self.path, document.to_string()).await?;
        self.checker.set_settings(settings);
        info!("Параметры проверок сохранены в {}", self.path.display());
        warn_env_overrides();
        Ok(settings)
    }
}

/// Параметры проверок в документ, значения заменяются на месте (комментарий после значения сохраняется)
fn write_checker(document: &mut DocumentMut, settings: &CheckerSettings) -> anyhow::Result<()>
{
    let checker = table(document.as_table_mut(), "checker")?;
    set(checker, "max_pages", i64::from(settings.max_pages).into());
    let blank = &settings.blank_page;
    let table_blank = table(checker, "blank_page")?;
    set(table_blank, "ink_threshold", i64::from(blank.ink_threshold).into());
    set(table_blank, "min_ink_ratio", float(blank.min_ink_ratio));
    set(table_blank, "margin_percent", i64::from(blank.margin_percent).into());
    set(table_blank, "mark_max_width_percent", float(blank.mark_max_width_percent));
    set(table_blank, "mark_max_height_percent", float(blank.mark_max_height_percent));
    let title = &settings.title;
    let table_title = table(checker, "title")?;
    set(table_title, "enabled", title.enabled.into());
    let [from, to] = title.warning_similarity;
    set(table_title, "warning_similarity", Value::Array(Array::from_iter([float(from), float(to)])));
    set(table_title, "model_second_opinion", title.model_second_opinion.into());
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

/// Переменные `APP_CHECKER__*` перекрывают файл: после перезапуска будут их значения
fn warn_env_overrides()
{
    for (key, _) in std::env::vars_os().filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
    {
        if key.starts_with("APP_CHECKER__")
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
        settings.max_pages = 500;
        settings.blank_page.min_ink_ratio = 0.0003;
        settings.blank_page.mark_max_width_percent = 7.5;
        settings.title.warning_similarity = [0.7, 0.92];
        settings.title.model_second_opinion = false;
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
    fn replaces_existing_values_and_inline_tables()
    {
        let mut document: DocumentMut = "[checker]\nmax_pages = 10 # лимит\nreport_days = 7\ntitle = { enabled = true }\n".parse().unwrap();
        write_checker(&mut document, &settings()).unwrap();
        let written = document.to_string();
        assert!(written.contains("max_pages = 500 # лимит"), "{written}");
        let config: Config = Figment::new().merge(Toml::string(&written)).extract().unwrap();
        assert_eq!(config.checker.settings(), settings());
        assert_eq!(config.checker.report_days, 7);
    }
}
