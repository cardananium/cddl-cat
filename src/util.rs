//! This module defines error and result types.
//!

use std::fmt::{self, Write};
use std::result::Result;

use thiserror::Error;

use crate::parser;
use crate::path::LocationPath;

/// A contiguous range in the original input byte slice.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ByteSpan {
    start: usize,
    end: usize,
}

impl ByteSpan {
    /// Create a byte span in half-open form: `start..end`.
    pub fn new(start: usize, end: usize) -> ByteSpan {
        assert!(start <= end);
        ByteSpan { start, end }
    }

    /// First byte offset covered by this span.
    pub fn start(&self) -> usize {
        self.start
    }

    /// End byte offset covered by this span.
    pub fn end(&self) -> usize {
        self.end
    }
}

impl fmt::Display for ByteSpan {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}..{}", self.start, self.end)
    }
}

/// One or more byte spans associated with a validation error.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ByteLocation {
    spans: Vec<ByteSpan>,
}

impl ByteLocation {
    pub(crate) fn single(start: usize, end: usize) -> ByteLocation {
        ByteLocation {
            spans: vec![ByteSpan::new(start, end)],
        }
    }

    pub(crate) fn from_spans(spans: Vec<ByteSpan>) -> ByteLocation {
        ByteLocation { spans }
    }

    /// Byte spans making up this location.
    pub fn spans(&self) -> &[ByteSpan] {
        &self.spans
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.spans.is_empty()
    }
}

impl fmt::Display for ByteLocation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, span) in self.spans.iter().enumerate() {
            if index > 0 {
                f.write_char(',')?;
            }
            write!(f, "{span}")?;
        }
        Ok(())
    }
}

/// A basic error type that contains a string.
#[allow(missing_docs)]
#[non_exhaustive]
#[derive(Debug, Error)]
pub enum ValidateError {
    /// An error during CDDL parsing.
    #[error(transparent)]
    ParseError(#[from] parser::ParseError),
    /// A logical error in the CDDL structure.
    #[error("Structural({0})")]
    Structural(String),
    /// A data mismatch during validation.
    // The difference between Mismatch and MapCut is that they trigger
    // slightly different internal behavior; to a human reader they mean
    // the same thing so we will Display them the same way.
    #[error(
        "Mismatch(expected {expected}{location})",
        expected = .0.expected,
        location = .0.display_location()
    )]
    Mismatch(Mismatch),
    /// A map key-value cut error.
    #[error(
        "Mismatch(expected {expected}{location})",
        expected = .0.expected,
        location = .0.display_location()
    )]
    MapCut(Mismatch),
    /// A CDDL rule lookup failed.
    #[error("MissingRule({0})")]
    MissingRule(String),
    /// A CDDL feature that is unsupported.
    #[error("Unsupported {0}")]
    Unsupported(String),
    /// A data value that can't be validated by CDDL.
    #[error("ValueError({0})")]
    ValueError(String),
    /// A low-level error parsing the input encoding (e.g. CBOR).
    ///
    /// Unlike [`ValidateError::Mismatch`], this fires before validation
    /// starts: the input itself is malformed. The structured `byte_location`
    /// points at the byte (or zero-width position) where decoding failed.
    #[error("InputParse({message} at bytes {byte_location})")]
    InputParse {
        /// Human-readable description of the parse failure.
        message: String,
        /// Byte location where decoding failed.
        byte_location: ByteLocation,
    },
    /// A generic type parameter was used incorrectly.
    #[error("GenericError")]
    GenericError,
}

impl ValidateError {
    /// Identify whether this error is fatal
    ///
    /// A "fatal" error is one that should fail the entire validation, even if
    /// it occurs inside a choice or occurrence that might otherwise succeed.
    pub(crate) fn is_fatal(&self) -> bool {
        !matches!(self, ValidateError::Mismatch(_) | ValidateError::MapCut(_))
    }

    /// Convert a MapCut error to a Mismatch error; otherwise return the original error.
    pub(crate) fn erase_mapcut(self) -> ValidateError {
        match self {
            ValidateError::MapCut(m) => ValidateError::Mismatch(m),
            _ => self,
        }
    }

