//! Strict, dependency-free verification and extraction of the release ZIP.
//!
//! The archive must contain exactly the three regular root files named by the
//! signed manifest, no directories, links, extra entries, duplicates, paths or
//! encrypted/unsupported entries. Stored and raw-deflated entries are decoded
//! with a bounded DEFLATE reader, then each file's length and SHA-256 must
//! match the signed manifest before any bytes are returned.

use crate::sha256::sha256_hex;
use crate::update::{
    verify_staged_file, UpdateManifest, EXPECTED_ARCHIVE_FILES, MAX_ARCHIVE_BYTES,
};

const EOCD_SIGNATURE: u32 = 0x0605_4b50;
const CENTRAL_SIGNATURE: u32 = 0x0201_4b50;
const LOCAL_SIGNATURE: u32 = 0x0403_4b50;
const FLAG_DATA_DESCRIPTOR: u16 = 0x0008;
const FLAG_UTF8: u16 = 0x0800;
const METHOD_STORED: u16 = 0;
const METHOD_DEFLATE: u16 = 8;

fn u16_at(bytes: &[u8], offset: usize) -> Result<u16, String> {
    let slice = bytes
        .get(offset..offset + 2)
        .ok_or_else(|| "The update archive is truncated.".to_string())?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn u32_at(bytes: &[u8], offset: usize) -> Result<u32, String> {
    let slice = bytes
        .get(offset..offset + 4)
        .ok_or_else(|| "The update archive is truncated.".to_string())?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn find_end_of_central_directory(archive: &[u8]) -> Result<usize, String> {
    if archive.len() < 22 {
        return Err("The update archive is too small to be a ZIP file.".to_string());
    }
    let minimum = archive.len().saturating_sub(22 + 65_535);
    let mut index = archive.len() - 22;
    loop {
        if u32_at(archive, index)? == EOCD_SIGNATURE {
            let comment_len = u16_at(archive, index + 20)? as usize;
            if index + 22 + comment_len == archive.len() {
                return Ok(index);
            }
        }
        if index == minimum {
            break;
        }
        index -= 1;
    }
    Err("The update archive has no ZIP end-of-central-directory record.".to_string())
}

struct CentralEntry {
    name: String,
    method: u16,
    flags: u16,
    comp_size: u64,
    uncomp_size: u64,
    local_offset: u64,
}

fn parse_central_entry(archive: &[u8], offset: usize) -> Result<(CentralEntry, usize), String> {
    if u32_at(archive, offset)? != CENTRAL_SIGNATURE {
        return Err("The update archive central directory entry is invalid.".to_string());
    }
    let version_made = u16_at(archive, offset + 4)?;
    let flags = u16_at(archive, offset + 8)?;
    let method = u16_at(archive, offset + 10)?;
    let comp_size = u32_at(archive, offset + 20)? as u64;
    let uncomp_size = u32_at(archive, offset + 24)? as u64;
    let name_len = u16_at(archive, offset + 28)? as usize;
    let extra_len = u16_at(archive, offset + 30)? as usize;
    let comment_len = u16_at(archive, offset + 32)? as usize;
    let disk_start = u16_at(archive, offset + 34)?;
    let external_attr = u32_at(archive, offset + 38)?;
    let local_offset = u32_at(archive, offset + 42)? as u64;
    if flags & 0x0001 != 0 || flags & !(FLAG_DATA_DESCRIPTOR | FLAG_UTF8) != 0 {
        return Err("The update archive contains an encrypted or unsupported entry.".to_string());
    }
    if disk_start != 0 {
        return Err("The update archive spans multiple disks.".to_string());
    }
    if comp_size == u32::MAX as u64
        || uncomp_size == u32::MAX as u64
        || local_offset == u32::MAX as u64
    {
        return Err("ZIP64 update archives are not supported for release installs.".to_string());
    }
    if comp_size > MAX_ARCHIVE_BYTES || uncomp_size == 0 || uncomp_size > MAX_ARCHIVE_BYTES {
        return Err("The update archive entry size is out of bounds.".to_string());
    }
    let name_start = offset + 46;
    let name_bytes = archive
        .get(name_start..name_start + name_len)
        .ok_or_else(|| "The update archive is truncated.".to_string())?;
    let name = std::str::from_utf8(name_bytes)
        .map_err(|_| "The update archive has a non-UTF-8 entry name.".to_string())?
        .to_string();
    if name.is_empty()
        || name.contains('/')
        || name.contains('\\')
        || !EXPECTED_ARCHIVE_FILES.contains(&name.as_str())
    {
        return Err(format!(
            "The update archive contains unexpected or unsafe entry '{name}'."
        ));
    }
    // Reject directories, links and reparse entries in DOS or Unix attributes.
    if external_attr & 0x10 != 0 || external_attr & 0x400 != 0 {
        return Err(format!(
            "The update archive entry '{name}' is not a regular file."
        ));
    }
    if (version_made >> 8) == 3 {
        let mode = external_attr >> 16;
        if mode != 0 && (mode & 0xF000) != 0x8000 {
            return Err(format!(
                "The update archive entry '{name}' is not a regular file."
            ));
        }
    }
    let next = name_start
        .checked_add(name_len)
        .and_then(|value| value.checked_add(extra_len))
        .and_then(|value| value.checked_add(comment_len))
        .ok_or_else(|| "The update archive entry is out of bounds.".to_string())?;
    if next > archive.len() {
        return Err("The update archive is truncated.".to_string());
    }
    Ok((
        CentralEntry {
            name,
            method,
            flags,
            comp_size,
            uncomp_size,
            local_offset,
        },
        next,
    ))
}

fn entry_data<'a>(archive: &'a [u8], entry: &CentralEntry) -> Result<&'a [u8], String> {
    let local = entry.local_offset as usize;
    if u32_at(archive, local)? != LOCAL_SIGNATURE {
        return Err("The update archive local header is invalid.".to_string());
    }
    let local_flags = u16_at(archive, local + 6)?;
    let local_method = u16_at(archive, local + 8)?;
    if local_flags & 0x0001 != 0 || local_method != entry.method {
        return Err(
            "The update archive local header does not match its central entry.".to_string(),
        );
    }
    let name_len = u16_at(archive, local + 26)? as usize;
    let extra_len = u16_at(archive, local + 28)? as usize;
    let local_name = archive
        .get(local + 30..local + 30 + name_len)
        .ok_or_else(|| "The update archive is truncated.".to_string())?;
    if local_name != entry.name.as_bytes() {
        return Err("The update archive local name does not match its central entry.".to_string());
    }
    if entry.flags & FLAG_DATA_DESCRIPTOR == 0 {
        let local_comp = u32_at(archive, local + 18)? as u64;
        let local_uncomp = u32_at(archive, local + 22)? as u64;
        if local_comp != entry.comp_size || local_uncomp != entry.uncomp_size {
            return Err(
                "The update archive local sizes do not match its central entry.".to_string(),
            );
        }
    }
    let data_start = local
        .checked_add(30)
        .and_then(|value| value.checked_add(name_len))
        .and_then(|value| value.checked_add(extra_len))
        .ok_or_else(|| "The update archive entry is out of bounds.".to_string())?;
    let data_end = data_start
        .checked_add(entry.comp_size as usize)
        .ok_or_else(|| "The update archive entry is out of bounds.".to_string())?;
    archive
        .get(data_start..data_end)
        .ok_or_else(|| "The update archive entry data is truncated.".to_string())
}

