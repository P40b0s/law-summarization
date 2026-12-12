//! This `hub` crate is the
//! entry point of the Rust logic.

mod actors;
mod signals;
mod client;
mod logger;
mod configuration;
mod updater;
mod client_settings;

use actors::create_actors;
use rinf::{dart_shutdown, write_interface};
use tokio::spawn;

// Uncomment below to target the web.
// use tokio_with_wasm::alias as tokio;

write_interface!();

// You can go with any async library, not just `tokio`.
#[tokio::main(flavor = "current_thread")]
async fn main() 
{
    logger::init();
    // до всего остального: может завершить процесс, чтобы применить скачанное ранее обновление
    updater::startup();
    // Spawn concurrent tasks.
    // Always use non-blocking async functions like `tokio::fs::File::open`.
    // If you must use blocking code, use `tokio::task::spawn_blocking`
    // or the equivalent provided by your async library.
    spawn(create_actors());
    

    // Keep the main function running until Dart shutdown.
    dart_shutdown().await;
}
