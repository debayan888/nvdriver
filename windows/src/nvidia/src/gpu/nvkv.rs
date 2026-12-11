//! Zero-allocation NVKV key/value wire codec for R620 GMCAPI initialization.
//! Layout source: NVIDIA open modules f6913565 `libraries/nvkv/nvkv.h`
//! and `nvkv.c`. Byte access avoids alignment assumptions and unsafe casts.

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Error {
    BufferTooSmall,
    BadLength,
    InvalidIndex,
    InvalidOpcode,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Width {
    U8,
    U32,
    U64,
}

impl Width {
    const fn bytes(self) -> usize {
        match self {
            Self::U8 => 1,
            Self::U32 => 4,
            Self::U64 => 8,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    U32(u32),
    U64(u64),
    Array { width: Width, bytes: &'a [u8] },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Entry<'a> {
    /// Sequential keys may increment beyond the instruction's initial 16 bits,
    /// matching the reference decoder's wide key counter.
    pub key: u64,
    pub index: u16,
    pub value: Value<'a>,
}

pub struct Writer<'a> {
    output: &'a mut [u8],
    position: usize,
}

impl<'a> Writer<'a> {
    pub fn new(output: &'a mut [u8]) -> Self {
        Self {
            output,
            position: 0,
        }
    }

    pub fn encoded(&self) -> &[u8] {
        &self.output[..self.position]
    }

    /// Reserve one complete instruction before changing bytes or advancing the
    /// writer. Padding is deterministic and ignored by the reference decoder.
    fn reserve(
        &mut self,
        key: u16,
        index: u16,
        opcode: u8,
        count: u32,
        bytes: usize,
    ) -> Result<usize, Error> {
        if index > 0xfff {
            return Err(Error::InvalidIndex);
        }
        let padded = bytes.checked_add(7).ok_or(Error::BadLength)? & !7;
        let end = self
            .position
            .checked_add(8)
            .and_then(|v| v.checked_add(padded))
            .ok_or(Error::BadLength)?;
        if end > self.output.len() {
            return Err(Error::BufferTooSmall);
        }
        let header = u64::from(key)
            | (u64::from(index) << 16)
            | (u64::from(opcode) << 28)
            | (u64::from(count) << 32);
        self.output[self.position..self.position + 8].copy_from_slice(&header.to_le_bytes());
        let data = self.position + 8;
        for byte in &mut self.output[data..end] {
            *byte = core::hint::black_box(0);
        }
        self.position = end;
        Ok(data)
    }

    pub fn u32(&mut self, key: u16, index: u16, value: u32) -> Result<(), Error> {
        self.reserve(key, index, 0, value, 0)?;
        Ok(())
    }

    fn words32(&mut self, key: u16, index: u16, values: &[u32], opcode: u8) -> Result<(), Error> {
        let count = u32::try_from(values.len()).map_err(|_| Error::BadLength)?;
        let bytes = values.len().checked_mul(4).ok_or(Error::BadLength)?;
        let start = self.reserve(key, index, opcode, count, bytes)?;
        for (i, value) in values.iter().enumerate() {
            self.output[start + i * 4..start + i * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }

    fn words64(&mut self, key: u16, index: u16, values: &[u64], opcode: u8) -> Result<(), Error> {
        let count = u32::try_from(values.len()).map_err(|_| Error::BadLength)?;
        let bytes = values.len().checked_mul(8).ok_or(Error::BadLength)?;
        let start = self.reserve(key, index, opcode, count, bytes)?;
        for (i, value) in values.iter().enumerate() {
            self.output[start + i * 8..start + i * 8 + 8].copy_from_slice(&value.to_le_bytes());
        }
        Ok(())
    }

    pub fn sequence32(&mut self, key: u16, index: u16, values: &[u32]) -> Result<(), Error> {
        if let [value] = values {
            self.u32(key, index, *value)
        } else {
            self.words32(key, index, values, 1)
        }
    }

    pub fn sequence64(&mut self, key: u16, index: u16, values: &[u64]) -> Result<(), Error> {
        self.words64(key, index, values, 2)
    }

    pub fn array8(&mut self, key: u16, index: u16, values: &[u8]) -> Result<(), Error> {
        let count = u32::try_from(values.len()).map_err(|_| Error::BadLength)?;
        let start = self.reserve(key, index, 3, count, values.len())?;
        for (dest, source) in self.output[start..start + values.len()]
            .iter_mut()
            .zip(values)
        {
            *dest = core::hint::black_box(*source);
        }
        Ok(())
    }

    pub fn array32(&mut self, key: u16, index: u16, values: &[u32]) -> Result<(), Error> {
        self.words32(key, index, values, 4)
    }

    pub fn array64(&mut self, key: u16, index: u16, values: &[u64]) -> Result<(), Error> {
        self.words64(key, index, values, 5)
    }
}

struct Sequence<'a> {
    key: u64,
    index: u16,
    width: Width,
    bytes: &'a [u8],
}

pub struct Decoder<'a> {
    remaining: &'a [u8],
    sequence: Option<Sequence<'a>>,
}

impl<'a> Decoder<'a> {
    pub fn new(bytes: &'a [u8]) -> Result<Self, Error> {
        if !bytes.len().is_multiple_of(8) {
            return Err(Error::BadLength);
        }
        Ok(Self {
            remaining: bytes,
            sequence: None,
        })
    }

    /// A malformed instruction ends iteration after returning its error once.
    pub fn next_entry(&mut self) -> Result<Option<Entry<'a>>, Error> {
        let result = self.decode_next();
        if result.is_err() {
            self.remaining = &[];
            self.sequence = None;
        }
        result
    }

    fn decode_next(&mut self) -> Result<Option<Entry<'a>>, Error> {
        loop {
            if let Some(sequence) = &mut self.sequence {
                if !sequence.bytes.is_empty() {
                    let width = sequence.width.bytes();
                    let (value, rest) = sequence.bytes.split_at(width);
                    let value = match sequence.width {
                        Width::U32 => Value::U32(u32::from_le_bytes(value.try_into().unwrap())),
                        Width::U64 => Value::U64(u64::from_le_bytes(value.try_into().unwrap())),
                        Width::U8 => return Err(Error::InvalidOpcode),
                    };
                    let entry = Entry {
                        key: sequence.key,
                        index: sequence.index,
                        value,
                    };
                    sequence.key += 1;
                    sequence.bytes = rest;
                    return Ok(Some(entry));
                }
                self.sequence = None;
            }
            if self.remaining.is_empty() {
                return Ok(None);
            }
            let instruction = u64::from_le_bytes(self.remaining[..8].try_into().unwrap());
            let key = instruction & 0xffff;
            let index = ((instruction >> 16) & 0xfff) as u16;
            let opcode = ((instruction >> 28) & 0xf) as u8;
            let count = (instruction >> 32) as u32;
            self.remaining = &self.remaining[8..];
            if opcode == 0 {
                return Ok(Some(Entry {
                    key,
                    index,
                    value: Value::U32(count),
                }));
            }
            let width = match opcode {
                1 | 4 => Width::U32,
                2 | 5 => Width::U64,
                3 => Width::U8,
                _ => return Err(Error::InvalidOpcode),
            };
            let bytes = (count as usize)
                .checked_mul(width.bytes())
                .ok_or(Error::BadLength)?;
            let padded = bytes.checked_add(7).ok_or(Error::BadLength)? & !7;
            let data = self.remaining.get(..bytes).ok_or(Error::BufferTooSmall)?;
            self.remaining = self.remaining.get(padded..).ok_or(Error::BufferTooSmall)?;
            if opcode <= 2 {
                self.sequence = Some(Sequence {
                    key,
                    index,
                    width,
                    bytes: data,
                });
            } else {
                return Ok(Some(Entry {
                    key,
                    index,
                    value: Value::Array { width, bytes: data },
                }));
            }
        }
    }
}
