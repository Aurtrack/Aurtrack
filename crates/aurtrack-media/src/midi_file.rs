use std::collections::BTreeMap;

use aurtrack_core::{MidiPitch, TICKS_PER_QUARTER, Tempo, Tick, TimeSignature, Velocity};
use midly::num::{u4, u7, u15, u24, u28};
use midly::{
    Format, Header, MetaMessage, MidiMessage, Smf, Timing, Track, TrackEvent, TrackEventKind,
};

use crate::MediaError;

/// 允许解析的单个 MIDI 文件最大字节数（16 MiB），防止畸形大文件耗尽内存。
const MAX_MIDI_FILE_BYTES: usize = 16 * 1024 * 1024;
/// 每分钟微秒数，用于 BPM 与 SMF `SetTempo` 微秒/拍的换算。
const MICROS_PER_MINUTE: f64 = 60_000_000.0;
/// 导出 SMF 时采用的 PPQ，与 `aurtrack-core` 的 `TICKS_PER_QUARTER`（960）一致。
const EXPORT_PPQ: u16 = TICKS_PER_QUARTER as u16;

/// 标准 MIDI 文件中的单个音符（时间已归一化为 960 PPQ `Tick`）。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MidiFileNote {
    pub pitch: MidiPitch,
    pub start_tick: Tick,
    pub duration_tick: Tick,
    pub velocity: Velocity,
}

impl MidiFileNote {
    /// 构造一个 MIDI 文件音符。
    pub const fn new(
        pitch: MidiPitch,
        start_tick: Tick,
        duration_tick: Tick,
        velocity: Velocity,
    ) -> Self {
        Self {
            pitch,
            start_tick,
            duration_tick,
            velocity,
        }
    }
}

/// 标准 MIDI 文件中的单个音符轨道。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct MidiFileTrack {
    pub name: String,
    pub notes: Vec<MidiFileNote>,
}

impl MidiFileTrack {
    /// 构造一个 MIDI 文件轨道。
    pub fn new(name: impl Into<String>, notes: Vec<MidiFileNote>) -> Self {
        Self {
            name: name.into(),
            notes,
        }
    }
}

/// 从标准 MIDI 文件（SMF Format 0 / 1）导入后的结果。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct ImportedMidiFile {
    pub tempo_bpm: Option<f64>,
    pub time_signature: Option<TimeSignature>,
    pub source_ppq: u16,
    pub tracks: Vec<MidiFileTrack>,
}

#[derive(Default)]
struct GlobalMeta {
    tempo_bpm: Option<f64>,
    time_sig: Option<TimeSignature>,
}

/// 从内存字节解析标准 MIDI 文件（仅支持 SMF Format 0 / 1 与 PPQ 节拍计时）。
pub fn import_midi_bytes(bytes: &[u8]) -> Result<ImportedMidiFile, MediaError> {
    if bytes.is_empty() {
        return Err(midi_err("MIDI 文件数据为空"));
    }
    if bytes.len() > MAX_MIDI_FILE_BYTES {
        let msg = format!(
            "MIDI 文件过大（{} 字节），超过上限 {MAX_MIDI_FILE_BYTES} 字节",
            bytes.len()
        );
        return Err(MediaError::Midi(msg));
    }

    let smf =
        Smf::parse(bytes).map_err(|e| MediaError::Midi(format!("解析标准 MIDI 文件失败：{e}")))?;
    if matches!(smf.header.format, Format::Sequential) {
        return Err(midi_err(
            "不支持 SMF Format 2（顺序多轨）MIDI 文件，仅支持 Format 0 与 1",
        ));
    }
    let source_ppq = match smf.header.timing {
        Timing::Metrical(ppq) => ppq.as_int(),
        Timing::Timecode(..) => {
            return Err(midi_err(
                "不支持 SMPTE 时间码计时的 MIDI 文件，仅支持 PPQ 节拍计时",
            ));
        },
    };
    if source_ppq == 0 {
        return Err(midi_err("MIDI 文件头的 PPQ（每四分音符刻数）不能为 0"));
    }

    let mut meta = GlobalMeta::default();
    let mut tracks = Vec::new();
    for raw_track in &smf.tracks {
        if let Some(track) = parse_track(raw_track, source_ppq, tracks.len() + 1, &mut meta)? {
            tracks.push(track);
        }
    }

    Ok(ImportedMidiFile {
        tempo_bpm: meta.tempo_bpm,
        time_signature: meta.time_sig,
        source_ppq,
        tracks,
    })
}

