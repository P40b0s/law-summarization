use std::net::{IpAddr, Ipv4Addr, SocketAddr};

use figment::{Figment, providers::{Env, Format, Toml}, value::Value};
use serde::Deserialize;
use ai_core::AiConfiguration;
use checker_core::CheckerConfiguration;
use publication_core::PublicationConfiguration;
use summarization_core::{CoreConfiguration, configuration::{OcrConfiguration, ProcessingConfiguration, PromptsConfiguration, StorageConfiguration}};

/// config.toml сервера. `[ai]` и `[publication]` - общие сервисы, `[processing]`, `[storage]`, `[ocr]` и `[prompts]` -
/// суммаризация (`[ocr]` - распознавание страниц и для проверок),
/// `[checker]` - проверки документов (отчеты хранятся в той же базе `storage.database`)
#[derive(Deserialize)]
pub struct Configuration
{
    #[serde(default)]
    pub server: ServerConfiguration,
    pub ai: AiConfiguration,
    pub publication: PublicationConfiguration,
    #[serde(default)]
    pub processing: ProcessingConfiguration,
    #[serde(default)]
    pub storage: StorageConfiguration,
    #[serde(default)]
    pub ocr: OcrConfiguration,
    #[serde(default)]
    pub prompts: PromptsConfiguration,
    #[serde(default)]
    pub checker: CheckerConfiguration,
    #[serde(default)]
    pub gpu: GpuConfiguration,
    #[serde(default)]
    pub client: ClientConfiguration,
}

/// `[client]` - раздача обновлений клиента
#[derive(Deserialize)]
#[serde(default)]
pub struct ClientConfiguration
{
    /// каталог релизов клиента (вывод `vpk pack`), раздается по `/client/updates/`;
    /// относительный путь - от рабочей директории. Нет каталога - клиенты не находят обновлений (404)
    pub releases_dir: std::path::PathBuf,
}
impl Default for ClientConfiguration
{
    fn default() -> Self
    {
        Self { releases_dir: "client_releases".into() }
    }
}

/// `[gpu]` - метрики видеокарт машины с моделью
#[derive(Deserialize, Default)]
#[serde(default)]
pub struct GpuConfiguration
{
    /// адрес метрик nvidia_gpu_exporter (`http://<хост>:9835/metrics`), без адреса метрики не собираются
    pub metrics_url: Option<String>,
}

/// `[server]` - HTTP API
#[derive(Deserialize)]
#[serde(default)]
pub struct ServerConfiguration
{
    /// адрес, на котором слушает API, 0.0.0.0 - все интерфейсы
    pub host: IpAddr,
    pub port: u16,
}
impl Default for ServerConfiguration
{
    fn default() -> Self
    {
        Self
        {
            host: IpAddr::V4(Ipv4Addr::UNSPECIFIED),
            port: 8081,
        }
    }
}

/// файлы конфигурации в порядке чтения, следующий перекрывает предыдущий
const LOCAL_FILE: &str = "config.toml";
const GLOBAL_FILE: &str = "/config/config.toml";

/// Файл для сохранения параметров из клиента: `/config/config.toml`, если есть (он читается последним
/// и перекрывает локальный), иначе `./config.toml`
pub fn writable_file() -> std::path::PathBuf
{
    let global = std::path::Path::new(GLOBAL_FILE);
    if global.exists() { global.to_owned() } else { LOCAL_FILE.into() }
}

impl Configuration
{
    /// Читает `./config.toml`, затем `/config/config.toml`, затем переменные `APP_*`
    /// (`APP_SERVER__PORT=8082`, `APP_AI__MODEL=qwen3.6`). Неизвестные ключи - предупреждение, неверные значения - ошибка
    pub fn new() -> anyhow::Result<Self>
    {
        let figment = Figment::new()
            .merge(Toml::file_exact(LOCAL_FILE))  // file_exact: без поиска в родительских директориях
            .merge(Toml::file(GLOBAL_FILE))
            .merge(Env::prefixed("APP_").split("__"));
        let configuration: Self = figment.extract()?;
        // второй проход по тем же данным только чтобы найти опечатки в ключах, ошибки уже проверены выше
        let value: Value = figment.extract()?;
        let _ = serde_ignored::deserialize(&value, |path| tracing::warn!("Неизвестный параметр конфигурации `{path}`, он не используется"))
            .map(|_: Self| ());
        let errors = configuration.validate();
        if !errors.is_empty()
        {
            anyhow::bail!("Ошибки в конфигурации:\n  - {}", errors.join("\n  - "));
        }
        Ok(configuration)
    }

    fn validate(&self) -> Vec<String>
    {
        // ai проверяется в core()
        let mut errors = self.core().validate();
        self.publication.validate(&mut errors);
        self.checker.validate(&mut errors);
        if self.gpu.metrics_url.as_ref().is_some_and(|u| !u.starts_with("http://") && !u.starts_with("https://"))
        {
            errors.push("gpu.metrics_url должен начинаться с http:// или https://".to_owned());
        }
        errors
    }

    pub fn address(&self) -> SocketAddr
    {
        SocketAddr::new(self.server.host, self.server.port)
    }

    /// Настройки суммаризации
    pub fn core(&self) -> CoreConfiguration
    {
        CoreConfiguration
        {
            ai: self.ai.clone(),
            processing: self.processing.clone(),
            storage: self.storage.clone(),
            ocr: self.ocr.clone(),
            prompts: self.prompts.clone(),
        }
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[test]
    fn example_config_is_valid()
    {
        let figment = Figment::new().merge(Toml::file(concat!(env!("CARGO_MANIFEST_DIR"), "/../config.toml")));
        let configuration: Configuration = figment.extract().unwrap();
        assert!(configuration.validate().is_empty(), "{:?}", configuration.validate());
        let value: Value = figment.extract().unwrap();
        let mut unknown = Vec::new();
        let _: Configuration = serde_ignored::deserialize(&value, |path| unknown.push(path.to_string())).unwrap();
        assert!(unknown.is_empty(), "неизвестные ключи в config.toml: {unknown:?}");
    }

    #[test]
    fn unknown_keys_are_reported()
    {
        let value: Value = Figment::new().merge(Toml::string(r#"
            server_port = 8081
            [ai]
            model = "qwen"
            check_period = 5
            [publication]
            signatories = ["x"]
        "#)).extract().unwrap();
        let mut unknown = Vec::new();
        let _: Configuration = serde_ignored::deserialize(&value, |path| unknown.push(path.to_string())).unwrap();
        unknown.sort();
        assert_eq!(unknown, ["ai.check_period", "server_port"]);
    }
}