    pub(crate) fn is_mismatch(&self) -> bool {
        matches!(self, ValidateError::Mismatch(_))
    }

    pub(crate) fn with_location_if_missing(self, location: LocationPath) -> ValidateError {
        match self {
            ValidateError::Mismatch(m) => {
                ValidateError::Mismatch(m.with_location_if_missing(location))
            }
            ValidateError::MapCut(m) => ValidateError::MapCut(m.with_location_if_missing(location)),
            _ => self,
        }
    }

    pub(crate) fn with_byte_location_if_missing(self, location: ByteLocation) -> ValidateError {
        match self {
            ValidateError::Mismatch(m) => {
                ValidateError::Mismatch(m.with_byte_location_if_missing(location))
            }
            ValidateError::MapCut(m) => {
                ValidateError::MapCut(m.with_byte_location_if_missing(location))
            }
            _ => self,
        }
    }

    pub(crate) fn with_anchor_location_if_missing(self, location: ByteLocation) -> ValidateError {
        match self {
            ValidateError::Mismatch(m) => {
                ValidateError::Mismatch(m.with_anchor_location_if_missing(location))
            }
            ValidateError::MapCut(m) => {
                ValidateError::MapCut(m.with_anchor_location_if_missing(location))
            }
            _ => self,
        }
    }

    pub(crate) fn mark_embedded_cbor(self, depth: u32) -> ValidateError {
        match self {
            ValidateError::Mismatch(m) => ValidateError::Mismatch(m.mark_embedded_cbor(depth)),
            ValidateError::MapCut(m) => ValidateError::MapCut(m.mark_embedded_cbor(depth)),
            _ => self,
        }
    }

    /// Expected type or structural fragment for mismatch-style errors.
    pub fn expected(&self) -> Option<&str> {
        self.mismatch_ref().map(|m| m.expected.as_str())
    }

    /// Rendered semantic path for mismatch-style errors.
    pub fn path(&self) -> Option<String> {
        self.mismatch_ref()
            .and_then(|m| m.path.as_ref().map(ToString::to_string))
    }

    /// Exact byte location for errors that carry one.
    ///
    /// This covers both [`ValidateError::Mismatch`]/[`ValidateError::MapCut`]
    /// (validation mismatches with an exact offending span) and
    /// [`ValidateError::InputParse`] (low-level decode errors).
    pub fn byte_location(&self) -> Option<&ByteLocation> {
        match self {
            ValidateError::Mismatch(m) | ValidateError::MapCut(m) => m.byte_location.as_ref(),
            ValidateError::InputParse { byte_location, .. } => Some(byte_location),
            _ => None,
        }
    }

    /// Fallback byte location near the missing or inferred node, when known.
    pub fn anchor_location(&self) -> Option<&ByteLocation> {
        self.mismatch_ref().and_then(|m| m.anchor_location.as_ref())
    }

    /// Exact byte spans for errors that carry a location.
    pub fn byte_spans(&self) -> Option<&[ByteSpan]> {
        self.byte_location().map(ByteLocation::spans)
    }

    /// Fallback byte spans for mismatch-style errors, when known.
    pub fn anchor_spans(&self) -> Option<&[ByteSpan]> {
        self.anchor_location().map(ByteLocation::spans)
    }

    pub(crate) fn path_ref(&self) -> Option<&LocationPath> {
        self.mismatch_ref().and_then(|m| m.path.as_ref())
    }

    pub(crate) fn embedded_cbor_depth(&self) -> u32 {
        self.mismatch_ref()
            .map(|m| m.embedded_cbor_depth)
            .unwrap_or(0)
    }

    fn mismatch_ref(&self) -> Option<&Mismatch> {
        match self {
            ValidateError::Mismatch(m) | ValidateError::MapCut(m) => Some(m),
            _ => None,
        }
    }
}

