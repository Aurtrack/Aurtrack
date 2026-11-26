use aurtrack_core::{StereoSlice, StereoSliceMut};

/// 立体声零分配延迟补偿环缓冲（用于全图 PDC 延迟对齐）。
///
/// 所有内存均在控制线程构造期一次性预分配；音频线程仅执行 O(frames) 顺序读写。
#[derive(Debug, Clone)]
pub struct PdcDelayLine {
    delay_frames: usize,
    left: Vec<f32>,
    right: Vec<f32>,
    write_pos: usize,
}

impl PdcDelayLine {
    /// 构造指定帧数的立体声延迟补偿线；`delay_frames == 0` 时不分配堆内存并直通。
    pub fn new(delay_frames: usize) -> Self {
        if delay_frames == 0 {
            return Self {
                delay_frames: 0,
                left: Vec::new(),
                right: Vec::new(),
                write_pos: 0,
            };
        }
        Self {
            delay_frames,
            left: vec![0.0; delay_frames],
            right: vec![0.0; delay_frames],
            write_pos: 0,
        }
    }

    /// 返回当前补偿延迟帧数。
    pub const fn delay_frames(&self) -> usize {
        self.delay_frames
    }

    /// 清零延迟线内部样本并复位写指针（零堆分配）。
    pub fn reset(&mut self) {
        self.left.fill(0.0);
        self.right.fill(0.0);
        self.write_pos = 0;
    }

    /// 就地处理立体声块；0 帧延迟时直接返回，全程零分配、无取模除法。
    pub fn process_block(&mut self, mut block: StereoSliceMut<'_>) {
        let delay = self.delay_frames;
        if delay == 0 {
            return;
        }
        let frames = block.frames();
        let (out_left, out_right) = block.channels_mut();
        let mut pos = self.write_pos;
        for idx in 0..frames {
            let in_l = out_left[idx];
            let in_r = out_right[idx];
            out_left[idx] = self.left[pos];
            out_right[idx] = self.right[pos];
            self.left[pos] = in_l;
            self.right[pos] = in_r;
            pos += 1;
            if pos >= delay {
                pos = 0;
            }
        }
        self.write_pos = pos;
    }

    /// 将输入立体声块延迟后写入输出立体声块；0 帧延迟时直接拷贝。
    pub fn process_from(&mut self, input: StereoSlice<'_>, mut output: StereoSliceMut<'_>) {
        let frames = input.frames().min(output.frames());
        let delay = self.delay_frames;
        if delay == 0 {
            output.copy_from(input);
            return;
        }
        let in_left = input.left();
        let in_right = input.right();
        let (out_left, out_right) = output.channels_mut();
        let mut pos = self.write_pos;
        for idx in 0..frames {
            out_left[idx] = self.left[pos];
            out_right[idx] = self.right[pos];
            self.left[pos] = in_left[idx];
            self.right[pos] = in_right[idx];
            pos += 1;
            if pos >= delay {
                pos = 0;
            }
        }
        self.write_pos = pos;
    }
}