/// 将轨道列表导出为 960 PPQ 的标准 MIDI 文件字节（SMF Format 1）。
pub fn export_midi_bytes(
    tracks: &[MidiFileTrack],
    tempo: Tempo,
    time_sig: TimeSignature,
) -> Result<Vec<u8>, MediaError> {
    if tracks.len() >= usize::from(u16::MAX) {
        return Err(MediaError::Midi(format!(
            "MIDI 轨道数量 {} 超过 SMF 上限",
            tracks.len()
        )));
    }

    let header = Header::new(Format::Parallel, Timing::Metrical(u15::new(EXPORT_PPQ)));
    let mut smf = Smf::new(header);
    smf.tracks.push(build_meta_track(tempo, time_sig)?);
    for track in tracks {
        smf.tracks.push(build_note_track(track)?);
    }

    let mut buf = Vec::new();
    smf.write_std(&mut buf)
        .map_err(|e| MediaError::Midi(format!("编码标准 MIDI 文件失败：{e}")))?;
    Ok(buf)
}

fn parse_track(
    raw_track: &Track<'_>,
    ppq: u16,
    fallback_index: usize,
    meta: &mut GlobalMeta,
) -> Result<Option<MidiFileTrack>, MediaError> {
    let mut src_tick = 0_u64;
    let mut track_name: Option<String> = None;
    let mut active: BTreeMap<(u8, u8), (u64, Velocity)> = BTreeMap::new();
    let mut notes = Vec::new();
    let mut finish =
        |key: u8, start_src: u64, end_src: u64, vel: Velocity| -> Result<(), MediaError> {
            let start = rescale_tick(start_src, ppq)?;
            let end = rescale_tick(end_src, ppq)?;
            let dur = Tick(end.as_i64().saturating_sub(start.as_i64()).max(1));
            notes.push(MidiFileNote::new(MidiPitch::new(key)?, start, dur, vel));
            Ok(())
        };

    for event in raw_track {
        src_tick = src_tick
            .checked_add(u64::from(event.delta.as_int()))
            .ok_or_else(|| midi_err("MIDI 轨道累计时间刻溢出"))?;
        match event.kind {
            TrackEventKind::Meta(msg) => apply_meta(msg, meta, &mut track_name),
            TrackEventKind::Midi { channel, message } => {
                let ch = channel.as_int();
                match message {
                    MidiMessage::NoteOn { key, vel } if vel.as_int() > 0 => {
                        let k = key.as_int();
                        let v = Velocity::new(f32::from(vel.as_int()) / 127.0);
                        if let Some((prev_start, prev_vel)) = active.insert((ch, k), (src_tick, v))
                        {
                            finish(k, prev_start, src_tick, prev_vel)?;
                        }
                    },
                    MidiMessage::NoteOn { key, .. } | MidiMessage::NoteOff { key, .. } => {
                        let k = key.as_int();
                        if let Some((prev_start, prev_vel)) = active.remove(&(ch, k)) {
                            finish(k, prev_start, src_tick, prev_vel)?;
                        }
                    },
                    _ => {},
                }
            },
            _ => {},
        }
    }

    // 在轨道末尾收尾仍按住的音符，保证不丢失音符且时值至少为 1 tick。
    for ((_, key), (start_src, vel)) in active {
        finish(key, start_src, src_tick, vel)?;
    }
    if notes.is_empty() {
        return Ok(None);
    }
    notes.sort_by_key(|note| (note.start_tick, note.pitch.as_u8()));
    let name = track_name.unwrap_or_else(|| format!("MIDI 轨道 {fallback_index}"));
    Ok(Some(MidiFileTrack::new(name, notes)))
}

fn apply_meta(msg: MetaMessage<'_>, meta: &mut GlobalMeta, track_name: &mut Option<String>) {
    match msg {
        MetaMessage::Tempo(us_per_beat) => {
            let us = us_per_beat.as_int();
            if meta.tempo_bpm.is_none() && us > 0 {
                let bpm = (MICROS_PER_MINUTE / f64::from(us)).clamp(Tempo::MIN_BPM, Tempo::MAX_BPM);
                meta.tempo_bpm = Some(bpm);
            }
        },
        MetaMessage::TimeSignature(num, den_pow, _, _) if meta.time_sig.is_none() => {
            meta.time_sig = 1_u8
                .checked_shl(u32::from(den_pow))
                .and_then(|denom| TimeSignature::new(num, denom).ok());
        },
        MetaMessage::TrackName(raw) if track_name.is_none() => {
            let trimmed = String::from_utf8_lossy(raw).trim().to_owned();
            if !trimmed.is_empty() {
                *track_name = Some(trimmed);
            }
        },
        _ => {},
    }
}

