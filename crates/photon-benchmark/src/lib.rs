//! PhotonBridge benchmark support.
//!
//! * [`sim`] – the synthetic display-to-camera channel,
//! * [`link`] – transmitter -> camera -> receiver harness,
//! * [`corpus`] – test payloads (random data and real source trees),
//! * [`svg`] – dependency-free chart rendering for the reports.

pub mod corpus;
pub mod link;
pub mod sim;
pub mod svg;
