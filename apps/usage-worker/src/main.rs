fn main() -> anyhow::Result<()> {
    apiman_shared::load_environment()?;
    apiman_shared::init_tracing();
    run()
}

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    tracing::info!(
        "APIMAN usage worker started; queue consumer will be added in the metering milestone"
    );
    tokio::signal::ctrl_c().await?;
    tracing::info!("APIMAN usage worker shutting down");
    Ok(())
}
