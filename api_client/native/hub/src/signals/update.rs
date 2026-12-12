//! Автообновление клиента ([`crate::updater`])
use rinf::{DartSignal, RustSignal};
use serde::{Deserialize, Serialize};

/// Новая версия скачана и применится после перезапуска (кнопкой или при следующем запуске клиента)
#[derive(Serialize, RustSignal)]
pub struct UpdateReady
{
    pub current_version: String,
    pub version: String,
    /// описание релиза (`vpk pack --releaseNotes`), markdown, может быть пустым
    pub notes: String,
}

/// Перезапустить клиент с установкой скачанного обновления
#[derive(Deserialize, DartSignal)]
pub struct ApplyUpdateRequest {}