/// Extracts the three release files in memory and verifies every file's length
/// and SHA-256 against the signed manifest. Nothing is written to disk.
pub fn extract_verified_release_files(
    archive: &[u8],
    manifest: &UpdateManifest,
) -> Result<Vec<(String, Vec<u8>)>, String> {
    if archive.is_empty() || archive.len() as u64 > MAX_ARCHIVE_BYTES + 1024 * 1024 {
        return Err("The update archive size is out of bounds.".to_string());
    }
    let eocd = find_end_of_central_directory(archive)?;
    let disk = u16_at(archive, eocd + 4)?;
    let central_disk = u16_at(archive, eocd + 6)?;
    let entries_on_disk = u16_at(archive, eocd + 8)?;
    let entries_total = u16_at(archive, eocd + 10)?;
    let central_size = u32_at(archive, eocd + 12)? as usize;
    let central_offset = u32_at(archive, eocd + 16)? as usize;
    if disk != 0 || central_disk != 0 || entries_on_disk != entries_total {
        return Err("The update archive spans multiple disks.".to_string());
    }
    if entries_total as usize != manifest.files.len()
        || entries_total as usize != EXPECTED_ARCHIVE_FILES.len()
    {
        return Err(format!(
            "The update archive must contain exactly {} root files.",
            EXPECTED_ARCHIVE_FILES.len()
        ));
    }
    if central_offset
        .checked_add(central_size)
        .is_none_or(|end| end != eocd)
    {
        return Err("The update archive central directory is out of bounds.".to_string());
    }
    let mut offset = central_offset;
    let mut extracted: Vec<(String, Vec<u8>)> = Vec::with_capacity(manifest.files.len());
    let mut seen = Vec::with_capacity(manifest.files.len());
    for _ in 0..entries_total {
        let (entry, next) = parse_central_entry(archive, offset)?;
        if seen.iter().any(|name: &String| name == &entry.name) {
            return Err(format!(
                "The update archive lists '{}' more than once.",
                entry.name
            ));
        }
        let Some(expected) = manifest.files.iter().find(|file| file.name == entry.name) else {
            return Err(format!(
                "The update archive contains unexpected entry '{}'.",
                entry.name
            ));
        };
        if entry.uncomp_size != expected.size_bytes {
            return Err(format!(
                "The update archive entry '{}' is {} bytes; the manifest requires {}.",
                entry.name, entry.uncomp_size, expected.size_bytes
            ));
        }
        let compressed = entry_data(archive, &entry)?;
        let bytes = match entry.method {
            METHOD_STORED => {
                if compressed.len() as u64 != entry.uncomp_size {
                    return Err(format!(
                        "The stored update archive entry '{}' has inconsistent sizes.",
                        entry.name
                    ));
                }
                compressed.to_vec()
            }
            METHOD_DEFLATE => inflate_entry(compressed, entry.uncomp_size as usize)?,
            _ => {
                return Err(format!(
                    "The update archive entry '{}' uses unsupported compression method {}.",
                    entry.name, entry.method
                ))
            }
        };
        if bytes.len() as u64 != entry.uncomp_size {
            return Err(format!(
                "The update archive entry '{}' decompressed to {} bytes; expected {}.",
                entry.name,
                bytes.len(),
                entry.uncomp_size
            ));
        }
        verify_staged_file(
            manifest,
            &entry.name,
            bytes.len() as u64,
            &sha256_hex(&bytes),
        )?;
        seen.push(entry.name.clone());
        extracted.push((entry.name, bytes));
        offset = next;
    }
    if offset != eocd {
        return Err("The update archive central directory has trailing data.".to_string());
    }
    let mut ordered = Vec::with_capacity(manifest.files.len());
    for file in &manifest.files {
        let Some(position) = extracted.iter().position(|(name, _)| name == &file.name) else {
            return Err(format!("The update archive is missing {}.", file.name));
        };
        ordered.push(extracted.remove(position));
    }
    Ok(ordered)
}

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_pos: 0,
        }
    }

    fn read_bits(&mut self, count: u8) -> Result<u32, String> {
        let mut value = 0u32;
        for index in 0..count {
            let Some(byte) = self.data.get(self.byte_pos) else {
                return Err("The update archive DEFLATE stream ended early.".to_string());
            };
            let bit = (byte >> self.bit_pos) & 1;
            value |= (bit as u32) << index;
            self.bit_pos += 1;
            if self.bit_pos == 8 {
                self.bit_pos = 0;
                self.byte_pos += 1;
            }
        }
        Ok(value)
    }

    fn align_byte(&mut self) {
        if self.bit_pos != 0 {
            self.bit_pos = 0;
            self.byte_pos += 1;
        }
    }

    fn read_aligned_u16(&mut self) -> Result<u16, String> {
        if self.bit_pos != 0 {
            return Err("The update archive DEFLATE stream is misaligned.".to_string());
        }
        let slice = self
            .data
            .get(self.byte_pos..self.byte_pos + 2)
            .ok_or_else(|| "The update archive DEFLATE stream ended early.".to_string())?;
        self.byte_pos += 2;
        Ok(u16::from_le_bytes([slice[0], slice[1]]))
    }

    fn read_aligned_bytes(&mut self, count: usize) -> Result<&'a [u8], String> {
        if self.bit_pos != 0 {
            return Err("The update archive DEFLATE stream is misaligned.".to_string());
        }
        let end = self
            .byte_pos
            .checked_add(count)
            .ok_or_else(|| "The update archive DEFLATE stream is out of bounds.".to_string())?;
        let slice = self
            .data
            .get(self.byte_pos..end)
            .ok_or_else(|| "The update archive DEFLATE stream ended early.".to_string())?;
        self.byte_pos = end;
        Ok(slice)
    }
}

