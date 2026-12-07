//! Front-of-file GGUF metadata reader.
//!
//! Only the key/value block is interpreted: tensor tables and tensor data are
//! never looked at, so the same code serves a whole file on disk and the first
//! few kilobytes of a remote file. Running out of bytes is a value
//! ([`GgufError::Truncated`]), never a panic. Versions 2 and 3 (little endian,
//! 64-bit lengths) are understood.

use std::collections::HashMap;

const MAGIC: [u8; 4] = *b"GGUF";
const CAP_STRING_BYTES: usize = 64 * 1024 * 1024;
const CAP_ARRAY_ITEMS: u64 = 16 * 1024 * 1024;
const CAP_KEPT_ITEMS: u64 = 4096;
const CAP_ENTRIES: u64 = 1_000_000;

/// Wire tags for a metadata value, in wire order.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Tag {
    U8,
    I8,
    U16,
    I16,
    U32,
    I32,
    F32,
    Bool,
    Str,
    Array,
    U64,
    I64,
    F64,
}

impl Tag {
    fn from_wire(raw: u32) -> Option<Tag> {
        const ORDER: [Tag; 13] = [
            Tag::U8,
            Tag::I8,
            Tag::U16,
            Tag::I16,
            Tag::U32,
            Tag::I32,
            Tag::F32,
            Tag::Bool,
            Tag::Str,
            Tag::Array,
            Tag::U64,
            Tag::I64,
            Tag::F64,
        ];
        ORDER.get(raw as usize).copied()
    }

    /// Byte width for the fixed-size tags.
    fn width(self) -> Option<usize> {
        match self {
            Tag::U8 | Tag::I8 | Tag::Bool => Some(1),
            Tag::U16 | Tag::I16 => Some(2),
            Tag::U32 | Tag::I32 | Tag::F32 => Some(4),
            Tag::U64 | Tag::I64 | Tag::F64 => Some(8),
            Tag::Str | Tag::Array => None,
        }
    }
}

/// A decoded metadata value.
#[derive(Debug, Clone, PartialEq)]
pub enum GgufValue {
    U8(u8),
    I8(i8),
    U16(u16),
    I16(i16),
    U32(u32),
    I32(i32),
    U64(u64),
    I64(i64),
    F32(f32),
    F64(f64),
    Bool(bool),
    Array(Vec<GgufValue>),
    String(String),
}

impl GgufValue {
    pub fn as_str(&self) -> Option<&str> {
        if let GgufValue::String(text) = self {
            Some(text)
        } else {
            None
        }
    }

    /// Booleans, plus the one-byte and four-byte integers some writers use in
    /// their place.
    pub fn as_bool(&self) -> Option<bool> {
        let truthy = match *self {
            GgufValue::Bool(flag) => flag,
            GgufValue::U8(n) => n != 0,
            GgufValue::I8(n) => n != 0,
            GgufValue::U32(n) => n != 0,
            GgufValue::I32(n) => n != 0,
            _ => return None,
        };
        Some(truthy)
    }

    /// An array whose every element is a string.
    pub fn as_string_array(&self) -> Option<Vec<String>> {
        let GgufValue::Array(items) = self else {
            return None;
        };
        items
            .iter()
            .map(|item| item.as_str().map(ToOwned::to_owned))
            .collect()
    }
}

/// The requested key/value pairs of a header.
#[derive(Debug, Clone)]
pub struct GgufMetadata {
    pub kv: HashMap<String, GgufValue>,
}

impl GgufMetadata {
    pub fn get_str(&self, key: &str) -> Option<&str> {
        self.kv.get(key)?.as_str()
    }
    pub fn get_bool(&self, key: &str) -> Option<bool> {
        self.kv.get(key)?.as_bool()
    }
    pub fn get_string_array(&self, key: &str) -> Option<Vec<String>> {
        self.kv.get(key)?.as_string_array()
    }
}

#[derive(Debug)]
pub enum GgufError {
    /// Bytes that cannot be a valid header whatever their length.
    Malformed(&'static str),
    /// Input ended early. `needed` is a lower bound on the total length the
    /// caller should have; sizes vary, so grow past it rather than trust it.
    Truncated { needed: usize },
    /// A version other than 2 or 3.
    UnsupportedVersion(u32),
    /// The magic bytes are wrong.
    NotGguf,
}

impl std::fmt::Display for GgufError {
    fn fmt(&self, out: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            GgufError::NotGguf => out.write_str("not a GGUF file"),
            GgufError::UnsupportedVersion(v) => write!(out, "unsupported GGUF version {v}"),
            GgufError::Truncated { needed } => {
                write!(out, "buffer truncated, need at least {needed} bytes")
            }
            GgufError::Malformed(reason) => write!(out, "malformed GGUF: {reason}"),
        }
    }
}

impl std::error::Error for GgufError {}

type Parsed<T> = Result<T, GgufError>;

/// Consuming reader over a byte slice.
struct Reader<'a> {
    data: &'a [u8],
    used: usize,
}

impl<'a> Reader<'a> {
    fn over(data: &'a [u8]) -> Self {
        Reader { data, used: 0 }
    }

