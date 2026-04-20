//! Low-level CBOR parsing with byte-location indexing.

use std::collections::BTreeMap;
use std::io::{Cursor, Error as IoError, ErrorKind};

use ciborium_io::Read as _;
use ciborium_ll::{simple, Decoder, Error as CborError, Header};

use crate::path::LocationPath;
use crate::util::{ByteLocation, ByteSpan, ValidateError};
use crate::value::Value;

type CborDecoder<'a> = Decoder<Cursor<&'a [u8]>>;

pub(crate) struct IndexedValue {
    pub(crate) value: Value,
    pub(crate) index: LocationIndex,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct LocationIndex {
    nodes: BTreeMap<LocationPath, IndexedLocation>,
}

#[derive(Clone, Debug)]
struct IndexedLocation {
    value: ByteLocation,
    entry: Option<ByteLocation>,
    embedded_roots: Vec<ByteLocation>,
}

#[derive(Clone, Debug)]
struct ParsedValue {
    value: Value,
}

#[derive(Clone, Debug)]
struct ByteSource {
    spans: Vec<ByteSpan>,
}

#[derive(Clone, Copy, Debug)]
enum ChunkKind {
    Bytes,
    Text,
}

impl ChunkKind {
    fn matches(self, header: Header) -> Option<Option<usize>> {
        match (self, header) {
            (ChunkKind::Bytes, Header::Bytes(len)) => Some(len),
            (ChunkKind::Text, Header::Text(len)) => Some(len),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            ChunkKind::Bytes => "bytes",
            ChunkKind::Text => "text",
        }
    }
}

impl ByteSource {
    fn new(spans: Vec<ByteSpan>) -> ByteSource {
        ByteSource { spans }
    }

    fn translate_location(&self, location: &ByteLocation) -> Option<ByteLocation> {
        let mut translated = Vec::new();
        for span in location.spans() {
            translated.extend(self.translate_span(*span)?);
        }
        Some(ByteLocation::from_spans(translated))
    }

    fn translate_span(&self, span: ByteSpan) -> Option<Vec<ByteSpan>> {
        let mut translated = Vec::new();
        let mut local_cursor = 0usize;
        let mut covered = 0usize;
        let wanted = span.end().saturating_sub(span.start());

        for segment in &self.spans {
            let segment_len = segment.end().saturating_sub(segment.start());
            let segment_start_local = local_cursor;
            let segment_end_local = local_cursor + segment_len;
            local_cursor = segment_end_local;

            if span.end() <= segment_start_local {
                break;
            }
            if span.start() >= segment_end_local {
                continue;
            }

            let overlap_start = span.start().max(segment_start_local);
            let overlap_end = span.end().min(segment_end_local);
            if overlap_start >= overlap_end {
                continue;
            }

            translated.push(ByteSpan::new(
                segment.start() + (overlap_start - segment_start_local),
                segment.start() + (overlap_end - segment_start_local),
            ));
            covered += overlap_end - overlap_start;
        }

        (covered == wanted).then_some(translated)
    }
}

impl LocationIndex {
    fn record_value(&mut self, path: LocationPath, value: ByteLocation) {
        match self.nodes.get_mut(&path) {
            Some(existing) => existing.value = value,
            None => {
                self.nodes.insert(
                    path,
                    IndexedLocation {
                        value,
                        entry: None,
                        embedded_roots: Vec::new(),
                    },
                );
            }
        }
    }

    fn record_entry(&mut self, path: LocationPath, entry: ByteLocation) {
        match self.nodes.get_mut(&path) {
            Some(existing) => existing.entry = Some(entry),
            None => {
                self.nodes.insert(
                    path,
                    IndexedLocation {
                        value: entry.clone(),
                        entry: Some(entry),
                        embedded_roots: Vec::new(),
                    },
                );
            }
        }
    }

