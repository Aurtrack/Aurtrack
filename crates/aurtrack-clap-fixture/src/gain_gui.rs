//! 职责：
//! - 为 `dev.aurtrack.fixture.gain` 提供纯安全的无界面 `PluginGuiImpl` 实现，供跨平台无头 CI
//!   验证 CLAP GUI 完整生命周期，不依赖任何窗口系统句柄解引用。

use std::cell::Cell;

use clack_extensions::gui::{
    AspectRatioStrategy, GuiApiType, GuiConfiguration, GuiResizeHints, GuiSize, PluginGuiImpl,
    Window,
};
use clack_plugin::plugin::PluginError;

use crate::gain::GainMainThread;

const DEFAULT_GUI_WIDTH: u32 = 420;
const DEFAULT_GUI_HEIGHT: u32 = 260;
const MIN_GUI_WIDTH: u32 = 200;
const MAX_GUI_WIDTH: u32 = 1600;
const MIN_GUI_HEIGHT: u32 = 120;
const MAX_GUI_HEIGHT: u32 = 1200;
const DEFAULT_GUI_SCALE: f64 = 1.0;

#[inline]
fn clamp_gui_size(size: GuiSize) -> GuiSize {
    GuiSize {
        width: size.width.clamp(MIN_GUI_WIDTH, MAX_GUI_WIDTH),
        height: size.height.clamp(MIN_GUI_HEIGHT, MAX_GUI_HEIGHT),
    }
}

/// 增益夹具无界面 GUI 的状态快照。
#[derive(Clone, Copy, Debug)]
struct GainGuiState {
    gui_created: bool,
    width: u32,
    height: u32,
    #[allow(dead_code)] // 记录缩放比例以完整模拟生命周期并在单元测试中断言。
    scale: f64,
    #[allow(dead_code)] // 记录显隐状态以完整模拟生命周期并在单元测试中断言。
    shown: bool,
    #[allow(dead_code)] // 记录宿主父窗口绑定状态以完整模拟生命周期并在单元测试中断言。
    parent_set: bool,
}

impl GainGuiState {
    const fn new() -> Self {
        Self {
            gui_created: false,
            width: DEFAULT_GUI_WIDTH,
            height: DEFAULT_GUI_HEIGHT,
            scale: DEFAULT_GUI_SCALE,
            shown: false,
            parent_set: false,
        }
    }
}

/// 挂接在 `GainMainThread` 上的无界面 GUI 状态容器。
///
/// `clack-extensions 0.2` 的 `PluginGuiImpl` 回调统一接收 `&self`，因此通过 `Cell` 在主线程内
/// 安全更新 `Copy` 状态，避免任何 `unsafe` 或借用 panic。
#[derive(Debug)]
pub(crate) struct GainGui {
    state: Cell<GainGuiState>,
}

impl GainGui {
    pub(crate) const fn new() -> Self {
        Self {
            state: Cell::new(GainGuiState::new()),
        }
    }

    #[inline]
    fn get(&self) -> GainGuiState {
        self.state.get()
    }

    #[inline]
    fn update(&self, mutate: impl FnOnce(&mut GainGuiState)) {
        let mut state = self.state.get();
        mutate(&mut state);
        self.state.set(state);
    }
}

