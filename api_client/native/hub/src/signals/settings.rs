//! Сигналы окна «Подписанты»: кто суммаризируется, справочники портала для выбора
use rinf::{DartSignal, RustSignal, SignalPiece};
use serde::{Deserialize, Serialize};

/// `checks` - подписанты проверок (пусто - все документы дня), иначе суммаризации
#[derive(Deserialize, DartSignal)]
pub struct SignatoriesRequest
{
    pub checks: bool,
}

/// Текущие подписанты: ответ на запрос и на сохранение (`saved`)
#[derive(Serialize, RustSignal)]
pub struct SignatoriesResponse
{
    pub checks: bool,
    pub signatories: Vec<Signatory>,
    /// ответ на сохранение: применены, записаны в config.toml, запущена проверка за прошедшие дни
    pub saved: bool,
}

/// Сохранение, ответ [`SignatoriesResponse`] с `saved`, отказ - ошибка
#[derive(Deserialize, DartSignal)]
pub struct SaveSignatoriesRequest
{
    pub checks: bool,
    pub signatories: Vec<Signatory>,
}

/// Справочник подписантов портала (~4000), федеральные сверху
#[derive(Deserialize, DartSignal)]
pub struct SignatoryDirectoryRequest {}

#[derive(Serialize, RustSignal)]
pub struct SignatoryDirectoryResponse
{
    pub items: Vec<NamedItem>,
}

/// Виды документов подписанта
#[derive(Deserialize, DartSignal)]
pub struct DocumentTypesRequest
{
    pub signatory_id: String,
}

#[derive(Serialize, RustSignal)]
pub struct DocumentTypesResponse
{
    pub signatory_id: String,
    pub items: Vec<NamedItem>,
}

/// Подписант: пустой `document_types` - все виды документов
#[derive(Serialize, Deserialize, SignalPiece)]
pub struct Signatory
{
    pub id: String,
    pub name: String,
    pub document_types: Vec<NamedItem>,
}
impl From<shared::SignatorySettings> for Signatory
{
    fn from(v: shared::SignatorySettings) -> Self
    {
        Self { id: v.id, name: v.name, document_types: v.document_types.into_iter().map(Into::into).collect() }
    }
}
impl From<Signatory> for shared::SignatorySettings
{
    fn from(v: Signatory) -> Self
    {
        Self { id: v.id, name: v.name, document_types: v.document_types.into_iter().map(Into::into).collect() }
    }
}

#[derive(Serialize, Deserialize, SignalPiece)]
pub struct NamedItem
{
    pub id: String,
    pub name: String,
}
impl From<shared::NamedItem> for NamedItem
{
    fn from(v: shared::NamedItem) -> Self
    {
        Self { id: v.id, name: v.name }
    }
}
impl From<NamedItem> for shared::NamedItem
{
    fn from(v: NamedItem) -> Self
    {
        Self { id: v.id, name: v.name }
    }
}
