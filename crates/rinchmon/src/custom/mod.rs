//! The runtime of custom cards: the sensors a layout's widgets show,
//! found in each sample and kept.
//!
//! What is read does not change with the layout: the collectors read what
//! they always do. The layout changes only what is copied out and kept.
//!
//! - The window says what its widgets show as a [`Wanted`] set: sensor
//!   names and selectors ([`Want`]), each kept as its latest value alone or
//!   with a history ([`Keep`]). It sets it in the [`SharedWanted`] the
//!   sampler looks at on each sample, and is given back a [`WantId`] for
//!   each want.
//! - When the set changes, or a list of devices it names does (an item
//!   list's generation, [`Generations`](rinchmon_probe::sampler::Generations)),
//!   the sampler **resolves** it: each name finds its device by its key,
//!   each selector the devices it takes, and each sensor gets a slot saying
//!   where its number sits in a sample. A name whose device is gone
//!   resolves to "not present", with how the device was last seen
//!   ([`State::NotPresent`]), and finds it again when it comes back. A ring
//!   holds one device: when a name finds a device with another of the
//!   probe's handles than its ring was recording, it starts a new ring, and
//!   says where the new device began ([`Sensor::began`], [`Began`]).
//! - On every sample the frame's [`Readings`] copy each sensor's number
//!   into a table by its slot, and the store's [`Rings`] push the value of
//!   each sensor whose want keeps a history: no name is compared, nothing
//!   is looked up, and nothing is allocated.
//!
//! At most [`MAX_KEPT`] series keep a history beyond the stock cards'.
//! Past that the rest show their latest value, and the readings say so
//! ([`OverCap`]). A widget reads its sensors by its [`WantId`]
//! ([`Readings::of`]) and their pasts by sensor ([`Rings::series`]), never
//! by name.

mod collision;
mod layout;
mod read;
mod readings;
#[cfg(test)]
mod readings_tests;
mod resolve;
#[cfg(test)]
mod resolve_tests;
mod rings;
#[cfg(test)]
mod rings_tests;
mod shared;
mod want;

pub use collision::{Collision, SharedKey};
pub use layout::{Began, MAX_KEPT, OverCap};
pub use readings::{Readings, Sensor, State};
pub use rings::{Rings, Series};
pub use shared::SharedWanted;
pub use want::{Keep, SeenAs, Want, WantId, Wanted};