    fn record_embedded_root(&mut self, path: LocationPath, embedded: ByteLocation) {
        self.nodes
            .entry(path)
            .or_insert_with(|| IndexedLocation {
                value: embedded.clone(),
                entry: None,
                embedded_roots: Vec::new(),
            })
            .embedded_roots
            .push(embedded);
    }

    fn merge_embedded(&mut self, base: &LocationPath, nested: &LocationIndex, source: &ByteSource) {
        for (path, location) in &nested.nodes {
            let translated_value = match source.translate_location(&location.value) {
                Some(value) => value,
                None => continue,
            };
            let translated_entry = location
                .entry
                .as_ref()
                .and_then(|entry| source.translate_location(entry));
            let translated_embedded: Vec<ByteLocation> = location
                .embedded_roots
                .iter()
                .filter_map(|embedded| source.translate_location(embedded))
                .collect();

            let full_path = base.join(path);
            if path.is_empty() {
                self.record_embedded_root(base.clone(), translated_value);
                for embedded in translated_embedded {
                    self.record_embedded_root(base.clone(), embedded);
                }
                continue;
            }

            self.record_value(full_path.clone(), translated_value);
            if let Some(entry) = translated_entry {
                self.record_entry(full_path.clone(), entry);
            }
            for embedded in translated_embedded {
                self.record_embedded_root(full_path.clone(), embedded);
            }
        }
    }

    pub(crate) fn enrich_error(&self, error: ValidateError) -> ValidateError {
        let depth = error.embedded_cbor_depth();
        let expected = match error.expected() {
            Some(expected) => expected,
            None => return error,
        };

        let path = error.path_ref().cloned().unwrap_or_default();
        if let Some(location) = self.nodes.get(&path) {
            if let Some(exact) = select_exact_location(location, expected, depth) {
                return error.with_byte_location_if_missing(exact);
            }
        }

        match self.nearest_parent_value(&path, depth) {
            Some(anchor) => error.with_anchor_location_if_missing(anchor),
            None => error,
        }
    }

