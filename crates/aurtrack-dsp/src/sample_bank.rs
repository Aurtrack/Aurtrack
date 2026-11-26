use std::collections::BTreeMap;
use std::sync::Arc;

use aurtrack_core::{AssetId, SampleRate};

use crate::DspError;

/// 只读内存立体声采样波形，由控制线程在准备期绑定到 `buffer.sample` 节点。
///
/// 音频线程仅通过 `Arc<SampleData>` 只读访问并进行无分配线性插值。
#[non_exhaustive]
#[derive(Debug, Clone, PartialEq)]
pub struct SampleData {
    pub sample_rate: SampleRate,
    pub left: Vec<f32>,
    pub right: Vec<f32>,
    pub loop_enabled: bool,
    pub loop_start: usize,
    pub loop_end: Option<usize>,
}

impl SampleData {
    /// 构造立体声采样数据，校验非空且左右声道帧数一致。
    pub fn new(sample_rate: SampleRate, left: Vec<f32>, right: Vec<f32>) -> Result<Self, DspError> {
        if left.is_empty() {
            return Err(DspError::InvalidSampleData {
                reason: "采样波形不能为空".to_owned(),
            });
        }
        if left.len() != right.len() {
            return Err(DspError::InvalidSampleData {
                reason: format!(
                    "左右声道帧数不一致：左 {} 帧，右 {} 帧",
                    left.len(),
                    right.len()
                ),
            });
        }
        Ok(Self {
            sample_rate,
            left,
            right,
            loop_enabled: false,
            loop_start: 0,
            loop_end: None,
        })
    }

    /// 由单声道采样复制生成立体声采样数据。
    pub fn from_mono(sample_rate: SampleRate, mono: Vec<f32>) -> Result<Self, DspError> {
        let right = mono.clone();
        Self::new(sample_rate, mono, right)
    }

    /// 启用或关闭整段采样循环播放。
    #[must_use]
    pub const fn with_loop(mut self, enabled: bool) -> Self {
        self.loop_enabled = enabled;
        self
    }

    /// 配置循环区间 `[start, end)` 并启用循环播放；越界参数会被安全钳制到有效帧范围。
    #[must_use]
    pub fn with_loop_range(mut self, start: usize, end: usize) -> Self {
        let total = self.left.len();
        if total == 0 {
            return self;
        }
        let clamped_end = end.clamp(1, total);
        let clamped_start = start.min(clamped_end.saturating_sub(1));
        self.loop_enabled = true;
        self.loop_start = clamped_start;
        self.loop_end = Some(clamped_end);
        self
    }

    /// 返回采样总帧数。
    pub fn frames(&self) -> usize {
        self.left.len()
    }

    /// 返回规范化后的有效循环区间 `(start, end)`，确保 `start < end <= frames`。
    #[inline]
    pub(crate) fn effective_loop_bounds(&self) -> (usize, usize) {
        let total = self.left.len();
        if total == 0 {
            return (0, 0);
        }
        let end = self.loop_end.unwrap_or(total).clamp(1, total);
        let start = self.loop_start.min(end.saturating_sub(1));
        (start, end)
    }

    /// 在指定浮点播放位置执行只读线性插值；单次模式越过末尾时返回 `None`。
    #[inline]
    pub(crate) fn read_interpolated(&self, playhead: f64) -> Option<(f32, f32)> {
        let total = self.left.len();
        if total == 0 || !playhead.is_finite() || playhead < 0.0 {
            return None;
        }

        if self.loop_enabled {
            let (loop_start, loop_end) = self.effective_loop_bounds();
            let loop_len = loop_end.saturating_sub(loop_start);
            if loop_len == 0 {
                return None;
            }
            let pos = if playhead < loop_end as f64 {
                playhead
            } else {
                let offset = (playhead - loop_start as f64).rem_euclid(loop_len as f64);
                loop_start as f64 + offset
            };
            let base = (pos.floor() as usize).min(total - 1);
            let next = if base + 1 >= loop_end {
                loop_start
            } else {
                base + 1
            };
            let frac = (pos - pos.floor()) as f32;
            return Some(lerp_stereo(self, base, next, frac));
        }

        if playhead >= total as f64 {
            return None;
        }
        let base = (playhead.floor() as usize).min(total - 1);
        let next = (base + 1).min(total - 1);
        let frac = (playhead - playhead.floor()) as f32;
        Some(lerp_stereo(self, base, next, frac))
    }
}

#[inline]
fn lerp_stereo(sample: &SampleData, idx0: usize, idx1: usize, frac: f32) -> (f32, f32) {
    let l0 = sample.left[idx0];
    let l1 = sample.left[idx1];
    let r0 = sample.right[idx0];
    let r1 = sample.right[idx1];
    let left = l0 + (l1 - l0) * frac;
    let right = r0 + (r1 - r0) * frac;
    (
        if left.is_finite() { left } else { 0.0 },
        if right.is_finite() { right } else { 0.0 },
    )
}

/// 采样资源仓库：按 `AssetId` 索引只读 `Arc<SampleData>`，在编译期绑定到采样节点。
#[derive(Debug, Clone, Default)]
pub struct SampleBank {
    assets: BTreeMap<AssetId, Arc<SampleData>>,
    default_sample: Option<Arc<SampleData>>,
}

impl SampleBank {
    pub fn new() -> Self {
        Self::default()
    }

    /// 注册采样资源；若同一 `AssetId` 已存在则返回旧值。
    pub fn insert(&mut self, id: AssetId, data: SampleData) -> Option<Arc<SampleData>> {
        self.assets.insert(id, Arc::new(data))
    }

    /// 直接以共享 `Arc<SampleData>` 注册采样资源，避免重复拷贝波形内存。
    pub fn insert_arc(&mut self, id: AssetId, data: Arc<SampleData>) -> Option<Arc<SampleData>> {
        self.assets.insert(id, data)
    }

    /// 配置默认回退采样，供未填写 `asset_ref` 的 `buffer.sample` 预设节点绑定。
    pub fn set_default(&mut self, data: SampleData) {
        self.default_sample = Some(Arc::new(data));
    }

    /// 直接以 `Arc<SampleData>` 配置默认回退采样。
    pub fn set_default_arc(&mut self, data: Arc<SampleData>) {
        self.default_sample = Some(data);
    }

    pub fn get(&self, id: &AssetId) -> Option<&Arc<SampleData>> {
        self.assets.get(id)
    }

    pub fn default_sample(&self) -> Option<&Arc<SampleData>> {
        self.default_sample.as_ref()
    }

    pub fn len(&self) -> usize {
        self.assets.len()
    }

    pub fn is_empty(&self) -> bool {
        self.assets.is_empty() && self.default_sample.is_none()
    }
}
