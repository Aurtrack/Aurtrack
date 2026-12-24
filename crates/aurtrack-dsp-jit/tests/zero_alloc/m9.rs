use std::collections::BTreeMap;

use aurtrack_core::{
    BlockProcessor, DEFAULT_BLOCK_SIZE, EventBuffer, GroupId, MidiPitch, ParamEvent, StereoBlock,
};
use aurtrack_dsp::DEFAULT_POLYPHONY;
use aurtrack_graph::{NodeGroup, PRESET_FX_LIMITER, PRESET_FX_PHASER, PRESET_SYNTH_PLUCK};

use super::{
    BoxError, compile_pair_for_zero_alloc, make_ctx, push_chord_off, push_chord_on, with_counting,
};

/// 校验 M9 `preset.synth.pluck` (8 声部) -> `preset.fx.phaser` -> `preset.fx.limiter`
/// 连续 200 块（含实时参数平滑）严格零堆分配与零释放。
pub(super) fn verify_m9_pluck_phaser_limiter_zero_alloc(
    groups: &BTreeMap<GroupId, NodeGroup>,
    chord: [MidiPitch; 8],
) -> Result<(), BoxError> {
    let (_, mut pluck) =
        compile_pair_for_zero_alloc(groups, PRESET_SYNTH_PLUCK, DEFAULT_POLYPHONY)?;
    let (_, mut phaser) = compile_pair_for_zero_alloc(groups, PRESET_FX_PHASER, 1)?;
    let (_, mut limiter) = compile_pair_for_zero_alloc(groups, PRESET_FX_LIMITER, 1)?;
    let bright = pluck
        .param_id("brightness")
        .ok_or("pluck 缺少 brightness")?;
    let rate = phaser.param_id("rate").ok_or("phaser 缺少 rate")?;
    let drive = limiter
        .param_id("drive_db")
        .ok_or("limiter 缺少 drive_db")?;

    let empty = StereoBlock::with_capacity(0);
    let mut pluck_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut phaser_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let mut lim_out = StereoBlock::with_capacity(DEFAULT_BLOCK_SIZE);
    let (mut p_ev, mut ph_ev, mut l_ev) = (
        EventBuffer::with_capacity(16, 4),
        EventBuffer::with_capacity(0, 4),
        EventBuffer::with_capacity(0, 4),
    );

    let ((all_ok, max_peak), allocs, deallocs) = with_counting(|| {
        let (mut peak, mut ok) = (0.0_f32, true);
        for b in 0..200_usize {
            p_ev.clear();
            ph_ev.clear();
            l_ev.clear();
            if b == 0 {
                push_chord_on(&mut p_ev, chord, 2, 0.85);
            } else if b == 40 {
                p_ev.push_param(ParamEvent::new(4, bright, 0.35));
            } else if b == 60 {
                ph_ev.push_param(ParamEvent::new(8, rate, 2.0));
            } else if b == 80 {
                l_ev.push_param(ParamEvent::new(12, drive, 12.0));
            } else if b == 130 {
                push_chord_off(&mut p_ev, chord);
            }
            let ctx = make_ctx(b);
            let ok1 = pluck
                .process(&ctx, empty.as_slice(), pluck_out.as_slice_mut(), &p_ev)
                .is_ok();
            let ok2 = phaser
                .process(
                    &ctx,
                    pluck_out.as_slice(),
                    phaser_out.as_slice_mut(),
                    &ph_ev,
                )
                .is_ok();
            let ok3 = limiter
                .process(&ctx, phaser_out.as_slice(), lim_out.as_slice_mut(), &l_ev)
                .is_ok();
            let (pl, pr) = lim_out.peak();
            if !ok1 || !ok2 || !ok3 || !pl.is_finite() || !pr.is_finite() {
                ok = false;
                break;
            }
            peak = peak.max(pl).max(pr);
        }
        (ok, peak)
    });

    assert!(
        all_ok && max_peak > 0.05,
        "pluck+phaser+limiter 峰值过低：{max_peak}"
    );
    assert_eq!(
        (allocs, deallocs),
        (0, 0),
        "pluck+phaser+limiter 200 块处理期间发生堆操作：alloc={allocs}, dealloc={deallocs}"
    );
    println!(
        "[zero_alloc] pluck(8v)+phaser+limiter (200 blocks): allocs={allocs}, deallocs={deallocs}, peak={max_peak:.4}"
    );
    Ok(())
}
