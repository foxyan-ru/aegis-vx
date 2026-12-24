use anyhow::Result;
use async_trait::async_trait;

/// Stops a dead worker so its old machine cannot keep acting.
#[async_trait]
pub trait Fencer: Send + Sync {
    async fn fence(&self, worker: &str) -> Result<()>;
}

/// Placeholder fencer used until the EC2 implementation lands (Gate 2).
#[derive(Debug, Default, Clone)]
pub struct LoggingFencer;

#[async_trait]
impl Fencer for LoggingFencer {
    async fn fence(&self, worker: &str) -> Result<()> {
        tracing::info!(worker, "fence requested (logging placeholder)");
        Ok(())
    }
}
