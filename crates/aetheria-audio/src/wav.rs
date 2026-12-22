//! Pure safe Rust RIFF/WAVE PCM header parser and validator.

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

const RIFF_HEADER_LEN: usize = 12;
const CHUNK_HEADER_LEN: usize = 8;
const MIN_FMT_CHUNK_LEN: usize = 16;

/// Supported uncompressed WAV sample encodings.
#[derive(
    Copy, Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize, JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum WavFormat {
    /// Standard integer linear PCM (format tag `1`).
    Pcm,
    /// IEEE 754 floating-point PCM (format tag `3`).
    IeeeFloat,
}

/// Parsed and validated metadata describing a WAV audio buffer.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
pub struct WavInfo {
    /// Sample encoding format (`pcm` or `ieee_float`).
    pub format: WavFormat,
    /// Channel count (`1` = mono, `2` = stereo, etc.).
    pub channels: u16,
    /// Sample rate in Hz.
    pub sample_rate: u32,
    /// Byte rate (`sample_rate * block_align`).
    pub byte_rate: u32,
    /// Bytes per multi-channel frame (`channels * bits_per_sample / 8`).
    pub block_align: u16,
    /// Bit depth per sample.
    pub bits_per_sample: u16,
    /// Byte offset where the `data` chunk payload starts.
    pub data_offset: usize,
    /// Byte length of the `data` chunk payload.
    pub data_len: usize,
    /// Total number of sample frames in the `data` chunk.
    pub frame_count: u64,
    /// Duration in whole milliseconds (truncated).
    pub duration_ms: u64,
}

/// Validation errors returned by [`parse_wav_header`] and [`wav_pcm_bytes`].
#[derive(Clone, Debug, Eq, PartialEq, Error)]
pub enum WavError {
    /// Input buffer is shorter than required by header or RIFF size.
    #[error("WAV buffer too short: expected at least {expected} bytes, got {actual}")]
    TooShort {
        /// Minimum expected byte length.
        expected: usize,
        /// Actual buffer length.
        actual: usize,
    },
    /// Missing `RIFF` magic bytes at offset 0.
    #[error("missing RIFF magic header")]
    InvalidRiffHeader,
    /// Missing `WAVE` magic bytes at offset 8.
    #[error("missing WAVE format identifier")]
    InvalidWaveHeader,
    /// Chunk declared size exceeds the enclosing buffer/RIFF boundary.
    #[error("WAV chunk `{}` at offset {offset} has invalid size {size}", format_fourcc(*.chunk_id))]
    InvalidChunkSize {
        /// FourCC chunk identifier.
        chunk_id: [u8; 4],
        /// Byte offset of the chunk header.
        offset: usize,
        /// Declared chunk payload size.
        size: u32,
    },
    /// No `fmt ` chunk was found.
    #[error("WAV buffer is missing required `fmt ` chunk")]
    MissingFmtChunk,
    /// No `data` chunk was found.
    #[error("WAV buffer is missing required `data` chunk")]
    MissingDataChunk,
    /// `fmt ` chunk payload is smaller than 16 bytes.
    #[error("WAV `fmt ` chunk size {0} is smaller than 16 bytes")]
    InvalidFmtChunkSize(u32),
    /// Audio format tag is not PCM (1) or IEEE float (3).
    #[error("unsupported WAV audio format tag {0}")]
    UnsupportedFormat(u16),
    /// Channel count is zero.
    #[error("invalid WAV channel count {0}")]
    InvalidChannelCount(u16),
    /// Sample rate is zero.
    #[error("invalid WAV sample rate {0}")]
    InvalidSampleRate(u32),
    /// Bit depth is unsupported for the declared format.
    #[error("unsupported WAV bit depth {bits} for format {format:?}")]
    InvalidBitsPerSample {
        /// Declared sample encoding.
        format: WavFormat,
        /// Declared bits per sample.
        bits: u16,
    },
    /// `block_align` does not match `channels * (bits_per_sample / 8)`.
    #[error("WAV block_align mismatch: expected {expected}, got {actual}")]
    InvalidBlockAlign {
        /// Expected block alignment in bytes.
        expected: u16,
        /// Value declared in header.
        actual: u16,
    },
    /// `byte_rate` does not match `sample_rate * block_align`.
    #[error("WAV byte_rate mismatch: expected {expected}, got {actual}")]
    InvalidByteRate {
        /// Expected byte rate.
        expected: u32,
        /// Value declared in header.
        actual: u32,
    },
    /// `data` chunk size is not an integer multiple of `block_align`.
    #[error("WAV data length {data_len} is not aligned to block_align {block_align}")]
    DataLengthNotAligned {
        /// Declared `data` payload length.
        data_len: usize,
        /// Frame size in bytes.
        block_align: u16,
    },
}

