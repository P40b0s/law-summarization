//! This module contains actors.
//! To build a solid app, avoid communicating by sharing memory.
//! Focus on message passing instead.
mod services;
use std::sync::Arc;
use messages::prelude::Context;
use tokio::spawn;

use rinf::RustSignal;
use crate::{configuration::Configuration, signals::{ErrorSeverity, ErrorSignal, UiSettingsLoaded}};

// Uncomment below to target the web.
// use tokio_with_wasm::alias as tokio;

/// Creates and spawns the actors in the async system.
pub async fn create_actors() 
{
    // Though simple async tasks work, using the actor model
    // is highly recommended for state management
    // to achieve modularity and scalability in your app.
    // Actors keep ownership of their state and run in their own loops,
    // handling messages from other actors or external sources,
    // such as websockets or timers.
    // до загрузки конфигурации: неверный адрес сервера исправляется из настроек клиента
    spawn(crate::client_settings::run());
    let cfg = match Configuration::new()
    {
        Ok((cfg, warnings)) =>
        {
            for warning in warnings
            {
                tracing::warn!("{warning}");
                ErrorSignal { error: warning, severity: ErrorSeverity::Warning }.send_signal_to_dart();
            }
            UiSettingsLoaded { settings: cfg.ui.into() }.send_signal_to_dart();
            Arc::new(cfg)
        },
        Err(e) =>
        {
            tracing::error!("Ошибка загрузки конфигурации: {}", e);
            ErrorSignal { error: format!("Ошибка загрузки конфигурации: {}", e), severity: ErrorSeverity::Error }.send_signal_to_dart();
            return;
        }
    };
    let service_context = Context::new();
    let service_addr = service_context.address();
    let service_actor = services::ServicesActor::new(service_addr, cfg.clone());
    spawn(service_context.run(service_actor));
    spawn(crate::updater::run(cfg));
}
