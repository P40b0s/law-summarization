use serde::Deserialize;
use figment::{Figment, providers::{Env, Format, Toml}, value::Value};


/// config.toml клиента: рядом с исполняемым файлом (релиз) или в рабочей директории (`flutter run` из `api_client`)
#[derive(Deserialize)]
#[serde(default)]
pub struct Configuration
{
    /// адрес сервера суммаризации, например `http://192.168.0.10:8081`
    pub server_url: String,
}
impl Default for Configuration
{
    fn default() -> Self
    {
        Self { server_url: "http://127.0.0.1:8081".to_owned() }
    }
}

impl Configuration
{
    /// Читает `config.toml` рядом с исполняемым файлом, затем `./config.toml` из рабочей директории (переопределяет),
    /// затем переменные `APP_*` (`APP_SERVER_URL`).
    /// Вместе с конфигурацией возвращаются предупреждения о неизвестных ключах
    pub fn new() -> anyhow::Result<(Self, Vec<String>)>
    {
        // file_exact: Toml::file ищет и в родительских директориях - подхватывал config.toml сервера из корня репозитория.
        // file_exact на отсутствующий файл дает ошибку, поэтому подключаются только существующие
        let exe_config = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent).map(|dir| dir.join("config.toml"));
        let figment = exe_config.into_iter()
            .chain(std::iter::once(std::path::PathBuf::from("config.toml")))
            .filter(|path| path.is_file())
            .fold(Figment::new(), |figment, path| figment.merge(Toml::file_exact(path)))
            .merge(Env::prefixed("APP_"));
        let configuration: Self = figment.extract()?;
        let mut warnings = Vec::new();
        let value: Value = figment.extract()?;
        let _ = serde_ignored::deserialize(&value, |path| warnings.push(format!("Неизвестный параметр конфигурации `{path}`, он не используется")))
            .map(|_: Self| ());
        let url = configuration.server_url.trim();
        if !(url.starts_with("http://") || url.starts_with("https://")) || reqwest::Url::parse(url).is_err()
        {
            anyhow::bail!("server_url: неверный адрес сервера `{url}`, ожидается вида http://127.0.0.1:8081");
        }
        Ok((configuration, warnings))
    }

    /// Базовый адрес API сервера
    /// Адрес сервера без завершающего `/`, к нему добавляются пути из [`shared::routes`]
    pub fn base_url(&self) -> String
    {
        self.server_url.trim().trim_end_matches('/').to_owned()
    }
}

#[cfg(test)]
mod tests
{
    use super::*;

    #[test]
    fn loads_without_config_files()
    {
        let result = Configuration::new();
        assert!(result.is_ok(), "{:?}", result.err());
    }

    #[test]
    fn base_url()
    {
        let configuration = Configuration { server_url: " http://10.0.0.1:8081/ ".to_owned() };
        assert_eq!(configuration.base_url(), "http://10.0.0.1:8081");
        assert_eq!(Configuration::default().base_url(), "http://127.0.0.1:8081");
    }
}
