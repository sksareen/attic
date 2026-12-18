//! Tiny dependency-free protobuf wire-format reader. Schema-less: it only
//! walks tags. Never panics on garbage; nesting depth is bounded.

const MAX_DEPTH: usize = 8;

/// One decoded field value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value<'a> {
    Varint(u64),
    Fixed64(u64),
    Fixed32(u32),
    Bytes(&'a [u8]),
}

fn varint(buf: &[u8], pos: &mut usize) -> Option<u64> {
    let mut v = 0u64;
    for shift in (0..70).step_by(7) {
        let b = *buf.get(*pos)?;
        *pos += 1;
        if shift < 64 {
            v |= u64::from(b & 0x7f) << shift;
        }
        if b & 0x80 == 0 {
            return Some(v);
        }
    }
    None
}

/// Decode every field of one message. `None` if the bytes are not valid wire format.
pub fn fields(buf: &[u8]) -> Option<Vec<(u32, Value<'_>)>> {
    let mut out = Vec::new();
    let mut pos = 0;
    while pos < buf.len() {
        let tag = varint(buf, &mut pos)?;
        let num = u32::try_from(tag >> 3).ok().filter(|n| *n > 0)?;
        let v = match tag & 7 {
            0 => Value::Varint(varint(buf, &mut pos)?),
            1 => {
                let b = buf.get(pos..pos.checked_add(8)?)?;
                pos += 8;
                Value::Fixed64(u64::from_le_bytes(b.try_into().ok()?))
            }
            2 => {
                let len = usize::try_from(varint(buf, &mut pos)?).ok()?;
                let b = buf.get(pos..pos.checked_add(len)?)?;
                pos += len;
                Value::Bytes(b)
            }
            5 => {
                let b = buf.get(pos..pos.checked_add(4)?)?;
                pos += 4;
                Value::Fixed32(u32::from_le_bytes(b.try_into().ok()?))
            }
            _ => return None,
        };
        out.push((num, v));
    }
    Some(out)
}

/// First value at a field path such as `[19, 2]`, descending through
/// length-delimited submessages. Repeated fields: the first occurrence that
/// leads to a value wins.
pub fn get<'a>(buf: &'a [u8], path: &[u32]) -> Option<Value<'a>> {
    get_at(buf, path, 0)
}

fn get_at<'a>(buf: &'a [u8], path: &[u32], depth: usize) -> Option<Value<'a>> {
    if depth > MAX_DEPTH {
        return None;
    }
    let (first, rest) = path.split_first()?;
    for (n, v) in fields(buf)? {
        if n != *first {
            continue;
        }
        if rest.is_empty() {
            return Some(v);
        }
        if let Value::Bytes(b) = v {
            if let Some(found) = get_at(b, rest, depth + 1) {
                return Some(found);
            }
        }
    }
    None
}

pub fn get_bytes<'a>(buf: &'a [u8], path: &[u32]) -> Option<&'a [u8]> {
    match get(buf, path)? {
        Value::Bytes(b) => Some(b),
        _ => None,
    }
}

pub fn get_str<'a>(buf: &'a [u8], path: &[u32]) -> Option<&'a str> {
    std::str::from_utf8(get_bytes(buf, path)?).ok()
}

pub fn get_varint(buf: &[u8], path: &[u32]) -> Option<u64> {
    match get(buf, path)? {
        Value::Varint(v) => Some(v),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn enc_varint(mut v: u64, out: &mut Vec<u8>) {
        loop {
            let b = (v & 0x7f) as u8;
            v >>= 7;
            if v == 0 {
                out.push(b);
                return;
            }
            out.push(b | 0x80);
        }
    }
    fn bytes_field(n: u32, b: &[u8]) -> Vec<u8> {
        let mut o = Vec::new();
        enc_varint(u64::from(n) << 3 | 2, &mut o);
        enc_varint(b.len() as u64, &mut o);
        o.extend_from_slice(b);
        o
    }

    #[test]
    fn reads_all_wire_types_and_paths() {
        let mut inner = Vec::new();
        enc_varint(2 << 3, &mut inner);
        enc_varint(300, &mut inner);
        let mut m = bytes_field(19, &[bytes_field(2, b"hi"), inner].concat());
        enc_varint(7 << 3 | 1, &mut m);
        m.extend_from_slice(&5u64.to_le_bytes());
        enc_varint(8 << 3 | 5, &mut m);
        m.extend_from_slice(&6u32.to_le_bytes());
        assert_eq!(get_str(&m, &[19, 2]), Some("hi"));
        assert_eq!(get_varint(&m, &[19, 2]), None);
        assert_eq!(get(&m, &[7]), Some(Value::Fixed64(5)));
        assert_eq!(get(&m, &[8]), Some(Value::Fixed32(6)));
        assert_eq!(get(&m, &[19, 9]), None);
    }

    #[test]
    fn garbage_never_panics() {
        for bad in [
            &[0x0a, 0xff][..],
            &[0x80; 20][..],
            &[0x00][..],
            &[0x0f][..],
            &[0x0a, 0x05, 1][..],
            &[0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0xff, 0x7f][..],
        ] {
            assert!(fields(bad).is_none());
            assert!(get(bad, &[1, 2]).is_none());
        }
        let mut deep = b"x".to_vec();
        for _ in 0..100 {
            deep = bytes_field(1, &deep);
        }
        assert!(get(&deep, &[1; 50]).is_none());
        assert!(fields(&[]).is_some_and(|f| f.is_empty()));
    }
}
