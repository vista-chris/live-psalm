//! Small, read-only LevelDB reader used to inspect Chromium/Electron
//! `Local Storage` directories without launching Electron or writing to the
//! legacy profile.
//!
//! It understands uncompressed/Snappy-compressed SSTable (`*.ldb`/`*.sst`)
//! data blocks and write-ahead log (`*.log`) write batches. Only key/value
//! records are returned; no database lock or file modification is performed.

const LOG_BLOCK_SIZE: usize = 32 * 1024;
const TABLE_MAGIC: u64 = 0xdb47_7524_8b80_fb57;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LevelDbEntry {
    pub key: Vec<u8>,
    pub value: Vec<u8>,
}

pub fn read_leveldb_file(path: &std::path::Path) -> Result<Vec<LevelDbEntry>, String> {
    let bytes = std::fs::read(path).map_err(|error| format!("read {}: {error}", path.display()))?;
    let extension = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match extension.as_str() {
        "log" => parse_log(&bytes),
        "ldb" | "sst" => parse_table(&bytes),
        _ => Ok(Vec::new()),
    }
}

fn parse_log(bytes: &[u8]) -> Result<Vec<LevelDbEntry>, String> {
    let mut entries = Vec::new();
    let mut block_start = 0usize;
    let mut pending: Option<Vec<u8>> = None;
    while block_start < bytes.len() {
        let block_end = (block_start + LOG_BLOCK_SIZE).min(bytes.len());
        let block = &bytes[block_start..block_end];
        let mut offset = 0usize;
        while offset + 7 <= block.len() {
            let length = u16::from_le_bytes([block[offset + 4], block[offset + 5]]) as usize;
            let record_type = block[offset + 6];
            if length == 0 && record_type == 0 {
                break;
            }
            let data_start = offset + 7;
            let data_end = data_start.saturating_add(length);
            if data_end > block.len() {
                return Err("truncated LevelDB log record".to_owned());
            }
            let payload = &block[data_start..data_end];
            match record_type {
                1 => {
                    pending = None;
                    parse_write_batch(payload, &mut entries)?;
                }
                2 => pending = Some(payload.to_vec()),
                3 => {
                    if let Some(buffer) = &mut pending {
                        buffer.extend_from_slice(payload);
                    }
                }
                4 => {
                    if let Some(mut buffer) = pending.take() {
                        buffer.extend_from_slice(payload);
                        parse_write_batch(&buffer, &mut entries)?;
                    }
                }
                _ => return Err(format!("unknown LevelDB log record type {record_type}")),
            }
            offset = data_end;
        }
        block_start += LOG_BLOCK_SIZE;
    }
    Ok(entries)
}

fn parse_write_batch(payload: &[u8], entries: &mut Vec<LevelDbEntry>) -> Result<(), String> {
    if payload.len() < 12 {
        return Err("truncated LevelDB write batch".to_owned());
    }
    let count = u32::from_le_bytes([payload[8], payload[9], payload[10], payload[11]]);
    let mut cursor = 12usize;
    for _ in 0..count {
        if cursor >= payload.len() {
            return Err("truncated LevelDB write batch entry".to_owned());
        }
        let tag = payload[cursor];
        cursor += 1;
        let key_len = read_varint32(payload, &mut cursor)? as usize;
        let key = read_slice(payload, &mut cursor, key_len)?.to_vec();
        match tag {
            0 => {}
            1 => {
                let value_len = read_varint32(payload, &mut cursor)? as usize;
                let value = read_slice(payload, &mut cursor, value_len)?.to_vec();
                entries.push(LevelDbEntry { key, value });
            }
            other => return Err(format!("unknown LevelDB write batch tag {other}")),
        }
    }
    Ok(())
}

