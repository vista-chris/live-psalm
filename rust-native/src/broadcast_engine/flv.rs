//! Minimal FLV tag parser used to monitor and fan out the shared FFmpeg
//! encoder output. FLV is the native RTMP payload format and carries H.264/AAC
//! access units with timestamps and keyframe markers.

use std::io::{self, Read};
use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FlvTagKind {
    Audio,
    Video,
    Script,
    Other(u8),
}

/// One parsed FLV tag. `raw` contains the complete wire tag (11-byte header +
/// payload + 4-byte previous-tag-size), ready to fan out to a remuxer.
#[derive(Clone, Debug)]
pub struct FlvTag {
    pub kind: FlvTagKind,
    pub timestamp_ms: u32,
    pub keyframe: bool,
    pub sequence_header: bool,
    pub raw: Arc<[u8]>,
    pub payload_len: usize,
}

pub struct FlvParser<R: Read> {
    reader: R,
    header: Option<Arc<[u8]>>,
    finished: bool,
}

impl<R: Read> FlvParser<R> {
    pub fn new(reader: R) -> Self {
        Self {
            reader,
            header: None,
            finished: false,
        }
    }

    /// Read the 9-byte FLV header plus PreviousTagSize0.
    pub fn read_header(&mut self) -> io::Result<Arc<[u8]>> {
        let mut bytes = [0u8; 13];
        self.reader.read_exact(&mut bytes)?;
        if &bytes[..3] != b"FLV" {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "encoder output is not FLV",
            ));
        }
        let header: Arc<[u8]> = Arc::from(bytes.to_vec().into_boxed_slice());
        self.header = Some(header.clone());
        Ok(header)
    }

    pub fn header(&self) -> Option<Arc<[u8]>> {
        self.header.clone()
    }

    pub fn next_tag(&mut self) -> io::Result<Option<FlvTag>> {
        if self.finished {
            return Ok(None);
        }
        let mut tag_header = [0u8; 11];
        match self.reader.read_exact(&mut tag_header) {
            Ok(()) => {}
            Err(error) if error.kind() == io::ErrorKind::UnexpectedEof => {
                self.finished = true;
                return Ok(None);
            }
            Err(error) => return Err(error),
        }
        let tag_type = tag_header[0];
        let data_size = ((tag_header[1] as usize) << 16)
            | ((tag_header[2] as usize) << 8)
            | tag_header[3] as usize;
        if data_size > 32 * 1024 * 1024 {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "FLV tag exceeds bounded limit",
            ));
        }
        let timestamp_ms = ((tag_header[4] as u32) << 16)
            | ((tag_header[5] as u32) << 8)
            | (tag_header[6] as u32)
            | ((tag_header[7] as u32) << 24);
        let mut raw = vec![0u8; 11 + data_size + 4];
        raw[..11].copy_from_slice(&tag_header);
        if let Err(error) = self.reader.read_exact(&mut raw[11..11 + data_size]) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                self.finished = true;
                return Ok(None);
            }
            return Err(error);
        }
        let mut prev_size = [0u8; 4];
        if let Err(error) = self.reader.read_exact(&mut prev_size) {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                self.finished = true;
                return Ok(None);
            }
            return Err(error);
        }
        raw[11 + data_size..].copy_from_slice(&prev_size);
        let payload = &raw[11..11 + data_size];
        let (kind, keyframe, sequence_header) = match tag_type {
            8 => {
                let sequence_header =
                    payload.len() >= 2 && (payload[0] >> 4) == 10 && payload[1] == 0;
                (FlvTagKind::Audio, false, sequence_header)
            }
            9 => {
                let frame_type = payload.first().map(|byte| byte >> 4).unwrap_or(0);
                let codec = payload.first().map(|byte| byte & 0x0f).unwrap_or(0);
                let packet_type = if codec == 7 {
                    payload.get(1).copied().unwrap_or(1)
                } else {
                    1
                };
                let sequence_header = codec == 7 && packet_type == 0;
                let keyframe = frame_type == 1 && packet_type == 1;
                (FlvTagKind::Video, keyframe, sequence_header)
            }
            18 => (FlvTagKind::Script, false, false),
            other => (FlvTagKind::Other(other), false, false),
        };
        Ok(Some(FlvTag {
            kind,
            timestamp_ms,
            keyframe,
            sequence_header,
            raw: Arc::from(raw.into_boxed_slice()),
            payload_len: data_size,
        }))
    }
}

