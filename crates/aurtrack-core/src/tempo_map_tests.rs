use super::*;

fn tempo(bpm: f64) -> Tempo {
    match Tempo::new(bpm) {
        Ok(val) => val,
        Err(err) => panic!("测试速度参数非法 {bpm}: {err}"),
    }
}

fn sig(num: u8, den: u8) -> TimeSignature {
    match TimeSignature::new(num, den) {
        Ok(val) => val,
        Err(err) => panic!("测试拍号参数非法 {num}/{den}: {err}"),
    }
}

#[test]
fn constant_tempo_matches_tick_frame_bit_for_bit() {
    let rate = SampleRate::DEFAULT;
    let bpm = tempo(128.5);
    let map = TempoMap::constant(bpm, TimeSignature::default(), rate);
    assert!(map.is_constant_tempo());
    assert_eq!(map.sample_rate(), rate);
    assert_eq!(map.base_tempo(), bpm);
    assert_eq!(map.base_time_signature(), sig(4, 4));
    assert_eq!(map.tick_to_frame(Tick::ZERO), Frame::ZERO);
    assert_eq!(map.frame_to_tick(Frame::ZERO), Tick::ZERO);

    for tick_val in [-1_920, -1, 0, 1, 480, 960, 3_840, 15_360, 123_456] {
        let tick = Tick(tick_val);
        let frame = map.tick_to_frame(tick);
        assert_eq!(frame, tick.to_frame(bpm, rate));
        assert_eq!(map.frame_to_tick(frame), Tick::from_frame(frame, bpm, rate));
    }
}

#[test]
fn step_tempo_change_exact_frames_dedup_and_round_trip() {
    let rate = SampleRate::DEFAULT;
    // 验证：无序输入、负刻钳位至 0、同刻保留最后一项。
    let map = TempoMap::compile(
        tempo(90.0),
        sig(4, 4),
        &[
            TempoPoint::new(Tick(7_680), tempo(150.0), TempoCurve::Step),
            TempoPoint::new(Tick(-100), tempo(120.0), TempoCurve::Step),
            TempoPoint::new(Tick(7_680), tempo(180.0), TempoCurve::Step),
        ],
        &[],
        rate,
    );
    assert!(!map.is_constant_tempo());
    assert_eq!(map.base_tempo(), tempo(120.0));
    // Bars 1-2 (7680 ticks) at 120 BPM = 4.0s = 192000 frames;
    // Bars 3-4 (+7680 ticks) at 180 BPM = 8/3s = 128000 frames -> 320000 frames.
    assert_eq!(map.tick_to_frame(Tick(7_680)), Frame(192_000));
    assert_eq!(map.tick_to_frame(Tick(8_640)), Frame(208_000));
    assert_eq!(map.tick_to_frame(Tick(15_360)), Frame(320_000));
    for tick in [0, 960, 3_840, 7_680, 8_640, 11_520, 15_360] {
        let frame = map.tick_to_frame(Tick(tick));
        assert_eq!(map.frame_to_tick(frame), Tick(tick));
    }
    assert!((map.bpm_at_tick(Tick(7_679)).as_f64() - 120.0).abs() < 1e-9);
    assert!((map.bpm_at_tick(Tick(7_680)).as_f64() - 180.0).abs() < 1e-9);
    assert!((map.bpm_at_frame(Frame(191_999)).as_f64() - 120.0).abs() < 1e-9);
    assert!((map.bpm_at_frame(Frame(192_000)).as_f64() - 180.0).abs() < 1e-9);
}