fn parse_table(bytes: &[u8]) -> Result<Vec<LevelDbEntry>, String> {
    if bytes.len() < 48 {
        return Err("truncated LevelDB table".to_owned());
    }
    let magic = u64::from_le_bytes(
        bytes[bytes.len() - 8..]
            .try_into()
            .map_err(|_| "invalid LevelDB table magic bytes".to_owned())?,
    );
    if magic != TABLE_MAGIC {
        return Err("invalid LevelDB table magic".to_owned());
    }
    let footer = &bytes[bytes.len() - 48..bytes.len() - 8];
    let mut footer_cursor = 0usize;
    let _meta_offset = read_varint64(footer, &mut footer_cursor)?;
    let _meta_size = read_varint64(footer, &mut footer_cursor)?;
    let index_offset = read_varint64(footer, &mut footer_cursor)? as usize;
    let index_size = read_varint64(footer, &mut footer_cursor)? as usize;
    let index_block = read_block(bytes, index_offset, index_size)?;
    let mut entries = Vec::new();
    for (_, handle_bytes) in parse_block_entries(&index_block)? {
        let mut cursor = 0usize;
        let offset = read_varint64(&handle_bytes, &mut cursor)? as usize;
        let size = read_varint64(&handle_bytes, &mut cursor)? as usize;
        let data_block = read_block(bytes, offset, size)?;
        for (internal_key, value) in parse_block_entries(&data_block)? {
            if internal_key.len() < 8 {
                continue;
            }
            let value_type = internal_key[internal_key.len() - 8];
            if value_type == 1 {
                entries.push(LevelDbEntry {
                    key: internal_key[..internal_key.len() - 8].to_vec(),
                    value,
                });
            }
        }
    }
    Ok(entries)
}

fn read_block(bytes: &[u8], offset: usize, size: usize) -> Result<Vec<u8>, String> {
    let end = offset
        .checked_add(size)
        .ok_or_else(|| "LevelDB block offset overflow".to_owned())?;
    if end + 5 > bytes.len() {
        return Err("LevelDB block outside file".to_owned());
    }
    let raw = &bytes[offset..end];
    let compression = bytes[end];
    match compression {
        0 => Ok(raw.to_vec()),
        1 => snappy_decompress(raw),
        other => Err(format!("unsupported LevelDB block compression {other}")),
    }
}

fn parse_block_entries(block: &[u8]) -> Result<Vec<(Vec<u8>, Vec<u8>)>, String> {
    if block.len() < 4 {
        return Err("truncated LevelDB block".to_owned());
    }
    let num_restarts = u32::from_le_bytes(
        block[block.len() - 4..]
            .try_into()
            .map_err(|_| "invalid restart count".to_owned())?,
    ) as usize;
    let restart_bytes = num_restarts
        .checked_mul(4)
        .and_then(|value| value.checked_add(4))
        .ok_or_else(|| "LevelDB restart table overflow".to_owned())?;
    if restart_bytes > block.len() {
        return Err("invalid LevelDB restart table".to_owned());
    }
    let entries_end = block.len() - restart_bytes;
    let mut cursor = 0usize;
    let mut previous_key = Vec::new();
    let mut entries = Vec::new();
    while cursor < entries_end {
        let shared = read_varint32(block, &mut cursor)? as usize;
        let non_shared = read_varint32(block, &mut cursor)? as usize;
        let value_len = read_varint32(block, &mut cursor)? as usize;
        if shared > previous_key.len() {
            return Err("invalid LevelDB key prefix".to_owned());
        }
        let delta = read_slice(block, &mut cursor, non_shared)?;
        let value = read_slice(block, &mut cursor, value_len)?.to_vec();
        let mut key = previous_key[..shared].to_vec();
        key.extend_from_slice(delta);
        previous_key = key.clone();
        entries.push((key, value));
    }
    Ok(entries)
}

