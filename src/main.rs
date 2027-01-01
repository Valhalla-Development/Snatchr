/*
 * Entry point of the application.
 * Uses Tokio's async runtime to start the program asynchronously.
 *
 * Initializes the custom console logger (compact colorized format,
 * RUST_LOG-aware), then starts the server.
 */
fn main() -> std::io::Result<()> {
    let server = snatchr::prepare_server()?;
    // SAFETY: this is the single-threaded binary entry point, before creating
    // Tokio, logging workers or any other threads. Only the credential digest
    // is needed from here on. Child processes should never inherit the token.
    unsafe { std::env::remove_var("SNATCHR_API_TOKEN") };
    snatchr::init_logging();
    tokio::runtime::Runtime::new()?.block_on(server)
}
