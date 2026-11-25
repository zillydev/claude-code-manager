//! Protobuf wire format without schemas: read the fields agy's blobs are known to carry, and write
//! a message back with every field it did not ask about byte for byte where it was.

use chrono::{DateTime, Utc};

/// One field's payload, by wire type.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Fixed64([u8; 8]),
    Bytes(&'a [u8]),
    Fixed32([u8; 4]),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field<'a> {
    pub number: u32,
    pub value: Value<'a>,
}

fn read_varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut out = 0u64;
    for shift in (0..64).step_by(7) {
        let byte = *buf.get(*pos)?;
        *pos += 1;
        out |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Some(out);
        }
    }
    None
}

pub fn write_varint(out: &mut Vec<u8>, mut v: u64) {
    while v >= 0x80 {
        out.push((v as u8 & 0x7f) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

/// A message's fields in wire order. `None` when `buf` is not a whole message: a blob that is a
/// string, or one cut short.
pub fn decode(buf: &[u8]) -> Option<Vec<Field<'_>>> {
    let mut fields = Vec::new();
    let mut pos = 0usize;
    while pos < buf.len() {
        let key = read_varint(buf, &mut pos)?;
        let number = u32::try_from(key >> 3).ok().filter(|n| *n != 0)?;
        let value = match key & 7 {
            0 => Value::Varint(read_varint(buf, &mut pos)?),
            1 => {
                let bytes = buf.get(pos..pos.checked_add(8)?)?;
                pos += 8;
                Value::Fixed64(bytes.try_into().ok()?)
            }
            2 => {
                let len = usize::try_from(read_varint(buf, &mut pos)?).ok()?;
                let bytes = buf.get(pos..pos.checked_add(len)?)?;
                pos += len;
                Value::Bytes(bytes)
            }
            5 => {
                let bytes = buf.get(pos..pos.checked_add(4)?)?;
                pos += 4;
                Value::Fixed32(bytes.try_into().ok()?)
            }
            _ => return None,
        };
        fields.push(Field { number, value });
    }
    Some(fields)
}

pub fn encode(fields: &[Field<'_>]) -> Vec<u8> {
    let mut out = Vec::new();
    for f in fields {
        let (wire, key) = match f.value {
            Value::Varint(_) => (0u64, u64::from(f.number) << 3),
            Value::Fixed64(_) => (1, u64::from(f.number) << 3),
            Value::Bytes(_) => (2, u64::from(f.number) << 3),
            Value::Fixed32(_) => (5, u64::from(f.number) << 3),
        };
        write_varint(&mut out, key | wire);
        match f.value {
            Value::Varint(v) => write_varint(&mut out, v),
            Value::Fixed64(b) => out.extend_from_slice(&b),
            Value::Bytes(b) => {
                write_varint(&mut out, b.len() as u64);
                out.extend_from_slice(b);
            }
            Value::Fixed32(b) => out.extend_from_slice(&b),
        }
    }
    out
}

/// A repeated varint field's values as one packed payload.
pub fn pack_varints(values: &[u64]) -> Vec<u8> {
    let mut out = Vec::new();
    for v in values {
        write_varint(&mut out, *v);
    }
    out
}

/// A decoded message, read by field number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Message<'a> {
    pub fields: Vec<Field<'a>>,
}

impl<'a> Message<'a> {
    pub fn parse(buf: &'a [u8]) -> Option<Message<'a>> {
        decode(buf).map(|fields| Message { fields })
    }

    /// Every length-delimited payload of field `number`, in order.
    pub fn all_bytes(&self, number: u32) -> impl Iterator<Item = &'a [u8]> + '_ {
        self.fields.iter().filter_map(move |f| match f.value {
            Value::Bytes(b) if f.number == number => Some(b),
            _ => None,
        })
    }

    pub fn bytes(&self, number: u32) -> Option<&'a [u8]> {
        self.all_bytes(number).next()
    }

    pub fn str(&self, number: u32) -> Option<&'a str> {
        self.bytes(number).and_then(|b| std::str::from_utf8(b).ok())
    }

    pub fn varint(&self, number: u32) -> Option<u64> {
        self.fields.iter().find_map(|f| match f.value {
            Value::Varint(v) if f.number == number => Some(v),
            _ => None,
        })
    }

    pub fn message(&self, number: u32) -> Option<Message<'a>> {
        self.bytes(number).and_then(Message::parse)
    }

    pub fn messages(&self, number: u32) -> impl Iterator<Item = Message<'a>> + '_ {
        self.all_bytes(number).filter_map(Message::parse)
    }

    /// A repeated varint field, whether it was written packed or one value per field.
    pub fn varints(&self, number: u32) -> Vec<u64> {
        let mut out = Vec::new();
        for f in self.fields.iter().filter(|f| f.number == number) {
            match f.value {
                Value::Varint(v) => out.push(v),
                Value::Bytes(b) => {
                    let mut pos = 0usize;
                    while pos < b.len() {
                        match read_varint(b, &mut pos) {
                            Some(v) => out.push(v),
                            None => break,
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Set field `number`'s first occurrence to `value`, or append the field when the message has none.
    pub fn set(&mut self, number: u32, value: Value<'a>) {
        match self.fields.iter_mut().find(|f| f.number == number) {
            Some(f) => f.value = value,
            None => self.fields.push(Field { number, value }),
        }
    }

    /// Replace every occurrence of a repeated field `number` with one `value`, where the first one was.
    pub fn replace_repeated(&mut self, number: u32, value: Value<'a>) {
        let at = self.fields.iter().position(|f| f.number == number).unwrap_or(self.fields.len());
        self.fields.retain(|f| f.number != number);
        self.fields.insert(at, Field { number, value });
    }

    /// Field `number` as a `google.protobuf.Timestamp` (`1` seconds, `2` nanoseconds).
    pub fn timestamp(&self, number: u32) -> Option<DateTime<Utc>> {
        let ts = self.message(number)?;
        let secs = i64::try_from(ts.varint(1)?).ok()?;
        let nanos = u32::try_from(ts.varint(2).unwrap_or(0)).ok()?;
        DateTime::from_timestamp(secs, nanos)
    }
}

/// A `google.protobuf.Timestamp` payload for `at`.
pub fn encode_timestamp(at: DateTime<Utc>) -> Vec<u8> {
    encode(&[
        Field { number: 1, value: Value::Varint(at.timestamp() as u64) },
        Field { number: 2, value: Value::Varint(u64::from(at.timestamp_subsec_nanos())) },
    ])
}

/// The path a `file://` URI names, percent-decoded. `None` for any other scheme.
pub fn uri_to_path(uri: &str) -> Option<String> {
    let rest = uri.strip_prefix("file://")?;
    // An authority (`file://host/path`) is dropped: agy writes none.
    let path = &rest[rest.find('/')?..];
    let bytes = path.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0usize;
    while i < bytes.len() {
        let hex = |b: u8| (b as char).to_digit(16);
        match (bytes[i], bytes.get(i + 1).copied().and_then(hex), bytes.get(i + 2).copied().and_then(hex)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    Some(String::from_utf8_lossy(&out).into_owned())
}

/// `path` as a `file://` URI: everything outside RFC 3986's path characters is percent-encoded.
pub fn path_to_uri(path: &str) -> String {
    let mut out = String::from("file://");
    for b in path.bytes() {
        let keep = b.is_ascii_alphanumeric() || b"-._~/!$&'()*+,;=:@".contains(&b);
        if keep {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(number: u32, b: &[u8]) -> Field<'_> {
        Field { number, value: Value::Bytes(b) }
    }

    fn varint(number: u32, v: u64) -> Field<'static> {
        Field { number, value: Value::Varint(v) }
    }

    #[test]
    fn every_wire_type_round_trips_in_order() {
        let fields = vec![
            varint(1, 0),
            varint(2, 300),
            varint(3, u64::MAX),
            Field { number: 4, value: Value::Fixed64([1, 2, 3, 4, 5, 6, 7, 8]) },
            bytes(5, b"hello"),
            Field { number: 6, value: Value::Fixed32([9, 8, 7, 6]) },
            bytes(5, b""),
            // Field numbers past 15 take a two-byte key.
            varint(18, 1),
            bytes(2047, &[0xff; 200]),
        ];
        let wire = encode(&fields);
        assert_eq!(decode(&wire).unwrap(), fields);
        assert_eq!(encode(&decode(&wire).unwrap()), wire, "re-encoding is byte for byte");
    }

    #[test]
    fn a_blob_that_is_not_a_whole_message_does_not_decode() {
        let wire = encode(&[bytes(1, b"abcdef"), varint(2, 7)]);
        assert_eq!(decode(&wire[..4]), None, "cut inside a payload");
        assert_eq!(decode(&[0x08]), None, "a key with no value");
        assert_eq!(decode(&[0x00, 0x01]), None, "field number 0");
        assert_eq!(decode(&[0x0b]), None, "group wire types");
        assert_eq!(decode(&[0x80; 11]), None, "a varint that never ends");
        assert_eq!(decode(&[]), Some(vec![]));
    }

    #[test]
    fn a_message_is_read_by_field_number() {
        let inner = encode(&[bytes(1, b"file:///work/app"), bytes(4, b"main")]);
        let stamp = encode_timestamp(DateTime::from_timestamp(1_795_515_977, 694_883_000).unwrap());
        let wire = encode(&[bytes(1, &inner), bytes(2, &stamp), bytes(6, b"cascade"), varint(9, 4), bytes(15, &[0xc6, 0xd0])]);
        let m = Message::parse(&wire).unwrap();
        assert_eq!(m.message(1).unwrap().str(1), Some("file:///work/app"));
        assert_eq!(m.message(1).unwrap().str(4), Some("main"));
        assert_eq!(m.timestamp(2).unwrap().timestamp(), 1_795_515_977);
        assert_eq!(m.timestamp(2).unwrap().timestamp_subsec_nanos(), 694_883_000);
        assert_eq!(m.str(6), Some("cascade"));
        assert_eq!(m.varint(9), Some(4));
        assert_eq!(m.str(15), None, "not utf-8");
        assert_eq!(m.bytes(15), Some(&[0xc6, 0xd0][..]));
        assert_eq!(m.varint(6), None, "a wire type the field does not have");
        assert_eq!(m.str(7), None);
    }

    #[test]
    fn repeated_varints_read_packed_and_unpacked() {
        let packed = pack_varints(&[1, 2, 300, 4]);
        let wire = encode(&[bytes(2, &packed)]);
        assert_eq!(Message::parse(&wire).unwrap().varints(2), vec![1, 2, 300, 4]);
        let unpacked = encode(&[varint(2, 1), varint(3, 9), varint(2, 300)]);
        assert_eq!(Message::parse(&unpacked).unwrap().varints(2), vec![1, 300]);
        let mixed = encode(&[varint(2, 7), bytes(2, &pack_varints(&[8, 9]))]);
        assert_eq!(Message::parse(&mixed).unwrap().varints(2), vec![7, 8, 9]);
    }

    #[test]
    fn repeated_messages_come_back_in_order() {
        let call = |id: &str| encode(&[bytes(1, id.as_bytes()), bytes(2, b"read_file")]);
        let (a, b) = (call("call_1"), call("call_2"));
        let wire = encode(&[bytes(3, b"thinking"), bytes(7, &a), bytes(7, &b)]);
        let ids: Vec<String> =
            Message::parse(&wire).unwrap().messages(7).filter_map(|c| c.str(1).map(str::to_string)).collect();
        assert_eq!(ids, vec!["call_1", "call_2"]);
    }

    #[test]
    fn a_file_uri_decodes_to_its_path_and_back() {
        assert_eq!(uri_to_path("file:///Users/x/my%20proj.v2").as_deref(), Some("/Users/x/my proj.v2"));
        assert_eq!(uri_to_path("file:///tmp/caf%C3%A9").as_deref(), Some("/tmp/café"));
        assert_eq!(uri_to_path("file:///tmp/100%done").as_deref(), Some("/tmp/100%done"), "a stray % is kept");
        assert_eq!(uri_to_path("https://example.com/x"), None);
        assert_eq!(uri_to_path("file://"), None);
        for path in ["/Users/x/my proj.v2", "/tmp/café", "/tmp/a#b?c%d", "/plain/path-1_2~3"] {
            assert_eq!(uri_to_path(&path_to_uri(path)).as_deref(), Some(path));
        }
        assert_eq!(path_to_uri("/tmp/a b#c"), "file:///tmp/a%20b%23c");
    }
}
