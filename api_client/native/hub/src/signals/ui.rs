//! Настройки клиента: интерфейс (`[ui]`) и адрес сервера хранятся в config.toml клиента (у каждого клиента свои), не на сервере
use rinf::{DartSignal, RustSignal, SignalPiece};
use serde::{Deserialize, Serialize};
use crate::configuration::{DocumentsSortField, ThemeKind, UiConfiguration};

/// Настройки из config.toml, отправляются при запуске
#[derive(Serialize, RustSignal)]
pub struct UiSettingsLoaded
{
    pub settings: UiSettings,
}

/// Изменение из клиента: записывается в config.toml, ошибка записи - [`super::ErrorSignal`]
#[derive(Deserialize, DartSignal)]
pub struct SaveUiSettingsRequest
{
    pub settings: UiSettings,
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub struct UiSettings
{
    pub documents_sort: DocumentsSort,
    pub sort_descending: bool,
    pub theme: UiTheme,
}

// enum'ы объявлены явно: `rinf gen` не видит типы, созданные макросом

#[derive(Serialize, Deserialize, SignalPiece)]
pub enum DocumentsSort { None, Authority, Date }

#[derive(Serialize, Deserialize, SignalPiece)]
pub enum UiTheme { Light, Dark }

impl From<UiConfiguration> for UiSettings
{
    fn from(v: UiConfiguration) -> Self
    {
        Self
        {
            documents_sort: match v.documents_sort
            {
                DocumentsSortField::None => DocumentsSort::None,
                DocumentsSortField::Authority => DocumentsSort::Authority,
                DocumentsSortField::Date => DocumentsSort::Date,
            },
            sort_descending: v.sort_descending,
            theme: match v.theme
            {
                ThemeKind::Light => UiTheme::Light,
                ThemeKind::Dark => UiTheme::Dark,
            },
        }
    }
}
impl From<UiSettings> for UiConfiguration
{
    fn from(v: UiSettings) -> Self
    {
        Self
        {
            documents_sort: match v.documents_sort
            {
                DocumentsSort::None => DocumentsSortField::None,
                DocumentsSort::Authority => DocumentsSortField::Authority,
                DocumentsSort::Date => DocumentsSortField::Date,
            },
            sort_descending: v.sort_descending,
            theme: match v.theme
            {
                UiTheme::Light => ThemeKind::Light,
                UiTheme::Dark => ThemeKind::Dark,
            },
        }
    }
}

/// Запрос адреса сервера для вкладки настроек «Подключение»
#[derive(Deserialize, DartSignal)]
pub struct ConnectionSettingsRequest {}

/// Адрес сервера из config.toml клиента (и после сохранения - `saved`)
#[derive(Serialize, RustSignal)]
pub struct ConnectionSettings
{
    pub server_url: String,
    /// файл, в который записывается адрес
    pub config_path: String,
    /// задана переменная `APP_SERVER_URL`: она перекрывает адрес из файла
    pub env_override: bool,
    /// ответ на сохранение: адрес применится после перезапуска
    pub saved: bool,
}

/// Сохранение адреса сервера в config.toml клиента, неверный адрес - [`super::ErrorSignal`]
#[derive(Deserialize, DartSignal)]
pub struct SaveServerUrlRequest
{
    pub server_url: String,
}

/// Перезапуск клиента: новый процесс с теми же аргументами, текущий завершается
#[derive(Deserialize, DartSignal)]
pub struct RestartRequest {}