struct Huffman {
    tables: Vec<Vec<(u16, u16)>>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, String> {
        let mut counts = [0u32; 16];
        for &length in lengths {
            if length > 15 {
                return Err("The update archive has an invalid Huffman code length.".to_string());
            }
            if length > 0 {
                counts[length as usize] += 1;
            }
        }
        let mut next = [0u32; 16];
        let mut code = 0u32;
        for bits in 1..=15 {
            code = (code + counts[bits - 1]) << 1;
            next[bits] = code;
        }
        let mut tables: Vec<Vec<(u16, u16)>> = vec![Vec::new(); 16];
        for (symbol, &length) in lengths.iter().enumerate() {
            if length == 0 {
                continue;
            }
            let assigned = next[length as usize];
            if assigned > 0xFFFF {
                return Err("The update archive Huffman table overflows.".to_string());
            }
            next[length as usize] += 1;
            tables[length as usize].push((assigned as u16, symbol as u16));
        }
        for table in &mut tables {
            table.sort_by_key(|&(code, _)| code);
        }
        Ok(Self { tables })
    }

    fn decode(&self, reader: &mut BitReader<'_>) -> Result<u16, String> {
        let mut code = 0u16;
        for length in 1..=15 {
            code = (code << 1) | reader.read_bits(1)? as u16;
            let table = &self.tables[length];
            if let Ok(position) = table.binary_search_by_key(&code, |&(value, _)| value) {
                return Ok(table[position].1);
            }
        }
        Err("The update archive contains an invalid Huffman code.".to_string())
    }
}

