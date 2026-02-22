pub mod auth;
pub mod config;
pub mod dialer;
pub mod protocol;
pub mod proxy;
pub mod relay;
pub mod server;
pub mod session;
pub mod tls;

pub async fn run() -> anyhow::Result<()> {
    use clap::Parser;
    let cli = config::CliArgs::parse();
    let cfg = config::load_config(cli)?;
    server::run_server(cfg).await
}