/// A FLV bootstrap (header + metadata/sequence headers) sufficient for a
/// consumer attaching midstream to begin decoding at the next video keyframe.
#[derive(Clone, Debug, Default)]
pub struct FlvBootstrap {
    pub header: Option<Arc<[u8]>>,
    pub tags: Vec<Arc<[u8]>>,
}

impl FlvBootstrap {
    pub fn wire_chunks(&self) -> Vec<Arc<[u8]>> {
        let mut chunks = Vec::with_capacity(self.tags.len() + 1);
        if let Some(header) = &self.header {
            chunks.push(header.clone());
        }
        chunks.extend(self.tags.iter().cloned());
        chunks
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU8, Ordering};

    struct MockReader {
        data: Vec<u8>,
        pos: usize,
    }
    impl Read for MockReader {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let remaining = &self.data[self.pos..];
            let n = remaining.len().min(buf.len());
            buf[..n].copy_from_slice(&remaining[..n]);
            self.pos += n;
            Ok(n)
        }
    }

    fn tag(tag_type: u8, ts: u32, payload: &[u8]) -> Vec<u8> {
        let mut bytes = Vec::new();
        bytes.push(tag_type);
        bytes.extend_from_slice(&(payload.len() as u32).to_be_bytes()[1..]);
        bytes.extend_from_slice(&ts.to_be_bytes()[1..]);
        bytes.push((ts >> 24) as u8);
        bytes.extend_from_slice(&[0, 0, 0]);
        bytes.extend_from_slice(payload);
        bytes.extend_from_slice(&((payload.len() + 11) as u32).to_be_bytes());
        bytes
    }

    #[test]
    fn parses_header_tags_keyframes_and_truncated_tail() {
        let mut data = Vec::new();
        data.extend_from_slice(b"FLV\x01\x05\x00\x00\x00\x09");
        data.extend_from_slice(&0u32.to_be_bytes());
        data.extend_from_slice(&tag(18, 0, b"\x02\x00\x0aonMetaData"));
        // AVC sequence header + keyframe + inter frame + AAC seq/raw.
        data.extend_from_slice(&tag(9, 0, &[0x17, 0x00, 0x01, 0x02]));
        data.extend_from_slice(&tag(9, 33, &[0x17, 0x01, 0x00, 0x00, 0x00, 0x01]));
        data.extend_from_slice(&tag(9, 66, &[0x27, 0x01, 0x00, 0x00, 0x00, 0x02]));
        data.extend_from_slice(&tag(8, 20, &[0xaf, 0x00, 0x12, 0x10]));
        data.extend_from_slice(&tag(8, 45, &[0xaf, 0x01, 0x00]));
        // Truncated trailing tag must end cleanly rather than panic.
        data.extend_from_slice(&[9, 0, 0, 10, 0, 0, 0, 0, 0, 0, 0, 1, 2]);
        let mut parser = FlvParser::new(MockReader { data, pos: 0 });
        let header = parser.read_header().unwrap();
        assert_eq!(&header[..3], b"FLV");
        let script = parser.next_tag().unwrap().unwrap();
        assert_eq!(script.kind, FlvTagKind::Script);
        let seq = parser.next_tag().unwrap().unwrap();
        assert!(seq.sequence_header && !seq.keyframe);
        let key = parser.next_tag().unwrap().unwrap();
        assert!(key.keyframe);
        let inter = parser.next_tag().unwrap().unwrap();
        assert!(!inter.keyframe);
        let audio_seq = parser.next_tag().unwrap().unwrap();
        assert!(audio_seq.sequence_header);
        let audio = parser.next_tag().unwrap().unwrap();
        assert_eq!(audio.timestamp_ms, 45);
        assert!(parser.next_tag().unwrap().is_none());
        // Avoid dead-code marker for atomic import used in future extensions.
        let _ = AtomicU8::new(0).load(Ordering::Relaxed);
    }
}