impl PluginGuiImpl for GainMainThread<'_> {
    fn is_api_supported(&self, configuration: GuiConfiguration<'_>) -> bool {
        !configuration.is_floating
            && (configuration.api_type == GuiApiType::WIN32
                || configuration.api_type == GuiApiType::COCOA
                || configuration.api_type == GuiApiType::X11
                || configuration.api_type == GuiApiType::WAYLAND)
    }

    fn get_preferred_api(&self) -> Option<GuiConfiguration<'_>> {
        Some(GuiConfiguration {
            api_type: GuiApiType::default_for_current_platform().unwrap_or(GuiApiType::X11),
            is_floating: false,
        })
    }

    fn create(&self, configuration: GuiConfiguration<'_>) -> Result<(), PluginError> {
        if !self.is_api_supported(configuration) {
            return Err(PluginError::Message("不支持的 GUI API 或窗口模式"));
        }
        self.gui.state.set(GainGuiState {
            gui_created: true,
            width: DEFAULT_GUI_WIDTH,
            height: DEFAULT_GUI_HEIGHT,
            scale: DEFAULT_GUI_SCALE,
            shown: false,
            parent_set: false,
        });
        Ok(())
    }

    fn destroy(&self) {
        self.gui.update(|state| {
            state.gui_created = false;
            state.shown = false;
            state.parent_set = false;
        });
    }

    fn set_scale(&self, scale: f64) -> Result<(), PluginError> {
        if !scale.is_finite() || scale <= 0.0 {
            return Err(PluginError::Message("GUI 缩放比例必须为有限正数"));
        }
        self.gui.update(|state| state.scale = scale);
        Ok(())
    }

    fn get_size(&self) -> Option<GuiSize> {
        let state = self.gui.get();
        state.gui_created.then_some(GuiSize {
            width: state.width,
            height: state.height,
        })
    }

    fn can_resize(&self) -> bool {
        true
    }

    fn get_resize_hints(&self) -> Option<GuiResizeHints> {
        Some(GuiResizeHints {
            can_resize_horizontally: true,
            can_resize_vertically: true,
            strategy: AspectRatioStrategy::Disregard,
        })
    }

    fn adjust_size(&self, size: GuiSize) -> Option<GuiSize> {
        Some(clamp_gui_size(size))
    }

    fn set_size(&self, size: GuiSize) -> Result<(), PluginError> {
        let clamped = clamp_gui_size(size);
        self.gui.update(|state| {
            state.width = clamped.width;
            state.height = clamped.height;
        });
        Ok(())
    }

    fn set_parent(&self, _window: Window<'_, '_>) -> Result<(), PluginError> {
        // 无界面夹具绝不解引用宿主窗口句柄，确保无头测试环境安全。
        self.gui.update(|state| state.parent_set = true);
        Ok(())
    }

    fn set_transient(&self, _window: Window<'_, '_>) -> Result<(), PluginError> {
        Ok(())
    }

    fn suggest_title(&self, _title: &str) {}

    fn show(&self) -> Result<(), PluginError> {
        if !self.gui.get().gui_created {
            return Err(PluginError::Message("GUI 未创建"));
        }
        self.gui.update(|state| state.shown = true);
        Ok(())
    }

    fn hide(&self) -> Result<(), PluginError> {
        self.gui.update(|state| state.shown = false);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::ptr;

    use super::*;
    use crate::gain::GainShared;

    fn embedded(api_type: GuiApiType<'_>) -> GuiConfiguration<'_> {
        GuiConfiguration {
            api_type,
            is_floating: false,
        }
    }

    #[test]
    fn api_support_and_preferred_api() {
        let shared = GainShared::new();
        let main = GainMainThread::new(&shared);

        for api in [
            GuiApiType::WIN32,
            GuiApiType::COCOA,
            GuiApiType::X11,
            GuiApiType::WAYLAND,
        ] {
            assert!(main.is_api_supported(embedded(api)));
            assert!(!main.is_api_supported(GuiConfiguration {
                api_type: api,
                is_floating: true,
            }));
        }

        let custom = GuiApiType(c"custom-api");
        assert!(!main.is_api_supported(embedded(custom)));

        let Some(preferred) = main.get_preferred_api() else {
            panic!("应返回首选 GUI 配置");
        };
        assert_eq!(
            preferred,
            embedded(GuiApiType::default_for_current_platform().unwrap_or(GuiApiType::X11))
        );
        assert!(main.is_api_supported(preferred));
    }

    #[test]
    fn full_headless_gui_lifecycle() {
        let shared = GainShared::new();
        let main = GainMainThread::new(&shared);

        assert_eq!(main.get_size(), None);
        assert!(main.show().is_err());
        assert!(
            main.create(GuiConfiguration {
                api_type: GuiApiType::WIN32,
                is_floating: true,
            })
            .is_err()
        );
        assert!(!main.gui.get().gui_created);

        assert!(main.create(embedded(GuiApiType::X11)).is_ok());
        assert_eq!(
            main.get_size(),
            Some(GuiSize {
                width: DEFAULT_GUI_WIDTH,
                height: DEFAULT_GUI_HEIGHT,
            })
        );
        assert!(main.can_resize());
        assert_eq!(
            main.get_resize_hints(),
            Some(GuiResizeHints {
                can_resize_horizontally: true,
                can_resize_vertically: true,
                strategy: AspectRatioStrategy::Disregard,
            })
        );

        for invalid in [0.0, -0.5, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert!(main.set_scale(invalid).is_err());
        }
        assert!(main.set_scale(1.5).is_ok());
        assert!((main.gui.get().scale - 1.5).abs() < f64::EPSILON);

        assert_eq!(
            main.adjust_size(GuiSize {
                width: 10,
                height: 5000,
            }),
            Some(GuiSize {
                width: MIN_GUI_WIDTH,
                height: MAX_GUI_HEIGHT,
            })
        );
        assert!(
            main.set_size(GuiSize {
                width: 3000,
                height: 50,
            })
            .is_ok()
        );
        assert_eq!(
            main.get_size(),
            Some(GuiSize {
                width: MAX_GUI_WIDTH,
                height: MIN_GUI_HEIGHT,
            })
        );

        let dummy_window = Window::from_generic_ptr(GuiApiType::X11, ptr::null_mut());
        assert!(main.set_parent(dummy_window).is_ok());
        assert!(main.gui.get().parent_set);
        assert!(main.set_transient(dummy_window).is_ok());
        main.suggest_title("Aurtrack Gain");

        assert!(main.show().is_ok());
        assert!(main.gui.get().shown);
        assert!(main.hide().is_ok());
        assert!(!main.gui.get().shown);

        assert!(main.show().is_ok());
        main.destroy();
        let after_destroy = main.gui.get();
        assert!(!after_destroy.gui_created);
        assert!(!after_destroy.shown);
        assert!(!after_destroy.parent_set);
        assert_eq!(main.get_size(), None);
        assert!(main.show().is_err());
    }
}
