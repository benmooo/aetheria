use super::*;

#[test]
fn biquad_low_pass_attenuates_nyquist() {
    let mut lp = BiquadFilter::low_pass(44_100.0, 500.0, core::f32::consts::FRAC_1_SQRT_2);
    assert_eq!(lp.kind(), BiquadFilterKind::LowPass);
    assert_eq!(lp.sample_rate(), 44_100.0);

    let mut samples = [1.0, -1.0, 1.0, -1.0, 1.0, -1.0, 1.0, -1.0];
    lp.process_block(&mut samples);
    assert!(samples[7].abs() < 0.25);
    lp.reset();
    assert_eq!(lp.process_sample(f32::NAN), 0.0);
}

#[test]
fn reverb_ducker_and_soft_limit_stay_bounded() {
    let mut reverb = SchroederReverb::new(48_000.0);
    reverb.set_params(0.8, 0.35, 0.4);
    let (wl, wr) = reverb.process_stereo(0.8, 0.8);
    assert!(wl.is_finite() && wr.is_finite());
    reverb.reset();

    let mut ducker = SidechainDucker::new(44_100.0);
    for _ in 0..256 {
        let g = ducker.process_gain(1.0, 1.0);
        assert!((0.0..=1.0).contains(&g));
    }
    assert!(ducker.current_gain() < 0.8);
    ducker.reset();
    assert_eq!(ducker.current_gain(), 1.0);

    assert_eq!(soft_limit(f32::INFINITY), 0.0);
    assert!(soft_limit(10.0) <= 1.0);
    assert!(soft_limit(-10.0) >= -1.0);
}
