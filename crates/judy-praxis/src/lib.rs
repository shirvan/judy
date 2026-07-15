//! Narrow public-HTTP adapter for judging Praxis as Judy's first `IaC` client.
//!
//! This crate knows only documented Praxis ingress messages. It does not import
//! Praxis code, start processes, emulate AWS, choose faults, or decide a Judy
//! verdict. A supervisor owns those policies and supplies explicit local
//! endpoints, while this adapter performs bounded requests and validates the
//! public facts returned by Praxis.

#![allow(clippy::multiple_crate_versions)]
#![deny(missing_docs)]

mod auth;
mod client;
mod deployment;
mod endpoint;
mod error;
mod events;
mod resource;
mod transport;

pub use auth::AccountConfiguration;
pub use client::PraxisClient;
pub use deployment::{
    ApplyRequest, ApplyResponse, DeleteDeploymentResponse, DeploymentDetail, DeploymentResource,
};
pub use endpoint::LocalHttpEndpoint;
pub use error::AdapterError;
pub use events::{EventBatch, PraxisEvent};
pub use resource::{Condition, ReconcileResult, ResourceStatus};
