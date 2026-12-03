//! QCSparse unsparse — python parity of edlclient/Library/sparse.py.
//! Supports chunk types RAW (0xCAC1), FILL (0xCAC2), DONT_CARE (0xCAC3) and
//! CRC32 (0xCAC4) with the same validation errors as python.

const MAX_HEADER_SIZE: usize = 0x1C;

#[derive(Debug)]
pub struct QcSparse<'a> {
    data: &'a [u8],
    pos: usize,
    pub total_blks: u32,
    pub total_chunks: u32,
    blk_sz: u32,
    chunk_hdr_sz: u32,
    // pending unsparse output not yet consumed by read()
    tmpdata: Vec<u8>,
    tmp_offset: usize,
    pub offset: u32,
}

fn rd_u32(d: &[u8], off: usize) -> Option<u32> {
    if d.len() < off + 4 {
        return None;
    }
    Some(u32::from_le_bytes([d[off], d[off + 1], d[off + 2], d[off + 3]]))
}

fn rd_u16(d: &[u8], off: usize) -> Option<u16> {
    if d.len() < off + 2 {
        return None;
    }
    Some(u16::from_le_bytes([d[off], d[off + 1]]))
}

impl<'a> QcSparse<'a> {
    /// python readheader (sparse.py:44-69): validate magic + header/chunk sizes.
    /// `data` is the FULL file; the header is its first 28 bytes.
    pub fn readheader(data: &'a [u8]) -> Result<Self, String> {
        if data.len() < MAX_HEADER_SIZE {
            return Err(format!(
                "The file header size was expected to be 28, but is {}.",
                data.len()
            ));
        }
        let head = &data[..MAX_HEADER_SIZE];
        let magic = rd_u32(head, 0).unwrap_or(0);
        // python unpack "<I4H4I" (28 bytes) over the real AOSP sparse header:
        // magic u32@0, major u16@4, minor u16@6, file_hdr_sz u16@8,
        // chunk_hdr_sz u16@10, blk_sz u32@12, total_blks u32@16,
        // total_chunks u32@20, checksum u32@24.
        let file_hdr_sz = rd_u16(head, 8).unwrap_or(0) as u32;
        let chunk_hdr_sz = rd_u16(head, 10).unwrap_or(0) as u32;
        let blk_sz = rd_u32(head, 12).unwrap_or(0);
        let total_blks = rd_u32(head, 16).unwrap_or(0);
        let total_chunks = rd_u32(head, 20).unwrap_or(0);
        let _major = rd_u16(head, 4).unwrap_or(0);
        let _minor = rd_u16(head, 6).unwrap_or(0);
        if magic != 0xED26FF3A {
            return Err("not a QCSparse image".into());
        }
        if file_hdr_sz != 28 {
            return Err(format!(
                "The file header size was expected to be 28, but is {file_hdr_sz}."
            ));
        }
        if chunk_hdr_sz != 12 {
            return Err(format!(
                "The chunk header size was expected to be 12, but is {chunk_hdr_sz}."
            ));
        }
        // The caller passes the FULL file; body starts after the header.
        Ok(QcSparse {
            data,
            pos: MAX_HEADER_SIZE,
            total_blks,
            total_chunks,
            blk_sz,
            chunk_hdr_sz,
            tmpdata: Vec::new(),
            tmp_offset: 0,
            offset: 0,
        })
    }