    fn nearest_parent_value(&self, path: &LocationPath, depth: u32) -> Option<ByteLocation> {
        let mut current = Some(path.clone());
        while let Some(candidate) = current {
            if let Some(parent) = candidate.parent() {
                if let Some(location) = self.nodes.get(&parent) {
                    return select_value_location(location, depth);
                }
                current = Some(parent);
            } else {
                return self
                    .nodes
                    .get(&LocationPath::default())
                    .and_then(|location| select_value_location(location, depth));
            }
        }
        None
    }
}

fn select_exact_location(
    location: &IndexedLocation,
    expected: &str,
    depth: u32,
) -> Option<ByteLocation> {
    if depth == 0 && expected == "shorter map" {
        return location
            .entry
            .clone()
            .or_else(|| select_value_location(location, depth));
    }
    select_value_location(location, depth)
}

fn select_value_location(location: &IndexedLocation, depth: u32) -> Option<ByteLocation> {
    if depth > 0 {
        if let Some(embedded) = location.embedded_roots.get((depth - 1) as usize) {
            return Some(embedded.clone());
        }
    }
    Some(location.value.clone())
}

pub(crate) fn parse_cbor_indexed(bytes: &[u8]) -> Result<IndexedValue, ValidateError> {
    let mut decoder = Decoder::from(Cursor::new(bytes));
    let mut index = LocationIndex::default();
    let root_path = LocationPath::default();
    let parsed = parse_value(&mut decoder, Some(&root_path), &mut index)?;
    let trailing_offset = decoder.offset();
    if trailing_offset != bytes.len() {
        return Err(parse_err(
            "trailing CBOR data",
            ByteLocation::single(trailing_offset, bytes.len()),
        ));
    }
    Ok(IndexedValue {
        value: parsed.value,
        index,
    })
}

pub(crate) fn parse_cbor_sequence(bytes: &[u8]) -> Result<Vec<Value>, ValidateError> {
    let mut decoder = Decoder::from(Cursor::new(bytes));
    // Byte locations for `.cborseq` elements aren't surfaced upstream; we
    // pass a scratch index into the shared parser and discard it here.
    let mut scratch = LocationIndex::default();
    let mut values = Vec::new();

    while decoder.offset() < bytes.len() {
        let parsed = parse_value(&mut decoder, None, &mut scratch)?;
        values.push(parsed.value);
    }

    Ok(values)
}

fn try_parse_cbor_indexed(bytes: &[u8]) -> Option<IndexedValue> {
    parse_cbor_indexed(bytes).ok()
}

fn parse_value(
    decoder: &mut CborDecoder<'_>,
    path: Option<&LocationPath>,
    index: &mut LocationIndex,
) -> Result<ParsedValue, ValidateError> {
    let (start, header) = pull_header(decoder)?;
    let mut embedded_bytes: Option<(Vec<u8>, ByteSource)> = None;

    let value = match header {
        Header::Positive(x) => Value::Integer(i128::from(x)),
        Header::Negative(x) => Value::Integer(i128::from(x) ^ !0),
        Header::Float(x) => Value::from_float(x),
        Header::Simple(simple::FALSE) => Value::Bool(false),
        Header::Simple(simple::TRUE) => Value::Bool(true),
        Header::Simple(simple::NULL) => Value::Null,
        Header::Simple(simple::UNDEFINED) => Value::Undefined,
        Header::Simple(simple) => Value::Simple(simple),
        Header::Tag(tag) => {
            let inner = parse_value(decoder, path, index)?;
            Value::Tagged(tag, Box::new(inner.value))
        }
        Header::Break => {
            return Err(parse_err(
                "unexpected CBOR break",
                ByteLocation::single(start, start + 1),
            ))
        }
        Header::Bytes(len) => {
            let (bytes, spans) = read_chunked(decoder, len, ChunkKind::Bytes)?;
            embedded_bytes = Some((bytes.clone(), ByteSource::new(spans)));
            Value::Bytes(bytes)
        }
        Header::Text(len) => {
            let (bytes, _) = read_chunked(decoder, len, ChunkKind::Text)?;
            let value_end = decoder.offset();
            let text = String::from_utf8(bytes).map_err(|_| {
                parse_err(
                    "invalid UTF-8 text string",
                    ByteLocation::single(start, value_end),
                )
            })?;
            Value::Text(text)
        }
        Header::Array(len) => parse_array(decoder, len, path, index)?,
        Header::Map(len) => parse_map(decoder, len, path, index)?,
    };

    let location = ByteLocation::single(start, decoder.offset());
    if let Some(path) = path {
        index.record_value(path.clone(), location);
        if let Some((bytes, source)) = embedded_bytes {
            if let Some(nested) = try_parse_cbor_indexed(&bytes) {
                index.merge_embedded(path, &nested.index, &source);
            }
        }
    }

    Ok(ParsedValue { value })
}

fn parse_array(
    decoder: &mut CborDecoder<'_>,
    len: Option<usize>,
    path: Option<&LocationPath>,
    index: &mut LocationIndex,
) -> Result<Value, ValidateError> {
    let mut values = Vec::new();
    match len {
        Some(len) => {
            for array_index in 0..len {
                let child_path = path.map(|path| path.with_array_index(array_index));
                let child = parse_value(decoder, child_path.as_ref(), index)?;
                values.push(child.value);
            }
        }
        None => {
            while !consume_break(decoder)? {
                let array_index = values.len();
                let child_path = path.map(|path| path.with_array_index(array_index));
                let child = parse_value(decoder, child_path.as_ref(), index)?;
                values.push(child.value);
            }
        }
    }
    Ok(Value::Array(values))
}

fn parse_map(
    decoder: &mut CborDecoder<'_>,
    len: Option<usize>,
    path: Option<&LocationPath>,
    index: &mut LocationIndex,
) -> Result<Value, ValidateError> {
    let mut values = BTreeMap::new();
    match len {
        Some(len) => {
            for _ in 0..len {
                parse_map_entry(decoder, path, index, &mut values)?;
            }
        }
        None => {
            while !consume_break(decoder)? {
                parse_map_entry(decoder, path, index, &mut values)?;
            }
        }
    }
    Ok(Value::Map(values))
}

fn parse_map_entry(
    decoder: &mut CborDecoder<'_>,
    path: Option<&LocationPath>,
    index: &mut LocationIndex,
    values: &mut BTreeMap<Value, Value>,
) -> Result<(), ValidateError> {
    let entry_start = decoder.offset();
    let key = parse_value(decoder, None, index)?;
    let child_path = path.map(|path| path.with_map_key(&key.value));
    let value = parse_value(decoder, child_path.as_ref(), index)?;
    if let Some(child_path) = child_path {
        index.record_entry(
            child_path,
            ByteLocation::single(entry_start, decoder.offset()),
        );
    }
    values.insert(key.value, value.value);
    Ok(())
}

fn read_chunked(
    decoder: &mut CborDecoder<'_>,
    len: Option<usize>,
    kind: ChunkKind,
) -> Result<(Vec<u8>, Vec<ByteSpan>), ValidateError> {
    match len {
        Some(len) => {
            let body_start = decoder.offset();
            let mut bytes = vec![0u8; len];
            decoder
                .read_exact(&mut bytes)
                .map_err(|e| io_error(e, body_start))?;
            Ok((bytes, vec![ByteSpan::new(body_start, body_start + len)]))
        }
        None => {
            let mut bytes = Vec::new();
            let mut spans = Vec::new();
            loop {
                let (segment_offset, header) = pull_header(decoder)?;
                match kind.matches(header) {
                    Some(segment_len) => {
                        let (mut more_bytes, mut more_spans) =
                            read_chunked(decoder, segment_len, kind)?;
                        bytes.append(&mut more_bytes);
                        spans.append(&mut more_spans);
                    }
                    None if matches!(header, Header::Break) => break,
                    None => {
                        return Err(parse_err(
                            format!("invalid {} chunk", kind.label()),
                            ByteLocation::single(segment_offset, segment_offset + 1),
                        ))
                    }
                }
            }
            Ok((bytes, spans))
        }
    }
}

fn consume_break(decoder: &mut CborDecoder<'_>) -> Result<bool, ValidateError> {
    let (_, header) = pull_header(decoder)?;
    if matches!(header, Header::Break) {
        Ok(true)
    } else {
        decoder.push(header);
        Ok(false)
    }
}

fn pull_header(decoder: &mut CborDecoder<'_>) -> Result<(usize, Header), ValidateError> {
    let offset = decoder.offset();
    decoder
        .pull()
        .map(|header| (offset, header))
        .map_err(|error| decode_error(error, offset))
}

fn decode_error(error: CborError<IoError>, fallback_offset: usize) -> ValidateError {
    match error {
        CborError::Syntax(offset) => parse_err(
            "invalid CBOR syntax",
            ByteLocation::single(offset, offset + 1),
        ),
        CborError::Io(error) => io_error(error, fallback_offset),
    }
}

fn io_error(error: IoError, offset: usize) -> ValidateError {
    let (message, location) = if error.kind() == ErrorKind::UnexpectedEof {
        // EOF: zero-width span at the position where more data was expected.
        (
            "unexpected end of CBOR input".to_string(),
            ByteLocation::single(offset, offset),
        )
    } else {
        (
            format!("CBOR read error: {}", error),
            ByteLocation::single(offset, offset + 1),
        )
    };
    parse_err(message, location)
}

fn parse_err(message: impl Into<String>, byte_location: ByteLocation) -> ValidateError {
    ValidateError::InputParse {
        message: message.into(),
        byte_location,
    }
}
