//! Internal helpers for rendering and manipulating validation paths.

use std::fmt;

use crate::value::Value;

#[derive(Clone, Debug, Default, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) struct LocationPath {
    segments: Vec<PathSegment>,
}

#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(crate) enum PathSegment {
    ArrayIndex(usize),
    MapKey(Value),
}

impl LocationPath {
    pub(crate) fn is_empty(&self) -> bool {
        self.segments.is_empty()
    }

    pub(crate) fn with_array_index(&self, index: usize) -> LocationPath {
        let mut path = self.clone();
        path.segments.push(PathSegment::ArrayIndex(index));
        path
    }

    pub(crate) fn with_map_key(&self, key: &Value) -> LocationPath {
        let mut path = self.clone();
        path.segments.push(PathSegment::MapKey(key.clone()));
        path
    }

    pub(crate) fn parent(&self) -> Option<LocationPath> {
        if self.segments.is_empty() {
            return None;
        }
        let mut path = self.clone();
        path.segments.pop();
        Some(path)
    }

    pub(crate) fn join(&self, suffix: &LocationPath) -> LocationPath {
        let mut path = self.clone();
        path.segments.extend(suffix.segments.iter().cloned());
        path
    }
}

impl fmt::Display for LocationPath {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("$")?;
        for segment in &self.segments {
            match segment {
                PathSegment::ArrayIndex(index) => write!(f, "[{}]", index)?,
                PathSegment::MapKey(key) => append_map_key(f, key)?,
            }
        }
        Ok(())
    }
}

fn append_map_key(f: &mut fmt::Formatter<'_>, key: &Value) -> fmt::Result {
    match key {
        Value::Text(text) if is_plain_identifier(text) => {
            f.write_str(".")?;
            f.write_str(text)
        }
        _ => write!(f, "[{:?}]", key),
    }
}

fn is_plain_identifier(text: &str) -> bool {
    let mut chars = text.chars();
    match chars.next() {
        Some(ch) if ch == '_' || ch.is_ascii_alphabetic() => (),
        _ => return false,
    }
    chars.all(|ch| ch == '_' || ch.is_ascii_alphanumeric())
}
