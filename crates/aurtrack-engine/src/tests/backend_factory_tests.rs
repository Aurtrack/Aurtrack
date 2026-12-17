use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use aurtrack_core::{ClipId, Frame, GroupId, MidiPitch, NodeId, NoteId, Tick, TrackId};
use aurtrack_doc::{Clip, DeviceSlot, Note, Project, Track, TrackFreezeState, TrackKind};
use aurtrack_dsp::jit_abi::{JitCallFrame, JitEvalHost, jit_eval_instr};
use aurtrack_dsp::{CompiledGraph, SubblockBackend};
use aurtrack_graph::{PRESET_FX_GAIN, PRESET_SYNTH_BASIC};

use super::{TestResult, register_stereo_asset, render_frames};
use crate::{
    DspBackendFactory, LoadedMediaBank, NoopPluginFactory, PreparedSession, create_engine_pair,
    render_offline, render_offline_with_dsp_backend, render_track_pre_fader,
    render_track_pre_fader_with_dsp_backend,
};

#[derive(Debug)]
struct CountingTrampolineBackend {
    instr_count: u32,
    eval_calls: Arc<AtomicUsize>,
}

impl SubblockBackend for CountingTrampolineBackend {
    fn evaluate(&self, frame: &mut JitCallFrame, host: &mut JitEvalHost<'_>) {
        self.eval_calls.fetch_add(1, Ordering::Relaxed);
        for idx in 0..self.instr_count {
            jit_eval_instr(frame, host, idx);
        }
    }
}

#[derive(Debug, Default)]
struct CountingBackendFactory {
    build_calls: AtomicUsize,
    eval_calls: Arc<AtomicUsize>,
}

impl DspBackendFactory for CountingBackendFactory {
    fn build_backend(&self, compiled: &Arc<CompiledGraph>) -> Option<Arc<dyn SubblockBackend>> {
        self.build_calls.fetch_add(1, Ordering::Relaxed);
        Some(Arc::new(CountingTrampolineBackend {
            instr_count: compiled.instructions.len() as u32,
            eval_calls: Arc::clone(&self.eval_calls),
        }))
    }
}

fn synth_project() -> Result<(Project, LoadedMediaBank, TrackId), Box<dyn std::error::Error>> {
    let track_id = TrackId::new("trk-jit")?;
    let note = Note::new(NoteId::new("nte-1")?, MidiPitch::A4, Tick::ZERO, Tick(480));
    let clip = Clip::new_midi(
        ClipId::new("clp-1")?,
        "Tone",
        Tick::ZERO,
        Tick(480),
        vec![note],
    );
    let track = Track::new(track_id.clone(), "Synth", TrackKind::Midi)
        .with_clip(clip)
        .with_device(DeviceSlot::node_group(
            NodeId::new("nde-synth")?,
            GroupId::new(PRESET_SYNTH_BASIC)?,
        ))
        .with_device(DeviceSlot::node_group(
            NodeId::new("nde-gain")?,
            GroupId::new(PRESET_FX_GAIN)?,
        ));
    let project = Project::new("backend-factory").with_track(track);
    let media = LoadedMediaBank::new(project.sample_rate);
    Ok((project, media, track_id))
}

#[test]
fn custom_dsp_backend_factory_runs_across_session_offline_and_freeze() -> TestResult {
    let (project, media, track_id) = synth_project()?;
    let factory = CountingBackendFactory::default();
    let frames = 256_u64;

    let session =
        PreparedSession::compile_with_dsp_backend(&project, &media, &NoopPluginFactory, &factory)?;
    assert_eq!(factory.build_calls.load(Ordering::Relaxed), 2);
    let (mut control, mut renderer) = create_engine_pair(session, project.sample_rate);
    control.play()?;
    let (rt_l, rt_r) = render_frames(&mut renderer, frames as usize);
    let after_rt = factory.eval_calls.load(Ordering::Relaxed);
    assert!(after_rt > 0, "实时会话应调用注入的子块后端");

    let ref_off = render_offline(&project, &media, &NoopPluginFactory, Frame::ZERO, frames)?;
    let custom_off = render_offline_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &factory,
        Frame::ZERO,
        frames,
    )?;
    assert_eq!(factory.build_calls.load(Ordering::Relaxed), 4);
    assert!(factory.eval_calls.load(Ordering::Relaxed) > after_rt);
    assert_eq!(rt_l, ref_off.left);
    assert_eq!(rt_r, ref_off.right);
    assert_eq!(custom_off.left, ref_off.left);
    assert_eq!(custom_off.right, ref_off.right);

    let after_off = factory.eval_calls.load(Ordering::Relaxed);
    let ref_pre = render_track_pre_fader(
        &project,
        &media,
        &NoopPluginFactory,
        &track_id,
        Frame::ZERO,
        frames,
    )?;
    let custom_pre = render_track_pre_fader_with_dsp_backend(
        &project,
        &media,
        &NoopPluginFactory,
        &factory,
        &track_id,
        Frame::ZERO,
        frames,
    )?;
    assert_eq!(factory.build_calls.load(Ordering::Relaxed), 6);
    assert!(factory.eval_calls.load(Ordering::Relaxed) > after_off);
    assert_eq!(custom_pre.left, ref_pre.left);
    assert_eq!(custom_pre.right, ref_pre.right);
    Ok(())
}

#[test]
fn frozen_track_skips_dsp_backend_factory() -> TestResult {
    let (mut project, mut media, track_id) = synth_project()?;
    let stem_id = register_stereo_asset(
        &mut project,
        &mut media,
        "ast-frozen",
        vec![0.25; 128],
        vec![-0.25; 128],
    )?;
    let sr = project.sample_rate;
    let Some(track) = project.tracks.iter_mut().find(|t| t.id == track_id) else {
        panic!("测试轨道缺失");
    };
    track.freeze = Some(TrackFreezeState::new(stem_id, 128, sr, 0));

    let factory = CountingBackendFactory::default();
    let _session =
        PreparedSession::compile_with_dsp_backend(&project, &media, &NoopPluginFactory, &factory)?;
    assert_eq!(
        factory.build_calls.load(Ordering::Relaxed),
        0,
        "冻结轨道不得编译节点组或调用 DSP 后端工厂"
    );
    Ok(())
}
