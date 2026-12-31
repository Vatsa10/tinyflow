//! Reading and writing WAV files (for the command-line tool and tests; the app records straight to 16 kHz floats).

use std::path::Path;

/// Mono samples in [-1, 1] and their rate. Handles PCM 8/16/24/32-bit and 32/64-bit float, any channel count
/// (averaged), and the extensible header.
pub fn read(path: &Path) -> Result<(Vec<f32>, u32), String> {
    let b = std::fs::read(path).map_err(|e| format!("{}: {e}", path.display()))?;
    parse(&b).map_err(|e| format!("{}: {e}", path.display()))
}

pub fn parse(b: &[u8]) -> Result<(Vec<f32>, u32), String> {
    if b.len() < 12 || &b[0..4] != b"RIFF" || &b[8..12] != b"WAVE" {
        return Err("not a WAV file".into());
    }
    let u16_at = |i: usize| u16::from_le_bytes([b[i], b[i + 1]]);
    let u32_at = |i: usize| u32::from_le_bytes([b[i], b[i + 1], b[i + 2], b[i + 3]]);
    let (mut fmt, mut data) = (None, None);
    let mut i = 12;
    while i + 8 <= b.len() {
        let id = &b[i..i + 4];
        let len = u32_at(i + 4) as usize;
        let body = i + 8;
        let end = body.saturating_add(len).min(b.len());
        if id == b"fmt " && end - body >= 16 {
            let mut tag = u16_at(body);
            if tag == 0xFFFE && end - body >= 26 {
                tag = u16_at(body + 24); // extensible: the real format is the first half of the sub-format GUID
            }
            fmt = Some((tag, u16_at(body + 2) as usize, u32_at(body + 4), u16_at(body + 14) as usize));
        } else if id == b"data" {
            data = Some(&b[body..end]);
        }
        i = end + (len & 1);
    }
    let (tag, ch, rate, bits) = fmt.ok_or("no fmt chunk")?;
    let data = data.ok_or("no data chunk")?;
    if ch == 0 || rate == 0 {
        return Err("bad format".into());
    }
    let bytes = bits / 8;
    let sample: fn(&[u8]) -> f32 = match (tag, bits) {
        (1, 8) => |s| (s[0] as f32 - 128.0) / 128.0,
        (1, 16) => |s| i16::from_le_bytes([s[0], s[1]]) as f32 / 32768.0,
        (1, 24) => |s| (i32::from_le_bytes([0, s[0], s[1], s[2]]) >> 8) as f32 / 8_388_608.0,
        (1, 32) => |s| i32::from_le_bytes([s[0], s[1], s[2], s[3]]) as f32 / 2_147_483_648.0,
        (3, 32) => |s| f32::from_le_bytes([s[0], s[1], s[2], s[3]]),
        (3, 64) => |s| f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]) as f32,
        _ => return Err(format!("unsupported encoding (format {tag}, {bits} bits)")),
    };
    let frame = bytes * ch;
    let out = data.chunks_exact(frame).map(|f| f.chunks_exact(bytes).map(sample).sum::<f32>() / ch as f32).collect();
    Ok((out, rate))
}

/// Mono 16 kHz samples of a WAV file at any rate.
pub fn read_16k(path: &Path) -> Result<Vec<f32>, String> {
    let (x, rate) = read(path)?;
    Ok(if rate == tinyasr::SAMPLE_RATE { x } else { tinyasr::lid::resample(&x, rate, tinyasr::SAMPLE_RATE) })
}

/// 16-bit mono WAV bytes.
pub fn encode_16bit(samples: &[f32], rate: u32) -> Vec<u8> {
    let n = (samples.len() * 2) as u32;
    let mut b = Vec::with_capacity(44 + samples.len() * 2);
    b.extend_from_slice(b"RIFF");
    b.extend_from_slice(&(36 + n).to_le_bytes());
    b.extend_from_slice(b"WAVEfmt ");
    b.extend_from_slice(&16u32.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&1u16.to_le_bytes());
    b.extend_from_slice(&rate.to_le_bytes());
    b.extend_from_slice(&(rate * 2).to_le_bytes());
    b.extend_from_slice(&2u16.to_le_bytes());
    b.extend_from_slice(&16u16.to_le_bytes());
    b.extend_from_slice(b"data");
    b.extend_from_slice(&n.to_le_bytes());
    for s in samples {
        b.extend_from_slice(&((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_16bit() {
        let x: Vec<f32> = (0..1600).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        let (y, rate) = parse(&encode_16bit(&x, 16000)).unwrap();
        assert_eq!(rate, 16000);
        assert_eq!(y.len(), x.len());
        assert!(x.iter().zip(&y).all(|(a, b)| (a - b).abs() < 1e-3));
    }

    #[test]
    fn stereo_float_with_extra_chunks() {
        let mut b = Vec::new();
        b.extend_from_slice(b"RIFF\0\0\0\0WAVE");
        b.extend_from_slice(b"LIST\x03\0\0\0abc\0"); // odd-sized chunk, padded
        b.extend_from_slice(b"fmt \x10\0\0\0");
        b.extend_from_slice(&3u16.to_le_bytes());
        b.extend_from_slice(&2u16.to_le_bytes());
        b.extend_from_slice(&48000u32.to_le_bytes());
        b.extend_from_slice(&(48000u32 * 8).to_le_bytes());
        b.extend_from_slice(&8u16.to_le_bytes());
        b.extend_from_slice(&32u16.to_le_bytes());
        b.extend_from_slice(b"data\x10\0\0\0");
        for v in [0.5f32, -0.5, 1.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        let (y, rate) = parse(&b).unwrap();
        assert_eq!(rate, 48000);
        assert_eq!(y, vec![0.0, 0.5]);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse(b"hello").is_err());
        assert!(parse(b"RIFF\0\0\0\0WAVEdata\0\0\0\0").is_err());
    }
}
