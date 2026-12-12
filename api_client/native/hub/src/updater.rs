//! Автообновление клиента через Velopack: релизы раздает сервер суммаризации по [`shared::routes::CLIENT_UPDATES`]
//! (каталог `client.releases_dir`, вывод `vpk pack`).
//!
//! Клиент установлен для пользователя в `%LOCALAPPDATA%\<id>\` (без UAC): `Update.exe`, `current\` - текущая версия.
//! Обновление скачивается в фоне, применяет его `Update.exe` после выхода клиента: заменяет `current\` и перезапускает.
//! Не установленный клиент (`flutter run`, сборка без `vpk`) не обновляется.
//!
//! Хуки установки/удаления (`--veloapp-*`) обрабатывает раннер (`windows/runner/main.cpp`): hub в этот момент
//! еще не загружен, а окно Flutter создавать нельзя

use std::{sync::Arc, time::Duration};
use rinf::{DartSignal, RustSignal};
use tokio::task::spawn_blocking;
use velopack::{UpdateCheck, UpdateInfo, UpdateManager, VelopackApp, sources::HttpSource};
use crate::{configuration::Configuration, signals::{ApplyUpdateRequest, ErrorSeverity, ErrorSignal, UpdateReady}};

/// Запускается первым: если в прошлый раз обновление скачано, но не применено (пользователь не перезапустил клиент),
/// процесс завершается и `Update.exe` применяет его и запускает новую версию. Еще удаляет старые пакеты
pub fn startup()
{
    VelopackApp::build().run();
}

/// Проверяет обновления при запуске и каждые `update.check_period_min`, скачанное - [`UpdateReady`] в Dart,
/// по [`ApplyUpdateRequest`] клиент завершается и обновляется
pub async fn run(cfg: Arc<Configuration>)
{
    let Some(period) = cfg.update.check_period() else
    {
        tracing::info!("Проверка обновлений отключена (update.check_period_min = 0)");
        return;
    };
    // адрес каталога с завершающим `/`: HttpSource присоединяет имена файлов через Url::join
    let source = HttpSource::new(format!("{}{}/", cfg.base_url(), shared::routes::CLIENT_UPDATES));
    let manager = match UpdateManager::new(source, None, None)
    {
        Ok(manager) => manager,
        Err(velopack::Error::NotInstalled(reason)) =>
        {
            tracing::info!("Клиент не установлен через Velopack, обновления отключены: {reason}");
            return;
        },
        Err(e) =>
        {
            tracing::warn!("Обновления отключены: {e}");
            return;
        },
    };
    let apply_requests = ApplyUpdateRequest::get_dart_signal_receiver();
    let mut interval = tokio::time::interval(period);
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    // скачанное обновление, ждет перезапуска
    let mut ready: Option<UpdateInfo> = None;
    loop
    {
        tokio::select!
        {
            _ = interval.tick() =>
            {
                if let Some(update) = check_and_download(&manager, ready.as_ref()).await
                {
                    UpdateReady
                    {
                        current_version: manager.get_current_version_as_string(),
                        version: update.TargetFullRelease.Version.clone(),
                        notes: update.TargetFullRelease.NotesMarkdown.clone(),
                    }.send_signal_to_dart();
                    ready = Some(update);
                }
            },
            Some(_) = apply_requests.recv() =>
            {
                match &ready
                {
                    // процесс завершается здесь, Update.exe ждет его выхода
                    Some(update) => if let Err(e) = manager.apply_updates_and_restart(update)
                    {
                        tracing::error!("Не удалось запустить обновление: {e}");
                        ErrorSignal { error: format!("Не удалось запустить обновление: {e}"), severity: ErrorSeverity::Error }.send_signal_to_dart();
                    },
                    None => tracing::warn!("Запрос обновления, но обновление еще не скачано"),
                }
            },
        }
    }
}

/// Проверка и скачивание (`velopack` синхронный - в отдельном потоке). `None` - нет новой версии, она уже скачана
/// или ошибка: сервер может быть недоступен, это не ошибка для пользователя, следующая попытка через период
async fn check_and_download(manager: &UpdateManager, ready: Option<&UpdateInfo>) -> Option<UpdateInfo>
{
    let manager = manager.clone();
    let ready_version = ready.map(|u| u.TargetFullRelease.Version.clone());
    let result = spawn_blocking(move ||
    {
        let UpdateCheck::UpdateAvailable(update) = manager.check_for_updates()? else { return Ok(None) };
        if ready_version.as_deref() == Some(update.TargetFullRelease.Version.as_str())
        {
            return Ok(None);
        }
        tracing::info!("Скачивается обновление клиента {}", update.TargetFullRelease.Version);
        manager.download_updates(&update, None)?;
        Ok::<_, velopack::Error>(Some(*update))
    }).await;
    match result
    {
        Ok(Ok(update)) => update,
        Ok(Err(e)) =>
        {
            tracing::warn!("Проверка обновлений не удалась: {e}");
            None
        },
        Err(e) =>
        {
            tracing::error!("Задача проверки обновлений завершилась аварийно: {e}");
            None
        },
    }
}

/// `update.check_period_min` по умолчанию: раз в час
pub const DEFAULT_CHECK_PERIOD_MIN: u64 = 60;

impl crate::configuration::UpdateConfiguration
{
    /// `None` - проверка отключена
    fn check_period(&self) -> Option<Duration>
    {
        (self.check_period_min > 0).then(|| Duration::from_secs(self.check_period_min * 60))
    }
}
