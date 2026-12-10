//! A file the probe reads and parses again on every sample.

use std::path::PathBuf;

use crate::error::{ParseError, ProbeError, Unavailable};
use crate::source::Source;

/// One kernel file, the buffer it is read into, and the value it parses to.
/// All three are kept between samples, so a steady sample allocates nothing.
#[derive(Debug)]
pub(crate) struct ParsedFile<T> {
    path: PathBuf,
    buf: String,
    value: T,
}

impl<T: Default> ParsedFile<T> {
    /// A reader of the file at `path`.
    pub(crate) fn new(path: PathBuf) -> Self {
        Self {
            path,
            buf: String::new(),
            value: T::default(),
        }
    }
}

impl<T> ParsedFile<T> {
    /// Reads the file and parses it with `parse` into the kept value.
    ///
    /// # Errors
    ///
    /// [`ProbeError::Read`] when the file cannot be read, and
    /// [`ProbeError::Parse`] when `parse` rejects its contents.
    pub(crate) fn sample(
        &mut self,
        parse: impl FnOnce(&str, &mut T) -> Result<(), ParseError>,
    ) -> Result<&T, ProbeError> {
        Source::read_into(&self.path, &mut self.buf)?;
        parse(&self.buf, &mut self.value).map_err(|source| ProbeError::Parse {
            path: self.path.clone(),
            source,
        })?;
        Ok(&self.value)
    }

    /// The value the last sample parsed, for a reader that adds to it
    /// what the file does not hold.
    pub(crate) fn value_mut(&mut self) -> &mut T {
        &mut self.value
    }

    /// Reads the file and parses it with `parse` into the kept value, for an
    /// item that fails on its own: the failure is an [`Unavailable`], and
    /// building it allocates nothing (beyond the message `parse` builds for a
    /// malformed file, which the kernel does not write).
    pub(crate) fn sample_item(
        &mut self,
        parse: impl FnOnce(&str, &mut T) -> Result<(), ParseError>,
    ) -> Result<&T, Unavailable> {
        Source::read_raw(&self.path, &mut self.buf).map_err(|error| Unavailable::from(&error))?;
        parse(&self.buf, &mut self.value).map_err(|error| Unavailable::from(&error))?;
        Ok(&self.value)
    }
}