const LENGTH_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LENGTH_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DISTANCE_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DISTANCE_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn inflate_codes(
    reader: &mut BitReader<'_>,
    literals: &Huffman,
    distances: &Huffman,
    output: &mut Vec<u8>,
    expected_len: usize,
) -> Result<(), String> {
    loop {
        let symbol = literals.decode(reader)?;
        match symbol {
            0..=255 => {
                if output.len() >= expected_len {
                    return Err(
                        "The update archive entry expands beyond its declared size.".to_string()
                    );
                }
                output.push(symbol as u8);
            }
            256 => break,
            257..=285 => {
                let index = (symbol - 257) as usize;
                let length =
                    LENGTH_BASE[index] as usize + reader.read_bits(LENGTH_EXTRA[index])? as usize;
                let distance_symbol = distances.decode(reader)? as usize;
                if distance_symbol > 29 {
                    return Err("The update archive contains an invalid distance code.".to_string());
                }
                let distance = DISTANCE_BASE[distance_symbol] as usize
                    + reader.read_bits(DISTANCE_EXTRA[distance_symbol])? as usize;
                if distance == 0 || distance > output.len() {
                    return Err(
                        "The update archive contains a distance before the start of the entry."
                            .to_string(),
                    );
                }
                if output
                    .len()
                    .checked_add(length)
                    .is_none_or(|end| end > expected_len)
                {
                    return Err(
                        "The update archive entry expands beyond its declared size.".to_string()
                    );
                }
                for _ in 0..length {
                    let byte = output[output.len() - distance];
                    output.push(byte);
                }
            }
            _ => {
                return Err(
                    "The update archive contains an unsupported literal/length symbol.".to_string(),
                )
            }
        }
    }
    Ok(())
}

