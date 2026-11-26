use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use aurtrack_core::{AssetId, SampleRate};
use aurtrack_doc::{Project, resolve_media_path};
use aurtrack_dsp::{SampleBank, SampleData};
use aurtrack_media::{DecodedAudio, decode_bytes, decode_file, hash_bytes, resample_stereo};

use crate::EngineError;

/// 已解码并重采样到工程统一 `SampleRate` 的只读立体声媒体仓库。
///
/// 由控制线程在准备期加载并维护；音频线程仅通过 `Arc<DecodedAudio>` / `Arc<SampleData>`
/// 只读访问，不触发磁盘 I/O 或重采样。
#[derive(Debug, Clone)]
pub struct LoadedMediaBank {
    sample_rate: SampleRate,
    assets: BTreeMap<AssetId, Arc<DecodedAudio>>,
    samples: BTreeMap<AssetId, Arc<SampleData>>,
    default_sample: Option<Arc<SampleData>>,
}

impl LoadedMediaBank {
    /// 创建绑定到目标工程采样率的空媒体仓库。
    pub fn new(sample_rate: SampleRate) -> Self {
        Self {
            sample_rate,
            assets: BTreeMap::new(),
            samples: BTreeMap::new(),
            default_sample: None,
        }
    }

    /// 返回仓库统一的目标工程采样率。
    pub const fn sample_rate(&self) -> SampleRate {
        self.sample_rate
    }

    /// 注册已解码立体声音频；若采样率与仓库不一致则自动重采样至工程采样率。
    pub fn insert_decoded(
        &mut self,
        id: AssetId,
        audio: DecodedAudio,
    ) -> Result<Arc<DecodedAudio>, EngineError> {
        let aligned = if audio.sample_rate == self.sample_rate {
            DecodedAudio::new(audio.sample_rate, audio.left, audio.right, audio.hash)?
        } else {
            resample_stereo(&audio, self.sample_rate)?
        };

        if aligned.is_empty() {
            self.samples.remove(&id);
        } else {
            let sample = SampleData::new(
                self.sample_rate,
                aligned.left.clone(),
                aligned.right.clone(),
            )?;
            self.samples.insert(id.clone(), Arc::new(sample));
        }

        let arc = Arc::new(aligned);
        self.assets.insert(id, Arc::clone(&arc));
        Ok(arc)
    }

    /// 直接从内存立体声切片注册素材（自动按需重采样），便于测试与合成素材加载。
    pub fn insert_stereo(
        &mut self,
        id: AssetId,
        source_rate: SampleRate,
        left: Vec<f32>,
        right: Vec<f32>,
    ) -> Result<Arc<DecodedAudio>, EngineError> {
        // 用素材标识与帧数生成轻量确定性摘要，避免大波形无谓重复全量哈希。
        let tag = format!("{}:{}:{}", id.as_str(), source_rate.as_u32(), left.len());
        let decoded = DecodedAudio::new(source_rate, left, right, hash_bytes(tag.as_bytes()))?;
        self.insert_decoded(id, decoded)
    }

    /// 从磁盘文件解码音频并注册到仓库（自动重采样至工程采样率）。
    pub fn load_file(
        &mut self,
        id: AssetId,
        path: impl AsRef<Path>,
    ) -> Result<Arc<DecodedAudio>, EngineError> {
        let decoded = decode_file(path)?;
        self.insert_decoded(id, decoded)
    }

    /// 从内存字节流解码音频并注册到仓库（自动重采样至工程采样率）。
    pub fn load_bytes(
        &mut self,
        id: AssetId,
        bytes: &[u8],
        extension_hint: Option<&str>,
    ) -> Result<Arc<DecodedAudio>, EngineError> {
        let decoded = decode_bytes(bytes, extension_hint)?;
        self.insert_decoded(id, decoded)
    }

    /// 批量加载工程中登记的全部媒体文件到仓库（自动按需重采样）。
    pub fn load_project_media(
        &mut self,
        project: &Project,
        project_dir: impl AsRef<Path>,
    ) -> Result<(), EngineError> {
        if project.sample_rate != self.sample_rate {
            return Err(EngineError::InvalidConfig(format!(
                "媒体仓库采样率（{} Hz）与工程采样率（{} Hz）不一致",
                self.sample_rate.as_u32(),
                project.sample_rate.as_u32()
            )));
        }
        let base_dir = project_dir.as_ref();
        for (asset_id, asset) in &project.assets {
            let full_path = resolve_media_path(base_dir, asset)?;
            self.load_file(asset_id.clone(), full_path)?;
        }
        Ok(())
    }

    /// 指定某个已加载素材作为未绑定 `asset_ref` 的采样节点的默认回退采样。
    pub fn set_default_sample(&mut self, asset_id: &AssetId) -> Result<(), EngineError> {
        let Some(sample) = self.samples.get(asset_id) else {
            return Err(EngineError::MissingAsset(asset_id.clone()));
        };
        self.default_sample = Some(Arc::clone(sample));
        Ok(())
    }

    /// 查询已重采样到工程采样率的解码音频。
    pub fn get(&self, id: &AssetId) -> Option<&Arc<DecodedAudio>> {
        self.assets.get(id)
    }

    /// 查询供 `aurtrack-dsp` 使用的只读采样对象。
    pub fn get_sample(&self, id: &AssetId) -> Option<&Arc<SampleData>> {
        self.samples.get(id)
    }

    /// 判断仓库是否已包含指定素材。
    pub fn contains(&self, id: &AssetId) -> bool {
        self.assets.contains_key(id)
    }

    /// 从仓库移除指定素材并返回旧音频引用。
    pub fn remove(&mut self, id: &AssetId) -> Option<Arc<DecodedAudio>> {
        self.samples.remove(id);
        self.assets.remove(id)
    }

    /// 返回当前已加载素材数量。
    pub fn len(&self) -> usize {
        self.assets.len()
    }

    /// 返回仓库是否为空。
    pub fn is_empty(&self) -> bool {
        self.assets.is_empty()
    }

    /// 零波形拷贝地构造供 `aurtrack-dsp` 节点图编译使用的 `SampleBank`。
    pub fn to_sample_bank(&self) -> SampleBank {
        let mut bank = SampleBank::new();
        for (id, sample) in &self.samples {
            bank.insert_arc(id.clone(), Arc::clone(sample));
        }
        if let Some(default_sample) = &self.default_sample {
            bank.set_default_arc(Arc::clone(default_sample));
        }
        bank
    }

    /// 构造供单个设备槽编译使用的 `SampleBank`；当设备槽指定 `asset_ref` 时将其设为默认采样。
    pub fn to_sample_bank_with_default(
        &self,
        default_asset: Option<&AssetId>,
    ) -> Result<SampleBank, EngineError> {
        let mut bank = self.to_sample_bank();
        if let Some(asset_id) = default_asset {
            let Some(sample) = self.samples.get(asset_id) else {
                return Err(EngineError::MissingAsset(asset_id.clone()));
            };
            bank.set_default_arc(Arc::clone(sample));
        }
        Ok(bank)
    }
}