    /// python unsparse (sparse.py:118-163): decode the next chunk.
    /// Returns Ok(None) for CRC32 chunks (zero output), Err on malformed data.
    fn unsparse(&mut self) -> Result<Option<Vec<u8>>, String> {
        if self.pos + self.chunk_hdr_sz as usize > self.data.len() {
            return Err("truncated chunk header".into());
        }
        let hdr = &self.data[self.pos..self.pos + self.chunk_hdr_sz as usize];
        let chunk_type = rd_u16(hdr, 0).unwrap_or(0);
        let chunk_sz = rd_u32(hdr, 4).unwrap_or(0);
        let total_sz = rd_u32(hdr, 8).unwrap_or(0);
        let data_sz = total_sz.saturating_sub(12) as usize;
        self.pos += self.chunk_hdr_sz as usize;

        match chunk_type {
            0xCAC1 => {
                if data_sz != (chunk_sz * self.blk_sz) as usize {
                    return Err(format!(
                        "Raw chunk input size ({data_sz}) does not match output size ({})",
                        chunk_sz * self.blk_sz
                    ));
                }
                if self.pos + data_sz > self.data.len() {
                    return Err("truncated raw chunk".into());
                }
                let out = self.data[self.pos..self.pos + data_sz].to_vec();
                self.pos += data_sz;
                self.offset += chunk_sz;
                Ok(Some(out))
            }
            0xCAC2 => {
                if data_sz != 4 {
                    return Err(format!(
                        "Fill chunk should have 4 bytes of fill, but this has {data_sz}"
                    ));
                }
                if self.pos + 4 > self.data.len() {
                    return Err("truncated fill chunk".into());
                }
                let fill = self.data[self.pos..self.pos + 4].to_vec();
                self.pos += 4;
                let out = fill.repeat((chunk_sz * self.blk_sz / 4) as usize);
                self.offset += chunk_sz;
                Ok(Some(out))
            }
            0xCAC3 => {
                let out = vec![0u8; (chunk_sz * self.blk_sz) as usize];
                self.offset += chunk_sz;
                Ok(Some(out))
            }
            0xCAC4 => {
                if data_sz != 4 {
                    return Err(format!(
                        "CRC32 chunk should have 4 bytes of CRC, but this has {data_sz}"
                    ));
                }
                self.pos += 4;
                Ok(None) // "Unverified CRC32" — no output bytes
            }
            _ => Err(format!("Unknown chunk type 0x{chunk_type:04X}")),
        }
    }

    /// python getsize (sparse.py:165-176): total unsparse output length.
    pub fn getsize(&mut self) -> Result<u64, String> {
        let save = self.pos;
        self.pos = MAX_HEADER_SIZE;
        let mut length: u64 = 0;
        let mut chunk = 0u32;
        while chunk < self.total_chunks {
            let start = self.pos;
            match self.unsparse() {
                Ok(Some(d)) => length += d.len() as u64,
                Ok(None) => {}
                Err(e) => {
                    self.pos = save;
                    return Err(e);
                }
            }
            let _ = start;
            chunk += 1;
        }
        self.pos = save;
        Ok(length)
    }

    /// python read (sparse.py:178-204): return exactly `length` bytes of
    /// unsparse output, buffering chunk output as needed.
    pub fn read(&mut self, length: usize) -> Result<Vec<u8>, String> {
        // consume from the buffer first
        if self.tmp_offset + length <= self.tmpdata.len() {
            let t = self.tmpdata[self.tmp_offset..self.tmp_offset + length].to_vec();
            self.tmp_offset += length;
            // python prunes tmpdata at MAX_STORE_SIZE (2 GB); we prune at 512 MB
            if self.tmp_offset >= 512 * 1024 * 1024 {
                self.tmpdata.drain(..self.tmp_offset);
                self.tmp_offset = 0;
            }
            return Ok(t);
        }
        while self.tmp_offset + length > self.tmpdata.len() {
            match self.unsparse()? {
                Some(d) => self.tmpdata.extend_from_slice(&d),
                None => continue, // CRC32 chunk: no output, keep going
            }
        }
        let t = self.tmpdata[self.tmp_offset..self.tmp_offset + length].to_vec();
        self.tmp_offset += length;
        Ok(t)
    }

    /// True when all chunks have been consumed (read() would block/loop).
    pub fn exhausted(&self) -> bool {
        self.pos >= self.data.len()
    }
}