/// Parses and validates a RIFF/WAVE PCM header from `bytes`.
///
/// Supports skipping auxiliary chunks (e.g., `LIST`, `JUNK`, `fact`) with RIFF even-byte
/// padding and performs checked arithmetic on every offset and header invariant.
pub fn parse_wav_header(bytes: &[u8]) -> Result<WavInfo, WavError> {
    if bytes.len() < RIFF_HEADER_LEN {
        return Err(WavError::TooShort {
            expected: RIFF_HEADER_LEN,
            actual: bytes.len(),
        });
    }
    if &bytes[0..4] != b"RIFF" {
        return Err(WavError::InvalidRiffHeader);
    }
    if &bytes[8..12] != b"WAVE" {
        return Err(WavError::InvalidWaveHeader);
    }

    let riff_size = read_u32_le(bytes, 4)?;
    let riff_end =
        (riff_size as usize)
            .checked_add(CHUNK_HEADER_LEN)
            .ok_or(WavError::InvalidChunkSize {
                chunk_id: *b"RIFF",
                offset: 0,
                size: riff_size,
            })?;
    if riff_end < RIFF_HEADER_LEN {
        return Err(WavError::InvalidChunkSize {
            chunk_id: *b"RIFF",
            offset: 0,
            size: riff_size,
        });
    }
    if riff_end > bytes.len() {
        return Err(WavError::TooShort {
            expected: riff_end,
            actual: bytes.len(),
        });
    }

    let mut fmt_info: Option<(WavFormat, u16, u32, u32, u16, u16)> = None;
    let mut data_info: Option<(usize, usize)> = None;
    let mut offset = RIFF_HEADER_LEN;

    while offset < riff_end {
        let remaining = riff_end - offset;
        if remaining == 1 {
            // Trailing single pad byte.
            break;
        }
        if remaining < CHUNK_HEADER_LEN {
            return Err(WavError::TooShort {
                expected: offset + CHUNK_HEADER_LEN,
                actual: riff_end,
            });
        }
        let chunk_id = [
            bytes[offset],
            bytes[offset + 1],
            bytes[offset + 2],
            bytes[offset + 3],
        ];
        let chunk_size = read_u32_le(bytes, offset + 4)?;
        let payload_start = offset + CHUNK_HEADER_LEN;
        let payload_end =
            payload_start
                .checked_add(chunk_size as usize)
                .ok_or(WavError::InvalidChunkSize {
                    chunk_id,
                    offset,
                    size: chunk_size,
                })?;
        if payload_end > riff_end {
            return Err(WavError::InvalidChunkSize {
                chunk_id,
                offset,
                size: chunk_size,
            });
        }

        match &chunk_id {
            b"fmt " => {
                if (chunk_size as usize) < MIN_FMT_CHUNK_LEN {
                    return Err(WavError::InvalidFmtChunkSize(chunk_size));
                }
                let format_tag = read_u16_le(bytes, payload_start)?;
                let format = match format_tag {
                    1 => WavFormat::Pcm,
                    3 => WavFormat::IeeeFloat,
                    other => return Err(WavError::UnsupportedFormat(other)),
                };
                let channels = read_u16_le(bytes, payload_start + 2)?;
                if channels == 0 {
                    return Err(WavError::InvalidChannelCount(channels));
                }
                let sample_rate = read_u32_le(bytes, payload_start + 4)?;
                if sample_rate == 0 {
                    return Err(WavError::InvalidSampleRate(sample_rate));
                }
                let byte_rate = read_u32_le(bytes, payload_start + 8)?;
                let block_align = read_u16_le(bytes, payload_start + 12)?;
                let bits_per_sample = read_u16_le(bytes, payload_start + 14)?;

                let valid_bits = match format {
                    WavFormat::Pcm => matches!(bits_per_sample, 8 | 16 | 24 | 32),
                    WavFormat::IeeeFloat => matches!(bits_per_sample, 32 | 64),
                };
                if !valid_bits {
                    return Err(WavError::InvalidBitsPerSample {
                        format,
                        bits: bits_per_sample,
                    });
                }

                let bytes_per_sample = bits_per_sample / 8;
                let expected_block_align =
                    channels
                        .checked_mul(bytes_per_sample)
                        .ok_or(WavError::InvalidBlockAlign {
                            expected: u16::MAX,
                            actual: block_align,
                        })?;
                if block_align != expected_block_align {
                    return Err(WavError::InvalidBlockAlign {
                        expected: expected_block_align,
                        actual: block_align,
                    });
                }

                let expected_byte_rate = sample_rate.checked_mul(u32::from(block_align)).ok_or(
                    WavError::InvalidByteRate {
                        expected: u32::MAX,
                        actual: byte_rate,
                    },
                )?;
                if byte_rate != expected_byte_rate {
                    return Err(WavError::InvalidByteRate {
                        expected: expected_byte_rate,
                        actual: byte_rate,
                    });
                }

                fmt_info = Some((
                    format,
                    channels,
                    sample_rate,
                    byte_rate,
                    block_align,
                    bits_per_sample,
                ));
            }
            b"data" if data_info.is_none() => {
                data_info = Some((payload_start, chunk_size as usize));
            }
            _ => {}
        }

        // RIFF chunks are padded to an even byte boundary.
        let pad = usize::from((chunk_size & 1) != 0);
        offset = payload_end
            .checked_add(pad)
            .ok_or(WavError::InvalidChunkSize {
                chunk_id,
                offset,
                size: chunk_size,
            })?;
    }

    let (format, channels, sample_rate, byte_rate, block_align, bits_per_sample) =
        fmt_info.ok_or(WavError::MissingFmtChunk)?;
    let (data_offset, data_len) = data_info.ok_or(WavError::MissingDataChunk)?;

    if data_len % usize::from(block_align) != 0 {
        return Err(WavError::DataLengthNotAligned {
            data_len,
            block_align,
        });
    }

    let frame_count = (data_len as u64) / u64::from(block_align);
    let duration_ms = frame_count.saturating_mul(1000) / u64::from(sample_rate);

    Ok(WavInfo {
        format,
        channels,
        sample_rate,
        byte_rate,
        block_align,
        bits_per_sample,
        data_offset,
        data_len,
        frame_count,
        duration_ms,
    })
}