/// A data mismatch during validation.
///
/// If the CDDL specified an `int` and the data contained a string, this is
/// the error that would result.
#[derive(Debug, PartialEq, Eq)]
pub struct Mismatch {
    expected: String,
    path: Option<LocationPath>,
    byte_location: Option<ByteLocation>,
    anchor_location: Option<ByteLocation>,
    embedded_cbor_depth: u32,
}

impl Mismatch {
    fn display_location(&self) -> String {
        let mut rendered = String::new();
        if let Some(path) = &self.path {
            let _ = write!(rendered, " at {}", path);
        }
        match (&self.byte_location, &self.anchor_location) {
            (Some(location), _) => {
                if self.path.is_some() {
                    let _ = write!(rendered, " bytes {}", location);
                } else {
                    let _ = write!(rendered, " at bytes {}", location);
                }
            }
            (None, Some(location)) => {
                let _ = write!(rendered, " near bytes {}", location);
            }
            (None, None) => (),
        }
        rendered
    }

    fn with_location_if_missing(mut self, location: LocationPath) -> Mismatch {
        if self.path.is_none() {
            self.path = Some(location);
        }
        self
    }

    fn with_byte_location_if_missing(mut self, location: ByteLocation) -> Mismatch {
        if self.byte_location.is_none() && !location.is_empty() {
            self.byte_location = Some(location);
        }
        self
    }

    fn with_anchor_location_if_missing(mut self, location: ByteLocation) -> Mismatch {
        if self.byte_location.is_none() && self.anchor_location.is_none() && !location.is_empty() {
            self.anchor_location = Some(location);
        }
        self
    }

    fn mark_embedded_cbor(mut self, depth: u32) -> Mismatch {
        self.embedded_cbor_depth = depth;
        self
    }
}

/// Shortcut for creating mismatch errors.
#[doc(hidden)]
pub fn mismatch<E: Into<String>>(expected: E) -> ValidateError {
    ValidateError::Mismatch(Mismatch {
        expected: expected.into(),
        path: None,
        byte_location: None,
        anchor_location: None,
        embedded_cbor_depth: 0,
    })
}

/// Shortcut for creating mismatch errors with a location.
#[doc(hidden)]
pub(crate) fn mismatch_at<E: Into<String>>(expected: E, location: LocationPath) -> ValidateError {
    ValidateError::Mismatch(Mismatch {
        expected: expected.into(),
        path: Some(location),
        byte_location: None,
        anchor_location: None,
        embedded_cbor_depth: 0,
    })
}

/// A validation that doesn't return anything.
pub type ValidateResult = Result<(), ValidateError>;

// Some utility functions that are helpful when testing whether the right
// error was returned.
#[doc(hidden)]
pub trait ErrorMatch {
    fn err_mismatch(&self);
    fn err_missing_rule(&self);
    fn err_generic(&self);
    fn err_parse(&self);
    fn err_structural(&self);
}

impl ErrorMatch for ValidateResult {
    #[track_caller]
    fn err_mismatch(&self) {
        match self {
            Err(ValidateError::Mismatch(_)) => (),
            _ => panic!("expected Mismatch, got {:?}", self),
        }
    }

    #[track_caller]
    fn err_missing_rule(&self) {
        match self {
            Err(ValidateError::MissingRule(_)) => (),
            _ => panic!("expected MissingRule, got {:?}", self),
        }
    }

    #[track_caller]
    fn err_generic(&self) {
        match self {
            Err(ValidateError::GenericError) => (),
            _ => panic!("expected GenericError, got {:?}", self),
        }
    }

    #[track_caller]
    fn err_parse(&self) {
        match self {
            Err(ValidateError::ParseError(_)) => (),
            _ => panic!("expected ParseError, got {:?}", self),
        }
    }

    #[track_caller]
    fn err_structural(&self) {
        match self {
            Err(ValidateError::Structural(_)) => (),
            _ => panic!("expected Structural, got {:?}", self),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_error_extras() {
        let e: ValidateError = mismatch("");
        assert!(!e.is_fatal());

        let e = ValidateError::Structural("".into());
        assert!(e.is_fatal());
    }
}
