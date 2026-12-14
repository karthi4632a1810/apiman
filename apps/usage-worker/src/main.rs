fn main() -> std::process::ExitCode {
    apiman_shared::run("usage-worker", run)
}

#[tokio::main]
async fn run() -> anyhow::Result<()> {
    tracing::info!(
        service = "usage-worker",
        "APIMAN usage worker started; queue consumer will be added in the metering milestone"
    );
    tokio::signal::ctrl_c().await?;
    tracing::info!(service = "usage-worker", "shutting down");
    Ok(())
}
