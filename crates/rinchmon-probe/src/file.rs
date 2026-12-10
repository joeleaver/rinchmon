//! A file the probe reads and parses again on every sample.

use std::path::PathBuf;

use crate::error::{ParseError, ProbeError};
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
}