fn inflate_dynamic_tables(reader: &mut BitReader<'_>) -> Result<(Huffman, Huffman), String> {
    let literal_count = reader.read_bits(5)? as usize + 257;
    let distance_count = reader.read_bits(5)? as usize + 1;
    let code_length_count = reader.read_bits(4)? as usize + 4;
    if literal_count > 286 || distance_count > 32 {
        return Err("The update archive DEFLATE table counts are invalid.".to_string());
    }
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let mut code_lengths = [0u8; 19];
    for &index in ORDER.iter().take(code_length_count) {
        code_lengths[index] = reader.read_bits(3)? as u8;
    }
    let code_length_huffman = Huffman::new(&code_lengths)?;
    let total = literal_count + distance_count;
    let mut lengths = Vec::with_capacity(total);
    while lengths.len() < total {
        let symbol = code_length_huffman.decode(reader)?;
        match symbol {
            0..=15 => lengths.push(symbol as u8),
            16 => {
                let Some(&previous) = lengths.last() else {
                    return Err("The update archive repeats a missing code length.".to_string());
                };
                let repeat = reader.read_bits(2)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("The update archive code lengths overflow.".to_string());
                }
                lengths.resize(lengths.len() + repeat, previous);
            }
            17 => {
                let repeat = reader.read_bits(3)? as usize + 3;
                if lengths.len() + repeat > total {
                    return Err("The update archive code lengths overflow.".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            18 => {
                let repeat = reader.read_bits(7)? as usize + 11;
                if lengths.len() + repeat > total {
                    return Err("The update archive code lengths overflow.".to_string());
                }
                lengths.resize(lengths.len() + repeat, 0);
            }
            _ => return Err("The update archive has an invalid code length symbol.".to_string()),
        }
    }
    if lengths[256] == 0 {
        return Err("The update archive is missing its end-of-block code.".to_string());
    }
    let literals = Huffman::new(&lengths[..literal_count])?;
    let distances = Huffman::new(&lengths[literal_count..])?;
    Ok((literals, distances))
}

fn fixed_huffman_tables() -> Result<(Huffman, Huffman), String> {
    let mut literal_lengths = Vec::with_capacity(288);
    literal_lengths.extend(std::iter::repeat_n(8u8, 144));
    literal_lengths.extend(std::iter::repeat_n(9u8, 112));
    literal_lengths.extend(std::iter::repeat_n(7u8, 24));
    literal_lengths.extend(std::iter::repeat_n(8u8, 8));
    let distance_lengths = [5u8; 32];
    Ok((
        Huffman::new(&literal_lengths)?,
        Huffman::new(&distance_lengths)?,
    ))
}

fn inflate_entry(data: &[u8], expected_len: usize) -> Result<Vec<u8>, String> {
    let mut reader = BitReader::new(data);
    let mut output = Vec::with_capacity(expected_len.min(1024 * 1024));
    loop {
        let final_block = reader.read_bits(1)? == 1;
        let block_type = reader.read_bits(2)?;
        match block_type {
            0 => {
                reader.align_byte();
                let length = reader.read_aligned_u16()? as usize;
                let complement = reader.read_aligned_u16()?;
                if (length ^ 0xFFFF) != complement as usize {
                    return Err("The update archive has an invalid stored block.".to_string());
                }
                if output
                    .len()
                    .checked_add(length)
                    .is_none_or(|end| end > expected_len)
                {
                    return Err(
                        "The update archive entry expands beyond its declared size.".to_string()
                    );
                }
                let bytes = reader.read_aligned_bytes(length)?;
                output.extend_from_slice(bytes);
            }
            1 => {
                let (literals, distances) = fixed_huffman_tables()?;
                inflate_codes(
                    &mut reader,
                    &literals,
                    &distances,
                    &mut output,
                    expected_len,
                )?;
            }
            2 => {
                let (literals, distances) = inflate_dynamic_tables(&mut reader)?;
                inflate_codes(
                    &mut reader,
                    &literals,
                    &distances,
                    &mut output,
                    expected_len,
                )?;
            }
            _ => return Err("The update archive has an invalid DEFLATE block type.".to_string()),
        }
        if final_block {
            break;
        }
    }
    Ok(output)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::update::parse_update_manifest;

    struct TestEntry {
        name: &'static str,
        method: u16,
        data: Vec<u8>,
        original: Vec<u8>,
        flags: u16,
        version_made: u16,
        external_attr: u32,
    }

    fn stored(name: &'static str, content: &[u8]) -> TestEntry {
        TestEntry {
            name,
            method: 0,
            data: content.to_vec(),
            original: content.to_vec(),
            flags: 0,
            version_made: 20,
            external_attr: 0,
        }
    }

    fn deflated(name: &'static str, compressed: Vec<u8>, original: Vec<u8>) -> TestEntry {
        TestEntry {
            name,
            method: 8,
            data: compressed,
            original,
            flags: 0,
            version_made: 20,
            external_attr: 0,
        }
    }

    fn base64_decode(input: &str) -> Vec<u8> {
        let value = |byte: u8| -> u8 {
            match byte {
                b'A'..=b'Z' => byte - b'A',
                b'a'..=b'z' => byte - b'a' + 26,
                b'0'..=b'9' => byte - b'0' + 52,
                b'+' => 62,
                b'/' => 63,
                _ => 0,
            }
        };
        let mut output = Vec::new();
        for chunk in input.as_bytes().chunks(4) {
            if chunk.len() < 4 {
                break;
            }
            let padding = chunk.iter().filter(|&&byte| byte == b'=').count();
            let a = value(chunk[0]);
            let b = value(chunk[1]);
            let c = if padding == 2 { 0 } else { value(chunk[2]) };
            let d = if padding >= 1 { 0 } else { value(chunk[3]) };
            output.push((a << 2) | (b >> 4));
            if padding < 2 {
                output.push((b << 4) | (c >> 2));
            }
            if padding < 1 {
                output.push((c << 6) | d);
            }
        }
        output
    }

    fn build_zip(entries: &[TestEntry]) -> Vec<u8> {
        let mut archive = Vec::new();
        let mut central = Vec::new();
        for entry in entries {
            let local_offset = archive.len() as u32;
            let name = entry.name.as_bytes();
            archive.extend_from_slice(&LOCAL_SIGNATURE.to_le_bytes());
            archive.extend_from_slice(&20u16.to_le_bytes());
            archive.extend_from_slice(&entry.flags.to_le_bytes());
            archive.extend_from_slice(&entry.method.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(&0u32.to_le_bytes());
            archive.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
            archive.extend_from_slice(&(entry.original.len() as u32).to_le_bytes());
            archive.extend_from_slice(&(name.len() as u16).to_le_bytes());
            archive.extend_from_slice(&0u16.to_le_bytes());
            archive.extend_from_slice(name);
            archive.extend_from_slice(&entry.data);

            central.extend_from_slice(&CENTRAL_SIGNATURE.to_le_bytes());
            central.extend_from_slice(&entry.version_made.to_le_bytes());
            central.extend_from_slice(&20u16.to_le_bytes());
            central.extend_from_slice(&entry.flags.to_le_bytes());
            central.extend_from_slice(&entry.method.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u32.to_le_bytes());
            central.extend_from_slice(&(entry.data.len() as u32).to_le_bytes());
            central.extend_from_slice(&(entry.original.len() as u32).to_le_bytes());
            central.extend_from_slice(&(name.len() as u16).to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&0u16.to_le_bytes());
            central.extend_from_slice(&entry.external_attr.to_le_bytes());
            central.extend_from_slice(&local_offset.to_le_bytes());
            central.extend_from_slice(name);
        }
        let central_offset = archive.len() as u32;
        let central_size = central.len() as u32;
        archive.extend_from_slice(&central);
        archive.extend_from_slice(&EOCD_SIGNATURE.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        archive.extend_from_slice(&central_size.to_le_bytes());
        archive.extend_from_slice(&central_offset.to_le_bytes());
        archive.extend_from_slice(&0u16.to_le_bytes());
        archive
    }

    fn manifest_for(entries: &[TestEntry]) -> UpdateManifest {
        let files: Vec<serde_json::Value> = entries
            .iter()
            .map(|entry| {
                serde_json::json!({
                    "name": entry.name,
                    "size": entry.original.len(),
                    "sha256": sha256_hex(&entry.original),
                })
            })
            .collect();
        let document = serde_json::json!({
            "product": "norlith-cleaner",
            "channel": "stable",
            "version": "1.1.0",
            "architecture": "x64",
            "archive": {
                "name": "NorlithCleaner-1.1.0-win-x64.zip",
                "size": 4096,
                "sha256": "a".repeat(64),
            },
            "files": files,
        });
        parse_update_manifest(document.to_string().as_bytes()).unwrap()
    }

    fn standard_entries() -> Vec<TestEntry> {
        vec![
            stored("NorlithCleaner.exe", b"MZ-exe-bytes"),
            stored("LICENSE", b"GPL-3.0 license text"),
            stored("NOTICE", b"Notice text"),
        ]
    }

    #[test]
    fn extract_verifies_stored_and_deflated_entries_against_manifest() {
        let entries = standard_entries();
        let manifest = manifest_for(&entries);
        let archive = build_zip(&entries);
        let extracted = extract_verified_release_files(&archive, &manifest).unwrap();
        assert_eq!(extracted.len(), 3);
        assert_eq!(extracted[0].0, "NorlithCleaner.exe");
        assert_eq!(extracted[0].1, b"MZ-exe-bytes");
        assert_eq!(extracted[1].1, b"GPL-3.0 license text");
        assert_eq!(extracted[2].1, b"Notice text");

        // Fixed-Huffman raw DEFLATE of "hello".
        let fixed = deflated(
            "NorlithCleaner.exe",
            base64_decode("y0jNyckHAA=="),
            b"hello".to_vec(),
        );
        let entries = vec![fixed, stored("LICENSE", b"L"), stored("NOTICE", b"N")];
        let manifest = manifest_for(&entries);
        let archive = build_zip(&entries);
        let extracted = extract_verified_release_files(&archive, &manifest).unwrap();
        assert_eq!(extracted[0].1, b"hello");

        // Dynamic-Huffman raw DEFLATE fixture (5,867 bytes of generated text).
        let dynamic_text = "XdjJjpxFEATgO0/Rj/BnZq1HY+zBBmMWb3CzEBIHJKSRgNcHdUXEZHKNg+Xoian5sh///Odmt78///HXb7eYt19///x4+/KLx/9SRzrbSZ/f00BqSL+6pw1pt5O+uKcd6VonfXlPB1JH+nBPJ9LRT/r1PV38d0/46h5uhM1P+vqe2sX/7z7xNydmOUP87YnZro8Tvzkx6+048XcnZr9A/PbELDivE39/YjY0xD+cmBUbPuYfT8yOC5/oTydmS0f87vxQ2HLgk35/YrU86YeTsmTgo/54Ypac+Fg/nZglDfHPJ2bJjo/7lxOz5MLn+uzELOm7bIklx8hjcpYceUzBji3ymoId15XnFCzpV95TsGSfeVDBkrvlSQVLRsubCpacljcVLGmWNxUs2VbeVLDk6nlTjS295001thyeN9XUMk+qsWTsPKnGknPkSTWWtJEn1ViyR55UY8l95U01lowrb6rpJznzprp+KfOkOju2lifV2XFZnlRnSbc8qa43Z+VJdZbcPW+qs2T08kKx5PS8qc6S5nlTXS/PzpsaLLlG3tRgSx95U4MtR+RNDf0o86QGS7YrT2ro4Zl5UkMPz8yTGizZW57UYMlteVODJcPypqYenpU3NfVLmSc12bH1PKnJjsvzpCZLuudJTT08O09qsuQeeVOTJWPkTU2WnJE3NVnSIm9qsWS/8qaWSs68qaXfyZk3tdhytLyppR9lntRiyWbl754enpUntfTwrDyppT+TPU9qseT2vKnNkuF5U1sPz86b2iy586Q2O7aRJ7XZcUWe1GZJjzypzZLjypPaLHnlSW29OzNParMjlfIBGGBJOuUjcrakVD4h19uz8qrs0uOz8qzsYlN65RlyjTbvyi5WpVmeI9f7s/Oy7NIDtPO07GJdsuUlkMO6dMsDctEu8rxM/KFcXiEX765iKwGIdiGuRLxWdCUCUS/glQxEvsBXQpAVXwlBBAyAJQVRMBDWE4N6IZYgRMPAWJIQEfMOuV6kncdmshAZg7UJQ6OMTRgiZDA2aYiSwdjEIVIGYxOIaBmMTSIiZrA2kSgK3U0mImewNqHICt9NKmoF8CYWUTRYm1zkBfEmGNE0WJtkVCEvGUWVvGhE1mBsspFVy0tH/X+YlwGvsjb5KCrnBSTaBmuTkKrnJaRWQS8ikTcYm4zkhfQmJRE4GJuYROFgbXJSFNaboETjYG2SkhXYm6jUiuxNViJzsDZhyYvtTVoidLA2cano3sSlVnhv8hKtg7EJTFaAbyJTL8I3mYncwdqEpijGN6mJ4MHaxKaCfBObWlG+yU00D8YmOHlxvolOVA+PR12mo6xNeIpifZOeCB+sTXyyon2Tn3rhvglQtA/WJkF5Ab+JUNQP1iZDFfKbDNWK+U2IIoAwNinKivpNjuqF/SZI0UBYmyQVBf4mSlFBWNuTpcrYZKlW6G/CFCGEsUlTXvBv8hQphLEJVIX/JlBF8b9JVNQQxiZSWbkATKjq5QQwqYoaOmNzqcrLEeBSFTXELys05rw1F6pauQNcqKKG8H2FUGXlEnCpqpdTwKUqaghfWUhVUY4Bl6qoIXxpIVVZOQdcqmrlHnCpihp6gVyILBeBS1XU0ANy9c1jc6EqylHgQhU19Bq5UFXOApeqerkLXKqiht4g11NVLgOXqqiht8g15jw2F6paOQ5cqKKGMDahyst54FIVNYSxSVXUENYmVUU5EVyqoob47ZgQWU4El6paORFcqqKGsDapysuJ4FIVNYS1SVXlRHChKsqJ4EIVNYSxCVVWTgSXqno5EVyqooawNqkqyongUhU1hLU9felUxiZUtXIhuFBFDWFsQpWXC8GlKmoIY5OqqCGsTaoKnQj/Ag==";
        let dynamic_compressed = base64_decode(dynamic_text);
        let dynamic_original = vec![b'x'; 5867];
        // Use the verifier's own inflation path with a known manifest hash.
        let dynamic_entry = TestEntry {
            name: "NorlithCleaner.exe",
            method: 8,
            data: dynamic_compressed,
            original: dynamic_original,
            flags: 0,
            version_made: 20,
            external_attr: 0,
        };
        let entries = vec![
            dynamic_entry,
            stored("LICENSE", b"L"),
            stored("NOTICE", b"N"),
        ];
        let mut manifest = manifest_for(&entries);
        manifest.files[0].size_bytes = 5867;
        manifest.files[0].sha256 =
            "f7ecc1c42ecc51c67df79c5b406af1192040c16885e60d2587abde41afbbafa9".to_string();
        let archive = build_zip(&entries);
        let extracted = extract_verified_release_files(&archive, &manifest).unwrap();
        assert_eq!(extracted[0].1.len(), 5867);
        assert!(extracted[0].1.starts_with(b"row 1 value 37 char B\n"));
        assert_eq!(
            sha256_hex(&extracted[0].1),
            "f7ecc1c42ecc51c67df79c5b406af1192040c16885e60d2587abde41afbbafa9"
        );
    }

    #[test]
    fn extract_rejects_wrong_hashes_extra_entries_links_and_encryption() {
        let entries = standard_entries();
        let manifest = manifest_for(&entries);
        let archive = build_zip(&entries);
        let mut wrong_manifest = manifest.clone();
        wrong_manifest.files[0].sha256 = "b".repeat(64);
        assert!(extract_verified_release_files(&archive, &wrong_manifest)
            .unwrap_err()
            .contains("SHA-256"));

        let mut extra = standard_entries();
        extra.push(stored("extra.txt", b"extra"));
        assert!(
            extract_verified_release_files(&build_zip(&extra), &manifest)
                .unwrap_err()
                .contains("exactly 3")
        );

        let mut traversal = standard_entries();
        traversal[0].name = "../NorlithCleaner.exe";
        assert!(
            extract_verified_release_files(&build_zip(&traversal), &manifest)
                .unwrap_err()
                .contains("unexpected or unsafe")
        );

        let mut encrypted = standard_entries();
        encrypted[0].flags = 0x0001;
        assert!(
            extract_verified_release_files(&build_zip(&encrypted), &manifest)
                .unwrap_err()
                .contains("encrypted")
        );

        let mut directory = standard_entries();
        directory[0].external_attr = 0x10;
        assert!(
            extract_verified_release_files(&build_zip(&directory), &manifest)
                .unwrap_err()
                .contains("regular file")
        );

        let mut symlink = standard_entries();
        symlink[0].version_made = (3 << 8) | 20;
        symlink[0].external_attr = 0xA1FF_0000;
        assert!(
            extract_verified_release_files(&build_zip(&symlink), &manifest)
                .unwrap_err()
                .contains("regular file")
        );

        let mut duplicate = standard_entries();
        duplicate[1].name = "NorlithCleaner.exe";
        assert!(
            extract_verified_release_files(&build_zip(&duplicate), &manifest)
                .unwrap_err()
                .contains("more than once")
        );

        let mut unsupported = standard_entries();
        unsupported[0].method = 12;
        assert!(
            extract_verified_release_files(&build_zip(&unsupported), &manifest)
                .unwrap_err()
                .contains("unsupported compression")
        );

        let mut too_large = standard_entries();
        too_large[0].original = b"a much longer executable".to_vec();
        too_large[0].data = too_large[0].original.clone();
        assert!(
            extract_verified_release_files(&build_zip(&too_large), &manifest)
                .unwrap_err()
                .contains("manifest requires")
        );
    }
}