    fn grab(&mut self, count: usize) -> Parsed<&'a [u8]> {
        let stop = self
            .used
            .checked_add(count)
            .ok_or(GgufError::Malformed("length overflow"))?;
        let Some(chunk) = self.data.get(self.used..stop) else {
            return Err(GgufError::Truncated {
                needed: self.used.saturating_add(count),
            });
        };
        self.used = stop;
        Ok(chunk)
    }

    fn fixed<const N: usize>(&mut self) -> Parsed<[u8; N]> {
        let chunk = self.grab(N)?;
        let mut out = [0u8; N];
        out.copy_from_slice(chunk);
        Ok(out)
    }

    fn word(&mut self) -> Parsed<u32> {
        self.fixed::<4>().map(u32::from_le_bytes)
    }

    fn long(&mut self) -> Parsed<u64> {
        self.fixed::<8>().map(u64::from_le_bytes)
    }

    fn text_len(&mut self) -> Parsed<usize> {
        let declared = self.long()?;
        match usize::try_from(declared) {
            Ok(n) if n <= CAP_STRING_BYTES => Ok(n),
            _ => Err(GgufError::Malformed("string length too large")),
        }
    }

    fn text(&mut self) -> Parsed<String> {
        let n = self.text_len()?;
        self.grab(n)
            .map(|raw| String::from_utf8_lossy(raw).into_owned())
    }

    fn pass_text(&mut self) -> Parsed<()> {
        let n = self.text_len()?;
        self.grab(n).map(drop)
    }

    /// Element tag and count of an array body, rejecting nesting.
    fn array_head(&mut self) -> Parsed<(Option<Tag>, u64)> {
        let elem = Tag::from_wire(self.word()?);
        if elem == Some(Tag::Array) {
            return Err(GgufError::Malformed("nested arrays are not allowed"));
        }
        let count = self.long()?;
        if count > CAP_ARRAY_ITEMS {
            return Err(GgufError::Malformed("array length too large"));
        }
        Ok((elem, count))
    }
}

fn decode(tag: Tag, rd: &mut Reader<'_>) -> Parsed<GgufValue> {
    let value = match tag {
        Tag::U8 => GgufValue::U8(rd.fixed::<1>()?[0]),
        Tag::I8 => GgufValue::I8(i8::from_le_bytes(rd.fixed()?)),
        Tag::U16 => GgufValue::U16(u16::from_le_bytes(rd.fixed()?)),
        Tag::I16 => GgufValue::I16(i16::from_le_bytes(rd.fixed()?)),
        Tag::U32 => GgufValue::U32(rd.word()?),
        Tag::I32 => GgufValue::I32(i32::from_le_bytes(rd.fixed()?)),
        Tag::F32 => GgufValue::F32(f32::from_le_bytes(rd.fixed()?)),
        Tag::Bool => GgufValue::Bool(rd.fixed::<1>()?[0] != 0),
        Tag::Str => GgufValue::String(rd.text()?),
        Tag::U64 => GgufValue::U64(rd.long()?),
        Tag::I64 => GgufValue::I64(i64::from_le_bytes(rd.fixed()?)),
        Tag::F64 => GgufValue::F64(f64::from_le_bytes(rd.fixed()?)),
        Tag::Array => return decode_array(rd),
    };
    Ok(value)
}

fn decode_array(rd: &mut Reader<'_>) -> Parsed<GgufValue> {
    let (elem, count) = rd.array_head()?;
    if count > CAP_KEPT_ITEMS {
        return Err(GgufError::Malformed("stored array length too large"));
    }
    let mut items = Vec::with_capacity(count.min(1024) as usize);
    for _ in 0..count {
        let tag = elem.ok_or(GgufError::Malformed("unknown value type"))?;
        items.push(decode(tag, rd)?);
    }
    Ok(GgufValue::Array(items))
}

fn pass_over(tag: Tag, rd: &mut Reader<'_>) -> Parsed<()> {
    match (tag, tag.width()) {
        (_, Some(width)) => rd.grab(width).map(drop),
        (Tag::Str, _) => rd.pass_text(),
        _ => pass_array(rd),
    }
}

fn pass_array(rd: &mut Reader<'_>) -> Parsed<()> {
    let (elem, count) = rd.array_head()?;
    match elem {
        Some(Tag::Str) => (0..count).try_for_each(|_| rd.pass_text()),
        Some(tag) => {
            let width = tag
                .width()
                .ok_or(GgufError::Malformed("unknown array element type"))?;
            let total = usize::try_from(count)
                .ok()
                .and_then(|n| n.checked_mul(width))
                .ok_or(GgufError::Malformed("length overflow"))?;
            rd.grab(total).map(drop)
        }
        None => Err(GgufError::Malformed("unknown array element type")),
    }
}

/// Read the header of `bytes` (a whole file or a leading slice of one) and
/// keep the values stored under `wanted`. Everything else is stepped over
/// without being materialised, and reading stops as soon as every wanted key
/// has been seen.
pub fn parse_header(bytes: &[u8], wanted: &[&str]) -> Result<GgufMetadata, GgufError> {
    let mut rd = Reader::over(bytes);
    if rd.fixed::<4>()? != MAGIC {
        return Err(GgufError::NotGguf);
    }
    match rd.word()? {
        2 | 3 => {}
        other => return Err(GgufError::UnsupportedVersion(other)),
    }
    let _tensor_count = rd.long()?;
    let entries = rd.long()?;
    if entries > CAP_ENTRIES {
        return Err(GgufError::Malformed("absurd metadata kv count"));
    }

    let mut kv = HashMap::with_capacity(wanted.len());
    for _ in 0..entries {
        let key = rd.text()?;
        let tag = Tag::from_wire(rd.word()?).ok_or(GgufError::Malformed("unknown value type"));
        if !wanted.contains(&key.as_str()) {
            pass_over(tag?, &mut rd)?;
            continue;
        }
        kv.insert(key, decode(tag?, &mut rd)?);
        if kv.len() == wanted.len() {
            break;
        }
    }
    Ok(GgufMetadata { kv })
}

#[cfg(test)]
mod behaviour_tests;
