//! WAV files for Wyoming's audio: plain PCM, which is all speech services send and take.

use super::Audio;

/// A WAV file of `audio`.
pub fn encode(audio: &Audio) -> Vec<u8> {
    let data = audio.samples.len() as u32;
    let block = audio.channels * audio.width;
    let mut out = Vec::with_capacity(44 + audio.samples.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&audio.channels.to_le_bytes());
    out.extend_from_slice(&audio.rate.to_le_bytes());
    out.extend_from_slice(&(audio.rate * block as u32).to_le_bytes());
    out.extend_from_slice(&block.to_le_bytes());
    out.extend_from_slice(&(audio.width * 8).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data.to_le_bytes());
    out.extend_from_slice(&audio.samples);
    out
}

/// The audio in a PCM WAV file; `None` for anything else.
pub fn decode(bytes: &[u8]) -> Option<Audio> {
    if bytes.len() < 12 || &bytes[..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return None;
    }
    let u16_at = |b: &[u8], i: usize| Some(u16::from_le_bytes(b.get(i..i + 2)?.try_into().ok()?));
    let u32_at = |b: &[u8], i: usize| Some(u32::from_le_bytes(b.get(i..i + 4)?.try_into().ok()?));
    let mut at = 12;
    let mut format = None;
    while at + 8 <= bytes.len() {
        let id = &bytes[at..at + 4];
        let len = u32_at(bytes, at + 4)? as usize;
        let body = bytes.get(at + 8..(at + 8).checked_add(len)?.min(bytes.len()))?;
        match id {
            b"fmt " => {
                // PCM, or WAVE_FORMAT_EXTENSIBLE (which here is PCM too).
                if !matches!(u16_at(body, 0)?, 1 | 0xFFFE) {
                    return None;
                }
                let (channels, rate, bits) = (u16_at(body, 2)?, u32_at(body, 4)?, u16_at(body, 14)?);
                if channels == 0 || rate == 0 || bits == 0 || bits % 8 != 0 {
                    return None;
                }
                format = Some((rate, bits / 8, channels));
            }
            b"data" => {
                let (rate, width, channels) = format?;
                return Some(Audio { rate, width, channels, samples: body.to_vec() });
            }
            _ => {}
        }
        at += 8 + len + (len & 1);
    }
    None
}
