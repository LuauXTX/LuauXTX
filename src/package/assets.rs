//! Codec 2 stores independently seekable zlib blocks. Offsets are relative
//! to a file's stored data, so a range only needs the intersecting blocks.
use super::{Bundle, Result};
use flate2::{Compression, Decompress, FlushDecompress, Status, write::ZlibEncoder};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use std::{
    borrow::Cow,
    io::{self, Write},
    ops::Range,
};

const BLOCK: usize = 256 * 1024;

#[derive(Deserialize, Serialize, Default)]
pub(super) struct Record {
    pub(super) offset: usize,
    pub(super) length: usize,
    pub(super) module: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(super) blocks: Vec<u32>,
    // Only compressed Luau bytecode is needed during bundle validation.
    #[serde(skip)]
    pub(super) decoded: Option<Box<[u8]>>,
}

impl Record {
    pub(super) fn append(
        data: &mut Vec<u8>,
        bytes: &[u8],
        module: bool,
        compress: bool,
    ) -> Result<Self> {
        let mut record = Self {
            offset: data.len(),
            length: bytes.len(),
            module,
            ..Self::default()
        };
        if compress {
            for chunk in bytes.chunks(BLOCK) {
                let mut encoder = ZlibEncoder::new(&mut *data, Compression::default());
                encoder
                    .write_all(chunk)
                    .and_then(|()| encoder.finish())
                    .map_err(|e| e.to_string())?;
                record.blocks.push((data.len() - record.offset) as u32);
            }
        } else {
            data.extend_from_slice(bytes);
        }
        Ok(record)
    }

    pub(super) fn stored_len(&self) -> usize {
        self.blocks.last().map_or(self.length, |n| *n as usize)
    }

    pub(super) fn validate(&mut self, bytes: &[u8], blocked: bool) -> Result<()> {
        if !self.blocks.is_empty() {
            if !blocked
                || self.blocks.len() != self.length.div_ceil(BLOCK)
                || self.blocks[0] == 0
                || self.blocks.windows(2).any(|w| w[0] >= w[1])
            {
                return Err("invalid compressed block index".into());
            }
            if self.module {
                let asset = Asset {
                    record: self,
                    bytes,
                    legacy: false,
                };
                self.decoded = Some(
                    asset
                        .read(0..self.length)
                        .map_err(|e| e.to_string())?
                        .into_owned()
                        .into_boxed_slice(),
                );
            }
        }
        Ok(())
    }

    pub(super) fn data<'a>(&'a self, body: &'a [u8]) -> &'a [u8] {
        self.decoded
            .as_deref()
            .unwrap_or_else(|| &body[self.offset..self.offset + self.stored_len()])
    }
}

pub(crate) struct Asset<'a> {
    record: &'a Record,
    bytes: &'a [u8],
    legacy: bool,
}

impl Bundle {
    pub(crate) fn asset(&self, name: &str) -> Option<Asset<'_>> {
        let record = self.index.files.get(name).filter(|r| !r.module)?;
        Some(Asset {
            record,
            bytes: record.data(&self.bytes[self.start..]),
            legacy: self.legacy_compressed,
        })
    }
}

impl Asset<'_> {
    pub(crate) fn size(&self) -> usize {
        self.record.length
    }
    pub(crate) fn compressed(&self) -> bool {
        self.legacy || !self.record.blocks.is_empty()
    }
    pub(crate) fn stored_size(&self) -> Option<usize> {
        (!self.legacy).then(|| self.record.stored_len())
    }

    fn visit(
        &self,
        range: Range<usize>,
        mut consume: impl FnMut(&[u8]) -> io::Result<()>,
    ) -> io::Result<()> {
        if range.is_empty() {
            return Ok(());
        }
        let ends = &self.record.blocks;
        if ends.is_empty() {
            for bytes in self.bytes[range].chunks(BLOCK) {
                consume(bytes)?;
            }
            return Ok(());
        }
        let mut buffer = vec![0; self.size().min(BLOCK) + 1];
        let mut decoder = Decompress::new(true);
        for i in range.start / BLOCK..range.end.div_ceil(BLOCK) {
            let base = i * BLOCK;
            let len = (self.size() - base).min(BLOCK);
            let start = if i == 0 { 0 } else { ends[i - 1] as usize };
            let input = &self.bytes[start..ends[i] as usize];
            if i != range.start / BLOCK {
                decoder.reset(true);
            }
            // Require the zlib end marker, exactly the indexed number of
            // output bytes and no trailing input. Never grow on corrupt data.
            let status =
                decoder.decompress(input, &mut buffer[..len + 1], FlushDecompress::Finish)?;
            if status != Status::StreamEnd
                || decoder.total_in() != input.len() as u64
                || decoder.total_out() != len as u64
            {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidData,
                    "invalid compressed asset block",
                ));
            }
            consume(&buffer[range.start.saturating_sub(base)..(range.end - base).min(len)])?;
        }
        Ok(())
    }

    pub(crate) fn read(&self, range: Range<usize>) -> io::Result<Cow<'_, [u8]>> {
        if range.start > range.end || range.end > self.size() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "asset range out of bounds",
            ));
        }
        if self.record.blocks.is_empty() {
            return Ok(Cow::Borrowed(&self.bytes[range]));
        }
        let mut result = Vec::with_capacity(range.len());
        self.visit(range, |bytes| {
            result.extend_from_slice(bytes);
            Ok(())
        })?;
        Ok(Cow::Owned(result))
    }

    pub(crate) fn chunks(&self, consume: impl FnMut(&[u8]) -> io::Result<()>) -> io::Result<()> {
        self.visit(0..self.size(), consume)
    }

    fn digest<D: Digest>(&self) -> io::Result<String> {
        use std::fmt::Write;
        let mut hash = D::new();
        self.chunks(|bytes| {
            hash.update(bytes);
            Ok(())
        })?;
        let mut hex = String::with_capacity(<D as Digest>::output_size() * 2);
        for byte in hash.finalize() {
            write!(hex, "{byte:02x}").unwrap();
        }
        Ok(hex)
    }

    pub(crate) fn hash(&self, algorithm: &str) -> io::Result<String> {
        match algorithm {
            "sha224" => self.digest::<Sha224>(),
            "sha256" => self.digest::<Sha256>(),
            "sha384" => self.digest::<Sha384>(),
            "sha512" => self.digest::<Sha512>(),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "unsupported hash algorithm",
            )),
        }
    }
}
