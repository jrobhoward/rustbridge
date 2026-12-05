//! rustbridge-transport - JSON codec and serialization layer
//!
//! This crate provides:
//! - [`Codec`] trait for encoding/decoding messages
//! - [`JsonCodec`] implementation for JSON transport
//! - [`RequestEnvelope`] and [`ResponseEnvelope`] for message framing
//!
//! # Stability
//!
//! This crate is an implementation detail of `rustbridge`. Plugin authors should
//! depend on the [`rustbridge`](https://docs.rs/rustbridge) crate. Items here that it
//! does not re-export can change in any release.

#![forbid(unsafe_code)]

mod codec;
mod envelope;

pub use codec::{Codec, CodecError, JsonCodec};
pub use envelope::{RequestEnvelope, ResponseEnvelope, ResponseStatus};