fn snappy_decompress(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut cursor = 0usize;
    let expected = read_varint32(input, &mut cursor)? as usize;
    let mut output = Vec::with_capacity(expected);
    while cursor < input.len() {
        let tag = input[cursor];
        cursor += 1;
        match tag & 0x03 {
            0 => {
                let mut len = usize::from(tag >> 2);
                if len < 60 {
                    len += 1;
                } else {
                    let extra_bytes = len - 59;
                    if cursor + extra_bytes > input.len() || extra_bytes > 4 {
                        return Err("truncated Snappy literal length".to_owned());
                    }
                    let mut value = 0usize;
                    for index in 0..extra_bytes {
                        value |= usize::from(input[cursor + index]) << (8 * index);
                    }
                    cursor += extra_bytes;
                    len = value + 1;
                }
                output.extend_from_slice(read_slice(input, &mut cursor, len)?);
            }
            1 => {
                if cursor >= input.len() {
                    return Err("truncated Snappy copy".to_owned());
                }
                let len = usize::from(((tag >> 2) & 0x07) + 4);
                let offset = (usize::from(tag & 0xe0) << 3) | usize::from(input[cursor]);
                cursor += 1;
                copy_from_history(&mut output, offset, len)?;
            }
            2 => {
                if cursor + 2 > input.len() {
                    return Err("truncated Snappy copy".to_owned());
                }
                let len = usize::from((tag >> 2) + 1);
                let offset = usize::from(u16::from_le_bytes([input[cursor], input[cursor + 1]]));
                cursor += 2;
                copy_from_history(&mut output, offset, len)?;
            }
            _ => {
                if cursor + 4 > input.len() {
                    return Err("truncated Snappy copy".to_owned());
                }
                let len = usize::from((tag >> 2) + 1);
                let offset = u32::from_le_bytes([
                    input[cursor],
                    input[cursor + 1],
                    input[cursor + 2],
                    input[cursor + 3],
                ]) as usize;
                cursor += 4;
                copy_from_history(&mut output, offset, len)?;
            }
        }
    }
    if output.len() != expected {
        return Err(format!(
            "Snappy block length mismatch: expected {expected}, decoded {}",
            output.len()
        ));
    }
    Ok(output)
}

fn copy_from_history(output: &mut Vec<u8>, offset: usize, len: usize) -> Result<(), String> {
    if offset == 0 || offset > output.len() {
        return Err("invalid Snappy copy offset".to_owned());
    }
    for _ in 0..len {
        let byte = output[output.len() - offset];
        output.push(byte);
    }
    Ok(())
}

fn read_varint32(data: &[u8], cursor: &mut usize) -> Result<u32, String> {
    let mut result = 0u32;
    let mut shift = 0u32;
    while *cursor < data.len() && shift <= 35 {
        let byte = data[*cursor];
        *cursor += 1;
        result |= u32::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err("truncated/invalid LevelDB varint".to_owned())
}

fn read_varint64(data: &[u8], cursor: &mut usize) -> Result<u64, String> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *cursor < data.len() && shift <= 63 {
        let byte = data[*cursor];
        *cursor += 1;
        result |= u64::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
    Err("truncated/invalid LevelDB varint".to_owned())
}

fn read_slice<'a>(data: &'a [u8], cursor: &mut usize, len: usize) -> Result<&'a [u8], String> {
    let end = cursor
        .checked_add(len)
        .ok_or_else(|| "LevelDB slice overflow".to_owned())?;
    if end > data.len() {
        return Err("truncated LevelDB payload".to_owned());
    }
    let slice = &data[*cursor..end];
    *cursor = end;
    Ok(slice)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn varint(mut value: u32, output: &mut Vec<u8>) {
        loop {
            let mut byte = (value & 0x7f) as u8;
            value >>= 7;
            if value != 0 {
                byte |= 0x80;
            }
            output.push(byte);
            if value == 0 {
                break;
            }
        }
    }

    fn write_batch(key: &[u8], value: &[u8]) -> Vec<u8> {
        let mut payload = vec![0u8; 12];
        payload[8..12].copy_from_slice(&1u32.to_le_bytes());
        payload.push(1);
        varint(key.len() as u32, &mut payload);
        payload.extend_from_slice(key);
        varint(value.len() as u32, &mut payload);
        payload.extend_from_slice(value);
        let mut record = vec![0u8; 7];
        record[4..6].copy_from_slice(&(payload.len() as u16).to_le_bytes());
        record[6] = 1;
        record.extend_from_slice(&payload);
        record
    }

    #[test]
    fn reads_write_batch_entries_from_log() {
        let log = write_batch(b"key-a", b"value-a");
        let entries = parse_log(&log).expect("parse log");
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].key, b"key-a");
        assert_eq!(entries[0].value, b"value-a");
    }

    #[test]
    fn snappy_decompresses_literal() {
        let mut encoded = vec![5u8];
        encoded.push(4 << 2); // literal length 5
        encoded.extend_from_slice(b"hello");
        assert_eq!(snappy_decompress(&encoded).expect("snappy"), b"hello");
    }
}
