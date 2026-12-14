#[tokio::main]
async fn main() -> anyhow::Result<()> {
    apiman_shared::init_tracing();
    let _ = dotenvy::dotenv();
    tracing::info!(
        "APIMAN usage worker started; queue consumer will be added in the metering milestone"
    );
    tokio::signal::ctrl_c().await?;
    tracing::info!("APIMAN usage worker shutting down");
    Ok(())
}