fn rescale_tick(src_tick: u64, source_ppq: u16) -> Result<Tick, MediaError> {
    let ppq = u128::from(source_ppq);
    let scaled = (u128::from(src_tick) * (TICKS_PER_QUARTER as u128) + ppq / 2) / ppq;
    let tick = i64::try_from(scaled).map_err(|_| midi_err("MIDI 事件时间刻超出有效范围"))?;
    Ok(Tick(tick))
}

fn build_meta_track(tempo: Tempo, time_sig: TimeSignature) -> Result<Track<'static>, MediaError> {
    let bpm = tempo.as_f64();
    if !bpm.is_finite() || bpm <= 0.0 {
        return Err(MediaError::Midi(format!("MIDI 导出速度不合法：{bpm}")));
    }
    let sig = TimeSignature::new(time_sig.numerator, time_sig.denominator)?;
    let den_pow = sig.denominator.trailing_zeros() as u8;
    let max_us = f64::from(u24::max_value().as_int());
    let us = u24::new((MICROS_PER_MINUTE / bpm).round().clamp(1.0, max_us) as u32);
    // 标准值：每拍 24 个 MIDI Clock，每 MIDI 四分音符 8 个 32 分音符。
    let meter = MetaMessage::TimeSignature(sig.numerator, den_pow, 24, 8);
    Ok(vec![
        meta_event(MetaMessage::Tempo(us)),
        meta_event(meter),
        meta_event(MetaMessage::EndOfTrack),
    ])
}

fn build_note_track(track: &MidiFileTrack) -> Result<Track<'_>, MediaError> {
    let mut scheduled: Vec<(u64, bool, u7, u7)> = Vec::with_capacity(track.notes.len() * 2);
    for note in &track.notes {
        let key = u7::new(MidiPitch::new(note.pitch.as_u8())?.as_u8());
        let start = u64::try_from(note.start_tick.as_i64())
            .map_err(|_| midi_err("MIDI 音符起始刻不能为负数"))?;
        let dur = note.duration_tick.as_i64().max(1) as u64;
        let end = start
            .checked_add(dur)
            .ok_or_else(|| midi_err("MIDI 音符结束刻溢出"))?;
        let vel = u7::new(((note.velocity.as_f32() * 127.0).round() as i32).clamp(1, 127) as u8);
        scheduled.push((start, true, key, vel));
        scheduled.push((end, false, key, u7::new(0)));
    }

    // 同一刻优先发出 NoteOff（false < true），确保相邻同音高音符平滑衔接。
    scheduled.sort_by_key(|ev| (ev.0, ev.1));

    let channel = u4::new(0);
    let max_delta = u64::from(u28::max_value().as_int());
    let mut events = Vec::with_capacity(scheduled.len() + 2);
    events.push(meta_event(MetaMessage::TrackName(track.name.as_bytes())));
    let mut prev_tick = 0_u64;
    for (tick, on, key, vel) in scheduled {
        let diff = tick - prev_tick;
        if diff > max_delta {
            return Err(midi_err("相邻 MIDI 事件的时间间隔超过 SMF 28 位上限"));
        }
        prev_tick = tick;
        let message = if on {
            MidiMessage::NoteOn { key, vel }
        } else {
            MidiMessage::NoteOff { key, vel }
        };
        events.push(TrackEvent {
            delta: u28::new(diff as u32),
            kind: TrackEventKind::Midi { channel, message },
        });
    }
    events.push(meta_event(MetaMessage::EndOfTrack));
    Ok(events)
}

fn meta_event(meta: MetaMessage<'_>) -> TrackEvent<'_> {
    TrackEvent {
        delta: u28::new(0),
        kind: TrackEventKind::Meta(meta),
    }
}

fn midi_err(msg: &str) -> MediaError {
    MediaError::Midi(msg.to_owned())
}

#[cfg(test)]
#[path = "midi_file_tests.rs"]
mod tests;