#[test]
fn linear_accelerando_and_ritardando_exact_integral_and_round_trip() {
    let rate = SampleRate::DEFAULT;
    let cases = [
        (100.0_f64, 200.0_f64, 115_200.0_f64 * 2.0_f64.ln()),
        (180.0_f64, 90.0_f64, 128_000.0_f64 * 2.0_f64.ln()),
    ];
    for (b0, b1, expected_end) in cases {
        let map = TempoMap::compile(
            tempo(b0),
            sig(4, 4),
            &[
                TempoPoint::new(Tick::ZERO, tempo(b0), TempoCurve::Linear),
                TempoPoint::new(Tick(3_840), tempo(b1), TempoCurve::Step),
            ],
            &[],
            rate,
        );
        assert_eq!(
            map.tick_to_frame(Tick(3_840)),
            Frame(expected_end.round() as i64)
        );
        assert!((map.bpm_at_tick(Tick(1_920)).as_f64() - f64::midpoint(b0, b1)).abs() < 1e-9);
        for i in 0..20 {
            let tick = Tick(i * 192);
            let frame = map.tick_to_frame(tick);
            let recovered = map.frame_to_tick(frame);
            assert!(
                (recovered.0 - tick.0).abs() <= 1,
                "线性速度往返误差超界: tick={} -> frame={} -> recovered={}",
                tick.0,
                frame.0,
                recovered.0
            );
            let bpm_t = map.bpm_at_tick(tick).as_f64();
            let bpm_f = map.bpm_at_frame(frame).as_f64();
            assert!((bpm_t - bpm_f).abs() < 0.05);
        }
        // 负刻与负帧按首段起点速度线性外推，不得出现 NaN。
        assert_eq!(
            map.tick_to_frame(Tick(-960)),
            Tick(-960).to_frame(tempo(b0), rate)
        );
        assert_eq!(
            map.frame_to_tick(Frame(-24_000)),
            Tick::from_frame(Frame(-24_000), tempo(b0), rate)
        );
    }
}

#[test]
fn time_signature_changes_bar_beat_and_downbeat_stepping() {
    let map = TempoMap::compile(
        Tempo::DEFAULT,
        sig(4, 4),
        &[],
        &[
            TimeSigPoint::new(Tick(3_840), sig(3, 4)),
            TimeSigPoint::new(Tick(6_720), sig(6, 8)),
        ],
        SampleRate::DEFAULT,
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(-10)),
        BarBeatPosition::new(1, 1, 0, sig(4, 4))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(0)),
        BarBeatPosition::new(1, 1, 0, sig(4, 4))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(1_200)),
        BarBeatPosition::new(1, 2, 240, sig(4, 4))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(3_840)),
        BarBeatPosition::new(2, 1, 0, sig(3, 4))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(5_760)),
        BarBeatPosition::new(2, 3, 0, sig(3, 4))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(6_720)),
        BarBeatPosition::new(3, 1, 0, sig(6, 8))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(7_200)),
        BarBeatPosition::new(3, 2, 0, sig(6, 8))
    );
    assert_eq!(
        map.bar_beat_at_tick(Tick(9_600)),
        BarBeatPosition::new(4, 1, 0, sig(6, 8))
    );
    assert_eq!(map.time_signature_at_tick(Tick(0)), sig(4, 4));
    assert_eq!(map.time_signature_at_tick(Tick(3_840)), sig(3, 4));
    assert_eq!(map.time_signature_at_tick(Tick(6_720)), sig(6, 8));

    let mut cursor = Tick::ZERO;
    let mut beats = Vec::new();
    while cursor.0 <= 9_600 {
        let (bt, downbeat) = map.beat_at_or_after(cursor);
        beats.push((bt.0, downbeat));
        cursor = Tick(bt.0 + 1);
    }
    assert_eq!(
        beats,
        vec![
            (0, true),
            (960, false),
            (1_920, false),
            (2_880, false),
            (3_840, true),
            (4_800, false),
            (5_760, false),
            (6_720, true),
            (7_200, false),
            (7_680, false),
            (8_160, false),
            (8_640, false),
            (9_120, false),
            (9_600, true),
        ]
    );
}

#[test]
fn mid_bar_time_signature_change_snaps_next_beat_to_downbeat() {
    let map = TempoMap::compile(
        Tempo::DEFAULT,
        sig(4, 4),
        &[],
        &[TimeSigPoint::new(Tick(1_920), sig(3, 4))],
        SampleRate::DEFAULT,
    );
    assert_eq!(map.beat_at_or_after(Tick(1_500)), (Tick(1_920), true));
    assert_eq!(
        map.bar_beat_at_tick(Tick(1_920)),
        BarBeatPosition::new(2, 1, 0, sig(3, 4))
    );
}
