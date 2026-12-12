use std::path::{Path, PathBuf};
use anyhow::Context;
use serde::Deserialize;
use figment::{Figment, providers::{Env, Format, Toml}, value::Value};
use toml_edit::{DocumentMut, Item, TableLike};


/// config.toml клиента, см. [`config_files`]
#[derive(Deserialize)]
#[serde(default)]
pub struct Configuration
{
    /// адрес сервера суммаризации, например `http://192.168.0.10:8081`
    pub server_url: String,
    /// настройки интерфейса (`[ui]`), меняются из клиента и записываются обратно в файл ([`save_ui`])
    pub ui: UiConfiguration,
    pub update: UpdateConfiguration,
}
impl Default for Configuration
{
    fn default() -> Self
    {
        Self { server_url: "http://127.0.0.1:8081".to_owned(), ui: UiConfiguration::default(), update: UpdateConfiguration::default() }
    }
}

/// `[update]` - автообновление ([`crate::updater`]), только у клиента, установленного через Velopack
#[derive(Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(default)]
pub struct UpdateConfiguration
{
    /// период проверки обновлений на сервере, мин; 0 - не проверять
    pub check_period_min: u64,
}
impl Default for UpdateConfiguration
{
    fn default() -> Self
    {
        Self { check_period_min: crate::updater::DEFAULT_CHECK_PERIOD_MIN }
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

/// Файлы конфигурации по возрастанию приоритета
struct ConfigFiles
{
    paths: Vec<PathBuf>,
    /// клиент установлен через Velopack: изменения всегда пишутся в последний файл, даже если его еще нет
    installed: bool,
}

/// `--packId` из `vpk pack` (release.yml): имя каталога установки и каталога настроек в `%APPDATA%`
const PACK_ID: &str = "LawClient";

/// - установленный клиент (исполняемый файл в `<корень>\current\`, в корне - `Update.exe`):
///   `current\config.toml` из пакета релиза (адрес сервера по умолчанию; `current` заменяется при обновлении целиком),
///   затем `<корень>\config.toml`, затем `%APPDATA%\LawClient\config.toml` - настройки пользователя.
///   Корень установки не годится для записи: обновление его не трогает, но повторный запуск Setup.exe
///   (переустановка/восстановление) пересоздает каталог установки целиком. `%APPDATA%` не трогают ни обновление,
///   ни переустановка, ни удаление. `<корень>\config.toml` только читается - там настройки старых версий.
///   Portable (`.portable` в корне) пишет в корень: настройки переносятся вместе с папкой.
///   `./config.toml` не читается: рабочая директория установленного клиента - `current`;
/// - иначе: рядом с исполняемым файлом, затем `./config.toml` (`flutter run` из `api_client`)
fn config_files() -> ConfigFiles
{
    let exe_dir = std::env::current_exe().ok().and_then(|exe| exe.parent().map(Path::to_path_buf));
    let root = exe_dir.as_deref().and_then(Path::parent).filter(|root| root.join("Update.exe").is_file());
    let mut paths: Vec<PathBuf> = exe_dir.as_deref().map(|dir| dir.join("config.toml")).into_iter().collect();
    match root
    {
        None => paths.push(PathBuf::from("config.toml")),
        Some(root) =>
        {
            paths.push(root.join("config.toml"));
            if !root.join(".portable").exists()
            {
                paths.extend(std::env::var_os("APPDATA").map(|dir| PathBuf::from(dir).join(PACK_ID).join("config.toml")));
            }
        },
    }
    ConfigFiles { paths, installed: root.is_some() }
}

/// Куда записывать: установленный клиент - всегда в последний файл (`%APPDATA%`, у portable - корень): файл
/// с одной секцией `[ui]` дополняет конфигурацию из пакета. Иначе существующий файл с наибольшим приоритетом
/// (иначе запись перекрылась бы при чтении), если файлов нет - новый рядом с исполняемым файлом
fn writable_path() -> PathBuf
{
    let ConfigFiles { mut paths, installed } = config_files();
    let index = if installed { paths.len() - 1 } else { paths.iter().rposition(|path| path.is_file()).unwrap_or(0) };
    paths.swap_remove(index)
}

/// Записывает секцию `[ui]` в config.toml клиента через `toml_edit`: остальные параметры и комментарии сохраняются.
/// Вызывается из актора по очереди, одновременных записей нет
pub async fn save_ui(ui: UiConfiguration) -> anyhow::Result<()>
{
    edit_file(|document| write_ui(document, ui)).await.map(|_| ())
}

/// Записывает `server_url` в config.toml клиента (у установленного - в `%APPDATA%\LawClient\`, сохраняется при обновлении).
/// Адрес проверяется, применяется после перезапуска клиента. Возвращает файл, в который записан адрес
pub async fn save_server_url(url: &str) -> anyhow::Result<PathBuf>
{
    let url = validate_server_url(url)?;
    edit_file(|document|
    {
        set(document.as_table_mut(), "server_url", url.into());
        Ok(())
    }).await
}

/// Файл, в который записываются изменения из клиента ([`writable_path`])
pub fn writable_file() -> PathBuf
{
    writable_path()
}

/// Изменение config.toml клиента через `toml_edit`: остальные параметры и комментарии сохраняются
async fn edit_file(edit: impl FnOnce(&mut DocumentMut) -> anyhow::Result<()>) -> anyhow::Result<PathBuf>
{
    let path = writable_path();
    if let Some(dir) = path.parent().filter(|dir| !dir.as_os_str().is_empty())
    {
        // %APPDATA%\LawClient\ при первой записи еще нет
        tokio::fs::create_dir_all(dir).await.with_context(|| format!("Не удалось создать {}", dir.display()))?;
    }
    let text = match tokio::fs::read_to_string(&path).await
    {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(anyhow::Error::from(e).context(format!("Не удалось прочитать {}", path.display()))),
    };
    let mut document: DocumentMut = text.parse().with_context(|| format!("Не удалось разобрать {}", path.display()))?;
    edit(&mut document)?;
    tokio::fs::write(&path, document.to_string()).await.with_context(|| format!("Не удалось записать {}", path.display()))?;
    Ok(path)
}

/// Адрес сервера без пробелов по краям или ошибка: `http(s)://хост[:порт]`
pub fn validate_server_url(url: &str) -> anyhow::Result<&str>
{
    let url = url.trim();
    if !(url.starts_with("http://") || url.starts_with("https://")) || reqwest::Url::parse(url).is_err()
    {
        anyhow::bail!("server_url: неверный адрес сервера `{url}`, ожидается вида http://127.0.0.1:8081");
    }
    Ok(url)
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
    /// Читает файлы [`config_files`] (следующий переопределяет предыдущий), затем переменные `APP_*` (`APP_SERVER_URL`).
    /// Вместе с конфигурацией возвращаются предупреждения о неизвестных ключах
    pub fn new() -> anyhow::Result<(Self, Vec<String>)>
    {
        let figment = Self::figment();
        let configuration: Self = figment.extract()?;
        let mut warnings = Vec::new();
        let value: Value = figment.extract()?;
        let _ = serde_ignored::deserialize(&value, |path| warnings.push(format!("Неизвестный параметр конфигурации `{path}`, он не используется")))
            .map(|_: Self| ());
        validate_server_url(&configuration.server_url)?;
        Ok((configuration, warnings))
    }

    /// Файлы [`config_files`] и переменные `APP_*`
    fn figment() -> Figment
    {
        // file_exact: Toml::file ищет и в родительских директориях - подхватывал config.toml сервера из корня репозитория.
        // file_exact на отсутствующий файл дает ошибку, поэтому подключаются только существующие
        config_files().paths.into_iter()
            .filter(|path| path.is_file())
            .fold(Figment::new(), |figment, path| figment.merge(Toml::file_exact(path)))
            .merge(Env::prefixed("APP_"))
    }

    /// `server_url` из файлов и переменных окружения без проверки: показывается в настройках, в том числе когда
    /// конфигурация не загрузилась из-за неверного адреса (его можно исправить из клиента).
    /// `env_override` - задан `APP_SERVER_URL`: он перекрывает адрес из файла
    pub fn raw_server_url() -> (String, bool)
    {
        #[derive(Deserialize, Default)]
        #[serde(default)]
        struct Url { server_url: Option<String> }
        let env_override = std::env::var_os("APP_SERVER_URL").is_some();
        let url = Self::figment().extract::<Url>().ok().and_then(|u| u.server_url)
            .unwrap_or_else(|| Configuration::default().server_url);
        (url, env_override)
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
    fn validates_server_url()
    {
        assert_eq!(validate_server_url(" http://10.0.0.2:8081 ").unwrap(), "http://10.0.0.2:8081");
        assert!(validate_server_url("https://host").is_ok());
        assert!(validate_server_url("10.0.0.2:8081").is_err());
        assert!(validate_server_url("http://").is_err());
        assert!(validate_server_url("").is_err());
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
