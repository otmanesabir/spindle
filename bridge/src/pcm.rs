use crate::abi::{SAMPLE_FLOAT32LE, SAMPLE_S16LE, VOLUME_NORM};
use std::ffi::c_int;

pub fn sample_size(format: c_int) -> Option<usize> {
    match format {
        SAMPLE_S16LE => Some(2),
        SAMPLE_FLOAT32LE => Some(4),
        _ => None,
    }
}

/// PulseAudio volumes are cubic, so half the slider sounds about half as loud.
pub fn gain(volume: u32) -> f32 {
    let level = volume.min(VOLUME_NORM) as f32 / VOLUME_NORM as f32;
    level * level * level
}

/// Converts to 16-bit samples, moving gradually between gains so volume changes do not click.
pub fn convert(format: c_int, input: &[u8], from: f32, to: f32, output: &mut Vec<u8>) {
    let Some(size) = sample_size(format) else {
        return;
    };
    let count = input.len() / size;
    let step = if count > 0 { (to - from) / count as f32 } else { 0.0 };
    output.reserve(count * 2);
    for (index, bytes) in input.chunks_exact(size).enumerate() {
        let sample = if size == 4 {
            f32::from_le_bytes(bytes.try_into().unwrap())
        } else {
            f32::from(i16::from_le_bytes(bytes.try_into().unwrap())) / 32768.0
        };
        let scaled = sample * (from + step * index as f32) * 32768.0;
        output.extend_from_slice(&(scaled.round() as i16).to_le_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floats(samples: &[f32], gain: f32) -> Vec<i16> {
        let input: Vec<u8> = samples.iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut output = Vec::new();
        convert(SAMPLE_FLOAT32LE, &input, gain, gain, &mut output);
        output.as_chunks().0.iter().map(|bytes| i16::from_le_bytes(*bytes)).collect()
    }

    #[test]
    fn floats_become_full_range_and_never_wrap() {
        assert_eq!(floats(&[0.0, 0.5, -0.5, -1.0], 1.0), [0, 16384, -16384, -32768]);
        assert_eq!(floats(&[1.0, 4.0, -4.0], 1.0), [32767, 32767, -32768]);
        assert_eq!(floats(&[f32::NAN, f32::INFINITY], 1.0), [0, 32767]);
    }

    #[test]
    fn sixteen_bit_input_is_unchanged_at_full_volume() {
        let samples: Vec<u8> =
            [0i16, 1, -1, 12345, i16::MIN, i16::MAX].iter().flat_map(|s| s.to_le_bytes()).collect();
        let mut output = Vec::new();
        convert(SAMPLE_S16LE, &samples, 1.0, 1.0, &mut output);
        assert_eq!(output, samples);
    }

    #[test]
    fn volume_is_cubic_and_capped() {
        assert_eq!(gain(0), 0.0);
        assert_eq!(gain(VOLUME_NORM), 1.0);
        assert_eq!(gain(VOLUME_NORM * 2), 1.0);
        assert_eq!(gain(VOLUME_NORM / 2), 0.125);
    }
}
