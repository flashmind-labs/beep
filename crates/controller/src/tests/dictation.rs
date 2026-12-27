use super::*;

fn pcm_samples(chunk: &Chunk) -> Vec<i16> {
    chunk
        .pcm
        .as_chunks::<2>()
        .0
        .iter()
        .copied()
        .map(i16::from_le_bytes)
        .collect()
}

#[test]
fn resamples_each_device_rate_to_one_pcm16_chunk_per_tenth_second() {
    for rate in [8_000, 16_000, 44_100, 48_000] {
        let input = vec![0.5_f32; rate as usize];
        let mut pcm = Pcm::new(rate);
        let mut output = Vec::new();
        for callback in input.chunks(113) {
            pcm.push(callback, 1, |chunk| output.push(chunk));
        }
        output.extend(pcm.take_chunk());

        // The last upsampled point interpolates against the first frame of the next callback.
        let expected = if rate == 8_000 { 31_998 } else { 32_000 };
        assert_eq!(
            output.iter().map(|chunk| chunk.pcm.len()).sum::<usize>(),
            expected
        );
        assert!(
            output
                .iter()
                .all(|chunk| pcm_samples(chunk).iter().all(|&sample| sample == 16_384))
        );
        assert_eq!(output[0].level, 18);
        assert!(output[9].level > 45);
    }
}

#[test]
fn linearly_interpolates_across_callback_boundaries() {
    let mut pcm = Pcm::new(8_000);
    pcm.push(&[0_i16], 1, |_| unreachable!());
    pcm.push(&[16_384_i16], 1, |_| unreachable!());
    assert_eq!(
        pcm_samples(&pcm.take_chunk().expect("PCM")),
        [0, 8192, 16384]
    );
}

#[test]
fn downmixes_unsigned_stereo_and_reports_zero_rms_for_silence() {
    let mut pcm = Pcm::new(16_000);
    pcm.push(&[16_384_u16, 49_152, 32_768, 32_768], 2, |_| unreachable!());
    let chunk = pcm.take_chunk().expect("PCM");
    assert_eq!(pcm_samples(&chunk), [0, 0]);
    assert_eq!(chunk.level, 0);
}

#[test]
fn language_codes_follow_provider_limits() {
    assert_eq!(language(Some("NB-no".into()), 2).as_deref(), Some("no"));
    assert_eq!(language(Some(" eng ".into()), 3).as_deref(), Some("eng"));
    assert_eq!(language(Some("eng".into()), 2), None);
    assert_eq!(language(Some("12".into()), 3), None);
    assert_eq!(language(None, 3), None);
}