/// Returns the validated PCM payload slice corresponding to `info`.
pub fn wav_pcm_bytes<'a>(bytes: &'a [u8], info: &WavInfo) -> Result<&'a [u8], WavError> {
    let end = info
        .data_offset
        .checked_add(info.data_len)
        .ok_or(WavError::TooShort {
            expected: usize::MAX,
            actual: bytes.len(),
        })?;
    if end > bytes.len() {
        return Err(WavError::TooShort {
            expected: end,
            actual: bytes.len(),
        });
    }
    Ok(&bytes[info.data_offset..end])
}

fn read_u16_le(bytes: &[u8], offset: usize) -> Result<u16, WavError> {
    let end = offset.checked_add(2).ok_or(WavError::TooShort {
        expected: usize::MAX,
        actual: bytes.len(),
    })?;
    let slice = bytes.get(offset..end).ok_or(WavError::TooShort {
        expected: end,
        actual: bytes.len(),
    })?;
    Ok(u16::from_le_bytes([slice[0], slice[1]]))
}

fn read_u32_le(bytes: &[u8], offset: usize) -> Result<u32, WavError> {
    let end = offset.checked_add(4).ok_or(WavError::TooShort {
        expected: usize::MAX,
        actual: bytes.len(),
    })?;
    let slice = bytes.get(offset..end).ok_or(WavError::TooShort {
        expected: end,
        actual: bytes.len(),
    })?;
    Ok(u32::from_le_bytes([slice[0], slice[1], slice[2], slice[3]]))
}

fn format_fourcc(id: [u8; 4]) -> String {
    id.iter()
        .map(|&b| {
            if b.is_ascii_graphic() || b == b' ' {
                b as char
            } else {
                '.'
            }
        })
        .collect()
}
