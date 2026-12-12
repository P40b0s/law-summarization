use std::path::PathBuf;
use anyhow::Context;
use serde::Deserialize;
use figment::{Figment, providers::{Env, Format, Toml}, value::Value};
use toml_edit::{DocumentMut, Item, TableLike};


/// config.toml клиента: рядом с исполняемым файлом (релиз) или в рабочей директории (`flutter run` из `api_client`)
#[derive(Deserialize)]
#[serde(default)]
pub struct Configuration
{
    /// адрес сервера суммаризации, например `http://192.168.0.10:8081`
    pub server_url: String,
    /// настройки интерфейса (`[ui]`), меняются из клиента и записываются обратно в файл ([`save_ui`])
    pub ui: UiConfiguration,
}
impl Default for Configuration
{
    fn default() -> Self
    {
        Self { server_url: "http://127.0.0.1:8081".to_owned(), ui: UiConfiguration::default() }
    }
}

/// Секция `[ui]`: у каждого клиента своя, поэтому хранится локально, а не на сервере
#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct UiConfiguration
{
    /// сортировка списка документов на вкладке «Суммаризация»
    pub documents_sort: DocumentsSortField,
    /// по убыванию
    pub sort_descending: bool,
    pub theme: ThemeKind,
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum DocumentsSortField
{
    /// в порядке, в котором список отдал сервер
    #[default]
    None,
    /// по принявшему органу из реквизитов документа
    Authority,
    /// по дате документа из реквизитов («от ДД.ММ.ГГГГ»)
    Date,
}
impl DocumentsSortField
{
    fn as_str(self) -> &'static str
    {
        match self
        {
            Self::None => "none",
            Self::Authority => "authority",
            Self::Date => "date",
        }
    }
}

#[derive(Deserialize, Default, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "snake_case")]
pub enum ThemeKind
{
    #[default]
    Light,
    Dark,
}
impl ThemeKind
{
    fn as_str(self) -> &'static str
    {
        match self
        {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

/// Файлы конфигурации по возрастанию приоритета: рядом с исполняемым файлом, затем `./config.toml`
fn config_paths() -> impl Iterator<Item = PathBuf>
{
    let exe_config = std::env::current_exe().ok().as_deref().and_then(std::path::Path::parent).map(|dir| dir.join("config.toml"));
    exe_config.into_iter().chain(std::iter::once(PathBuf::from("config.toml")))
}

/// Куда записывать: существующий файл с наибольшим приоритетом (иначе запись перекрылась бы при чтении),
/// если файлов нет - новый рядом с исполняемым файлом
fn writable_path() -> PathBuf
{
    let mut paths: Vec<PathBuf> = config_paths().collect();
    match paths.iter().rposition(|path| path.is_file())
    {
        Some(i) => paths.swap_remove(i),
        None => paths.swap_remove(0),
    }
}

/// Записывает секцию `[ui]` в config.toml клиента через `toml_edit`: остальные параметры и комментарии сохраняются.
/// Вызывается из актора по очереди, одновременных записей нет
pub async fn save_ui(ui: UiConfiguration) -> anyhow::Result<()>
{
    let path = writable_path();
    let text = match tokio::fs::read_to_string(&path).await
    {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(anyhow::Error::from(e).context(format!("Не удалось прочитать {}", path.display()))),
    };
    let mut document: DocumentMut = text.parse().with_context(|| format!("Не удалось разобрать {}", path.display()))?;
    write_ui(&mut document, ui)?;
    tokio::fs::write(&path, document.to_string()).await.with_context(|| format!("Не удалось записать {}", path.display()))
}

fn write_ui(document: &mut DocumentMut, ui: UiConfiguration) -> anyhow::Result<()>
{
    let section = document.entry("ui").or_insert_with(toml_edit::table).as_table_like_mut()
        .context("`ui` в config.toml клиента должен быть таблицей")?;
    set(section, "documents_sort", ui.documents_sort.as_str().into());
    set(section, "sort_descending", ui.sort_descending.into());
    set(section, "theme", ui.theme.as_str().into());
    Ok(())
}

/// Значение ключа с сохранением комментария рядом с ним
fn set(section: &mut dyn TableLike, key: &str, mut value: toml_edit::Value)
{
    if let Some(old) = section.get(key).and_then(Item::as_value)
    {
        *value.decor_mut() = old.decor().clone();
    }
    section.insert(key, Item::Value(value));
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
        let figment = config_paths()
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
#[allow(clippy::unwrap_used)]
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
        let configuration = Configuration { server_url: " http://10.0.0.1:8081/ ".to_owned(), ..Configuration::default() };
        assert_eq!(configuration.base_url(), "http://10.0.0.1:8081");
        assert_eq!(Configuration::default().base_url(), "http://127.0.0.1:8081");
    }

    #[test]
    fn reads_ui_section()
    {
        let figment = Figment::new().merge(Toml::string("[ui]\ndocuments_sort = \"authority\"\nsort_descending = true\ntheme = \"dark\"\n"));
        let configuration: Configuration = figment.extract().unwrap();
        assert_eq!(configuration.ui, UiConfiguration { documents_sort: DocumentsSortField::Authority, sort_descending: true, theme: ThemeKind::Dark });
        let configuration: Configuration = Figment::new().merge(Toml::string("server_url = \"http://1.2.3.4:8081\"")).extract().unwrap();
        assert_eq!(configuration.ui, UiConfiguration::default());
    }

    #[test]
    fn writes_ui_keeping_comments()
    {
        let mut document: DocumentMut = "# адрес\nserver_url = \"http://1.2.3.4:8081\"\n\n[ui]\ntheme = \"light\" # тема\n".parse().unwrap();
        let ui = UiConfiguration { documents_sort: DocumentsSortField::Date, sort_descending: true, theme: ThemeKind::Dark };
        write_ui(&mut document, ui).unwrap();
        let text = document.to_string();
        assert!(text.contains("# адрес\nserver_url = \"http://1.2.3.4:8081\""), "{text}");
        assert!(text.contains("theme = \"dark\" # тема"), "{text}");
        let configuration: Configuration = Figment::new().merge(Toml::string(&text)).extract().unwrap();
        assert_eq!(configuration.ui, ui);

        let mut empty = DocumentMut::new();
        write_ui(&mut empty, ui).unwrap();
        let configuration: Configuration = Figment::new().merge(Toml::string(&empty.to_string())).extract().unwrap();
        assert_eq!(configuration.ui, ui);
    }
}
