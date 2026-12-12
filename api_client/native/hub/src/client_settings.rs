//! Настройки клиента в его config.toml: интерфейс (`[ui]`) и адрес сервера, плюс перезапуск клиента.
//! Не зависит от загрузки конфигурации: при неверном адресе сервера клиент не подключается, а адрес
//! можно исправить в настройках. Все записи в файл идут из этой задачи по очереди

use rinf::{DartSignal, RustSignal};
use crate::{configuration::{self, Configuration}, signals::{ConnectionSettings, ConnectionSettingsRequest, ErrorSeverity, ErrorSignal, RestartRequest, SaveServerUrlRequest, SaveUiSettingsRequest}};

pub async fn run()
{
    let connection_requests = ConnectionSettingsRequest::get_dart_signal_receiver();
    let save_url_requests = SaveServerUrlRequest::get_dart_signal_receiver();
    let save_ui_requests = SaveUiSettingsRequest::get_dart_signal_receiver();
    let restart_requests = RestartRequest::get_dart_signal_receiver();
    loop
    {
        tokio::select!
        {
            Some(_) = connection_requests.recv() => send_connection(false),
            Some(pack) = save_url_requests.recv() => match configuration::save_server_url(&pack.message.server_url).await
            {
                Ok(_) => send_connection(true),
                Err(e) => send_error(e),
            },
            Some(pack) = save_ui_requests.recv() => if let Err(e) = configuration::save_ui(pack.message.settings.into()).await
            {
                send_error(e);
            },
            Some(_) = restart_requests.recv() => if let Err(e) = restart()
            {
                send_error(e.context("Не удалось перезапустить клиент"));
            },
            else => break,
        }
    }
}

fn send_connection(saved: bool)
{
    let (server_url, env_override) = Configuration::raw_server_url();
    ConnectionSettings
    {
        server_url,
        config_path: configuration::writable_file().display().to_string(),
        env_override,
        saved,
    }.send_signal_to_dart();
}

fn send_error(e: anyhow::Error)
{
    tracing::error!("{e:#}");
    ErrorSignal { error: format!("{e:#}"), severity: ErrorSeverity::Error }.send_signal_to_dart();
}

/// Запускает новый экземпляр клиента с теми же аргументами и завершает текущий: адрес сервера читается при запуске
fn restart() -> anyhow::Result<()>
{
    let exe = std::env::current_exe()?;
    std::process::Command::new(exe).args(std::env::args_os().skip(1)).spawn()?;
    std::process::exit(0);
}
