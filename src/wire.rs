pub struct Reader<'a> {
    pub bytes: &'a [u8],
    pub pos: usize,
}

impl<'a> Reader<'a> {
    pub fn new(bytes: &'a [u8]) -> Self {
        Self { bytes, pos: 0 }
    }

    pub fn done(&self) -> bool {
        self.pos == self.bytes.len()
    }

    pub fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        let slice = self.bytes.get(self.pos..end)?;
        self.pos = end;
        Some(slice)
    }

    pub fn copy(&mut self, out: &mut Vec<u8>, n: usize) -> Option<()> {
        out.extend_from_slice(self.take(n)?);
        Some(())
    }

    pub fn rest(&mut self, out: &mut Vec<u8>) {
        out.extend_from_slice(&self.bytes[self.pos..]);
        self.pos = self.bytes.len();
    }

    pub fn byte(&mut self) -> Option<u8> {
        let b = *self.bytes.get(self.pos)?;
        self.pos += 1;
        Some(b)
    }

    pub fn flag(&mut self) -> Option<bool> {
        match self.byte()? {
            0 => Some(false),
            1 => Some(true),
            _ => None,
        }
    }

    pub fn count_byte_flags(&mut self, mask: u8) -> Option<u8> {
        let value = self.byte()?;
        (value & !mask == 0).then_some(value)
    }

    pub fn int(&mut self) -> Option<i32> {
        Some(i32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn float(&mut self) -> Option<f32> {
        Some(f32::from_be_bytes(self.take(4)?.try_into().ok()?))
    }

    pub fn double(&mut self) -> Option<f64> {
        Some(f64::from_be_bytes(self.take(8)?.try_into().ok()?))
    }

    pub fn copy_var(&mut self, out: &mut Vec<u8>) -> Option<i32> {
        let value = self.var()?;
        var(out, value);
        Some(value)
    }

    pub fn copy_count(&mut self, out: &mut Vec<u8>, max: usize) -> Option<usize> {
        let n = self.count(max)?;
        var(out, n as i32);
        Some(n)
    }

    fn unsigned(&mut self, bits: u32) -> Option<u64> {
        let mut n = 0;
        for shift in (0..bits).step_by(7) {
            let b = self.byte()?;
            if bits - shift <= 7 && b >= 1 << (bits - shift) {
                return None;
            }
            n |= u64::from(b & 127) << shift;
            if b < 128 {
                return Some(n);
            }
        }
        None
    }

    pub fn var(&mut self) -> Option<i32> {
        Some(self.unsigned(32)? as i32)
    }

    pub fn long(&mut self) -> Option<i64> {
        Some(self.unsigned(64)? as i64)
    }

    pub fn count(&mut self, max: usize) -> Option<usize> {
        let n = usize::try_from(self.var()?).ok()?;
        (n <= max).then_some(n)
    }

    pub fn blob(&mut self) -> Option<&'a [u8]> {
        let n = self.count(self.bytes.len())?;
        self.take(n)
    }

    pub fn text(&mut self) -> Option<&'a str> {
        std::str::from_utf8(self.blob()?).ok()
    }

    pub fn lp_vector(&mut self) -> Option<&'a [u8]> {
        let start = self.pos;
        let head = self.byte()?;
        if head != 0 {
            self.take(5)?;
            if head & 4 != 0 {
                self.var()?;
            }
        }
        Some(&self.bytes[start..self.pos])
    }

    pub fn tag(&mut self) -> Option<&'a [u8]> {
        let start = self.pos;
        let kind = self.byte()?;
        self.skip_tag(kind, 0)?;
        Some(&self.bytes[start..self.pos])
    }

    pub fn name(&mut self) -> Option<&'a [u8]> {
        let n = u16::from_be_bytes(self.take(2)?.try_into().ok()?);
        self.take(n as usize)
    }

    pub fn string_field(&self, key: &[u8], depth: usize) -> Option<&'a str> {
        let mut r = Self::new(&self.bytes[self.pos..]);
        loop {
            let kind = r.byte()?;
            if kind == 0 {
                return None;
            }
            if r.name()? == key && kind == 8 {
                return std::str::from_utf8(r.name()?).ok();
            }
            r.skip_tag(kind, depth)?;
        }
    }

    pub fn skip_tag(&mut self, kind: u8, depth: usize) -> Option<()> {
        if depth > 64 {
            return None;
        }
        match kind {
            0 => (),
            1..=6 => {
                self.take([0, 1, 2, 4, 8, 4, 8][kind as usize])?;
            }
            7 | 11 | 12 => {
                let n = usize::try_from(self.int()?).ok()?;
                let width = match kind {
                    7 => 1,
                    11 => 4,
                    _ => 8,
                };
                self.take(n.checked_mul(width)?)?;
            }
            8 => {
                self.name()?;
            }
            9 => {
                let element = self.byte()?;
                let n = usize::try_from(self.int()?).ok()?;
                if n > self.bytes.len() - self.pos || (n > 0 && element == 0) {
                    return None;
                }
                for _ in 0..n {
                    self.skip_tag(element, depth + 1)?;
                }
            }
            10 => loop {
                let child = self.byte()?;
                if child == 0 {
                    break;
                }
                self.name()?;
                self.skip_tag(child, depth + 1)?;
            },
            _ => return None,
        }
        Some(())
    }
}

pub fn var(out: &mut Vec<u8>, n: i32) {
    long(out, n as u32 as i64);
}

pub fn long(out: &mut Vec<u8>, n: i64) {
    let mut value = n as u64;
    while value >= 128 {
        out.push(value as u8 | 128);
        value >>= 7;
    }
    out.push(value as u8);
}

pub fn blob(out: &mut Vec<u8>, bytes: &[u8]) {
    var(out, bytes.len() as i32);
    out.extend_from_slice(bytes);
}

pub fn text(out: &mut Vec<u8>, s: &str) {
    blob(out, s.as_bytes());
}

pub fn name(out: &mut Vec<u8>, bytes: &[u8]) -> Option<()> {
    out.extend_from_slice(&u16::try_from(bytes.len()).ok()?.to_be_bytes());
    out.extend_from_slice(bytes);
    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minecraft_signed_integers() {
        let mut buf = Vec::new();
        var(&mut buf, -1);
        assert_eq!(buf, [255, 255, 255, 255, 15]);
        for x in [i32::MIN, -1, 0, 127, 128, i32::MAX] {
            buf.clear();
            var(&mut buf, x);
            assert_eq!(Reader::new(&buf).var(), Some(x));
        }
        for x in [i64::MIN, -1, 0, 128, 23999, 1 << 45, i64::MAX] {
            buf.clear();
            long(&mut buf, x);
            assert_eq!(Reader::new(&buf).long(), Some(x));
        }
        assert_eq!(Reader::new(&[128; 6]).var(), None);
        assert_eq!(Reader::new(&[255; 10]).long(), None);
        assert_eq!(Reader::new(&[128]).var(), None);
    }

    #[test]
    fn unnamed_compounds_stop_at_their_end_tag() {
        let mut r = Reader::new(&[10, 0, 0, 10, 8, 0, 1, 97, 0, 1, 98, 0]);
        assert_eq!(r.tag(), Some(&[10, 0][..]));
        assert_eq!(r.byte(), Some(0));
        assert_eq!(r.tag().unwrap().len(), 9);
        assert!(r.done());
        assert!(Reader::new(&[9, 0, 127, 255, 255, 255]).tag().is_none());
    }
}
