//! KIRIN — a single-window terminal download manager for aria2c and Hydra.

fn main() -> anyhow::Result<()> {
    color_eyre::install().map_err(|err| anyhow::anyhow!("{err}"))?;
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime.block_on(kirin::app::run())
}