/// Convenience: read `length` unsparse bytes from a sparse file in memory.
pub fn unsparse_bytes(data: &[u8], length: usize) -> Result<Vec<u8>, String> {
    let mut sp = QcSparse::readheader(data)?;
    sp.read(length)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_sparse(chunks: &[(u16, u32, Vec<u8>)], blk_sz: u32) -> Vec<u8> {
        let mut v = Vec::new();
        v.extend_from_slice(&0xED26FF3Au32.to_le_bytes()); // magic u32 @0
        v.extend_from_slice(&1u16.to_le_bytes()); // major u16 @4
        v.extend_from_slice(&0u16.to_le_bytes()); // minor u16 @6
        v.extend_from_slice(&28u16.to_le_bytes()); // file_hdr_sz u16 @8
        v.extend_from_slice(&12u16.to_le_bytes()); // chunk_hdr_sz u16 @10
        v.extend_from_slice(&blk_sz.to_le_bytes()); // blk_sz u32 @12
        let total_blks: u32 = chunks.iter().map(|c| c.1).sum();
        v.extend_from_slice(&total_blks.to_le_bytes()); // total_blks u32 @16
        v.extend_from_slice(&(chunks.len() as u32).to_le_bytes()); // total_chunks u32 @20
        v.extend_from_slice(&0u32.to_le_bytes()); // checksum u32 @24
        for (ctype, chunk_sz, payload) in chunks {
            let total_sz = 12u32 + payload.len() as u32;
            v.extend_from_slice(&ctype.to_le_bytes());
            v.extend_from_slice(&0u16.to_le_bytes()); // reserved
            v.extend_from_slice(&chunk_sz.to_le_bytes());
            v.extend_from_slice(&total_sz.to_le_bytes());
            v.extend_from_slice(payload);
        }
        v
    }

    #[test]
    fn test_reject_non_sparse() {
        let raw = vec![0u8; 64];
        assert!(QcSparse::readheader(&raw).is_err());
        assert!(QcSparse::readheader(b"not sparse at all").is_err());
    }

    #[test]
    fn test_raw_fill_dontcare() {
        let blk = 4096u32;
        let raw_payload = vec![0xABu8; 2 * blk as usize]; // chunk_sz=2 blocks of raw data
        let fill_payload = 0x12345678u32.to_le_bytes().to_vec();
        let crc_payload = 0xDEADBEEFu32.to_le_bytes().to_vec();
        let img = build_sparse(
            &[
                (0xCAC1, 2, raw_payload),                       // 2 raw blocks
                (0xCAC2, 3, fill_payload),                      // 3 fill blocks
                (0xCAC3, 1, vec![]),                            // 1 dont-care block
                (0xCAC4, 0, crc_payload),                       // CRC, no output
            ],
            blk,
        );
        let mut sp = QcSparse::readheader(&img).unwrap();
        let sz = sp.getsize().unwrap();
        assert_eq!(sz, 6 * blk as u64);
        let out = sp.read(6 * blk as usize).unwrap();
        assert_eq!(&out[..blk as usize], &[0xAB; 4096][..]);
        // fill repeated
        assert_eq!(&out[2 * blk as usize..2 * blk as usize + 4], &0x12345678u32.to_le_bytes());
        // dont-care zeros
        assert_eq!(&out[5 * blk as usize..6 * blk as usize], &[0u8; 4096][..]);
    }

    #[test]
    fn test_read_in_odd_chunks() {
        let blk = 4096u32;
        let raw_payload: Vec<u8> = (0..blk as usize).map(|i| (i % 251) as u8).collect();
        let img = build_sparse(&[(0xCAC1, 1, raw_payload.clone())], blk);
        let mut sp = QcSparse::readheader(&img).unwrap();
        // consume 1000 bytes at a time
        let mut got = Vec::new();
        while got.len() < blk as usize {
            let n = (blk as usize - got.len()).min(1000);
            got.extend_from_slice(&sp.read(n).unwrap());
        }
        assert_eq!(got, raw_payload);
    }

    #[test]
    fn test_bad_raw_chunk_size() {
        let img = build_sparse(&[(0xCAC1, 2, vec![0u8; 100])], 4096);
        let mut sp = QcSparse::readheader(&img).unwrap();
        assert!(sp.getsize().is_err());
    }

    #[test]
    fn test_truncated_raw_chunk() {
        let mut img = build_sparse(&[(0xCAC1, 1, vec![0u8; 4096])], 4096);
        img.truncate(img.len() - 100);
        let mut sp = QcSparse::readheader(&img).unwrap();
        assert!(sp.read(4096).is_err());
    }
}
