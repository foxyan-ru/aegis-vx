//! Core library for Aegis-VX: cluster abstraction, checkpoint policy and failover decisions.

pub mod aws;
pub mod cluster;
pub mod engine;
pub mod failover;
pub mod fence;
mod journal;
pub mod labels;
pub mod probe;
pub mod protect;
pub mod protocol;
pub mod vx;
