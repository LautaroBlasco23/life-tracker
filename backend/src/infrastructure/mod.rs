//! Infrastructure adapters: AWS clients, image storage, secrets, metrics,
//! structured logging and pagination.

pub mod aws;
pub mod logging;
pub mod metrics;
pub mod pagination;
pub mod s3;
pub mod secrets;

pub use metrics::AppMetrics;
pub use s3::{ImageStore, ImageStoreError};
