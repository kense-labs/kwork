//! Flexible Visual Studio-style multi-zone docking layout engine for KDE.
//!
//! Supports moving any IDE tool window freely across Left / Right / Bottom dock zones,
//! applying one-click layout presets (Default, Visual Studio, Dual-Side, Zen),
//! persisting per-zone sizes/visibility/active tabs, and popping tool windows out
//! into floating secondary OS windows.

use serde::{Deserialize, Serialize};

use crate::ui_primitives::UiLocale;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeToolWindowId {
    Explorer,
    Search,
    Navigation,
    Changes,
    Problems,
    Output,
    Terminal,
    Debug,
    Tests,
    Profiler,
    ProjectProperties,
    Database,
    VisualDesigner,
    Plugins,
}

impl IdeToolWindowId {
    pub const ALL: [Self; 14] = [
        Self::Explorer,
        Self::Search,
        Self::Navigation,
        Self::Changes,
        Self::Problems,
        Self::Output,
        Self::Terminal,
        Self::Debug,
        Self::Tests,
        Self::Profiler,
        Self::ProjectProperties,
        Self::Database,
        Self::VisualDesigner,
        Self::Plugins,
    ];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Explorer => loc.pick("资源管理器", "Solution Explorer"),
            Self::Search => loc.pick("全局搜索", "Search & Replace"),
            Self::Navigation => loc.pick("大纲与层级", "Outline & Hierarchy"),
            Self::Changes => loc.pick("Git 变更", "Git Changes"),
            Self::Problems => loc.pick("错误列表", "Error List"),
            Self::Output => loc.pick("构建输出", "Output"),
            Self::Terminal => loc.pick("终端", "Terminal"),
            Self::Debug => loc.pick("调试器", "Debugger"),
            Self::Tests => loc.pick("测试资源管理器", "Test Explorer"),
            Self::Profiler => loc.pick("性能分析", "Profiler"),
            Self::ProjectProperties => loc.pick("项目属性与依赖", "Project & Packages"),
            Self::Database => loc.pick("数据库浏览器", "Database Explorer"),
            Self::VisualDesigner => loc.pick("可视化设计器", "Visual Designer"),
            Self::Plugins => loc.pick("扩展插件", "Extensions"),
        }
    }

    pub fn short_label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Explorer => loc.pick("文件", "Files"),
            Self::Search => loc.pick("搜索", "Search"),
            Self::Navigation => loc.pick("大纲", "Outline"),
            Self::Changes => "Git",
            Self::Problems => loc.pick("错误", "Errors"),
            Self::Output => loc.pick("输出", "Output"),
            Self::Terminal => loc.pick("终端", "Terminal"),
            Self::Debug => loc.pick("调试", "Debug"),
            Self::Tests => loc.pick("测试", "Tests"),
            Self::Profiler => loc.pick("性能", "Profiler"),
            Self::ProjectProperties => loc.pick("属性", "Project"),
            Self::Database => loc.pick("数据库", "DB"),
            Self::VisualDesigner => loc.pick("设计器", "Design"),
            Self::Plugins => loc.pick("插件", "Plugins"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DockZone {
    Left,
    Right,
    Bottom,
}

impl DockZone {
    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::Left => loc.pick("左侧停靠栏", "Left Dock"),
            Self::Right => loc.pick("右侧停靠栏", "Right Dock"),
            Self::Bottom => loc.pick("底部停靠栏", "Bottom Dock"),
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeLayoutPreset {
    #[default]
    ModernDefault,
    VisualStudio,
    DualSide,
    ZenFocus,
}

impl IdeLayoutPreset {
    pub const ALL: [Self; 4] = [
        Self::ModernDefault,
        Self::VisualStudio,
        Self::DualSide,
        Self::ZenFocus,
    ];

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::ModernDefault => loc.pick("现代默认布局", "Modern Default"),
            Self::VisualStudio => loc.pick("Visual Studio 布局", "Visual Studio"),
            Self::DualSide => loc.pick("双侧高效布局", "Dual-Side Focus"),
            Self::ZenFocus => loc.pick("禅意全屏编码", "Zen Focus"),
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::ModernDefault => Self::VisualStudio,
            Self::VisualStudio => Self::DualSide,
            Self::DualSide => Self::ZenFocus,
            Self::ZenFocus => Self::ModernDefault,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct IdeDockLayout {
    pub preset: IdeLayoutPreset,
    pub left_panels: Vec<IdeToolWindowId>,
    pub right_panels: Vec<IdeToolWindowId>,
    pub bottom_panels: Vec<IdeToolWindowId>,
    pub left_active: Option<IdeToolWindowId>,
    pub right_active: Option<IdeToolWindowId>,
    pub bottom_active: Option<IdeToolWindowId>,
    pub left_open: bool,
    pub right_open: bool,
    pub bottom_open: bool,
    pub right_width: f32,
}

impl Default for IdeDockLayout {
    fn default() -> Self {
        Self::from_preset(IdeLayoutPreset::ModernDefault)
    }
}

impl IdeDockLayout {
    pub fn from_preset(preset: IdeLayoutPreset) -> Self {
        match preset {
            IdeLayoutPreset::ModernDefault => Self {
                preset,
                left_panels: vec![
                    IdeToolWindowId::Explorer,
                    IdeToolWindowId::Search,
                    IdeToolWindowId::Navigation,
                    IdeToolWindowId::Plugins,
                ],
                right_panels: vec![
                    IdeToolWindowId::ProjectProperties,
                    IdeToolWindowId::VisualDesigner,
                    IdeToolWindowId::Profiler,
                    IdeToolWindowId::Database,
                ],
                bottom_panels: vec![
                    IdeToolWindowId::Problems,
                    IdeToolWindowId::Output,
                    IdeToolWindowId::Terminal,
                    IdeToolWindowId::Debug,
                    IdeToolWindowId::Tests,
                ],
                left_active: Some(IdeToolWindowId::Explorer),
                right_active: Some(IdeToolWindowId::ProjectProperties),
                bottom_active: Some(IdeToolWindowId::Terminal),
                left_open: true,
                right_open: false,
                bottom_open: false,
                right_width: 310.0,
            },
            IdeLayoutPreset::VisualStudio => Self {
                preset,
                left_panels: vec![
                    IdeToolWindowId::Navigation,
                    IdeToolWindowId::Search,
                    IdeToolWindowId::Plugins,
                ],
                right_panels: vec![
                    IdeToolWindowId::Explorer,
                    IdeToolWindowId::ProjectProperties,
                    IdeToolWindowId::VisualDesigner,
                    IdeToolWindowId::Profiler,
                    IdeToolWindowId::Database,
                ],
                bottom_panels: vec![
                    IdeToolWindowId::Problems,
                    IdeToolWindowId::Output,
                    IdeToolWindowId::Debug,
                    IdeToolWindowId::Tests,
                    IdeToolWindowId::Terminal,
                ],
                left_active: Some(IdeToolWindowId::Navigation),
                right_active: Some(IdeToolWindowId::Explorer),
                bottom_active: Some(IdeToolWindowId::Problems),
                left_open: false,
                right_open: true,
                bottom_open: true,
                right_width: 300.0,
            },
            IdeLayoutPreset::DualSide => Self {
                preset,
                left_panels: vec![
                    IdeToolWindowId::Explorer,
                    IdeToolWindowId::Search,
                    IdeToolWindowId::Plugins,
                ],
                right_panels: vec![
                    IdeToolWindowId::Navigation,
                    IdeToolWindowId::Debug,
                    IdeToolWindowId::ProjectProperties,
                    IdeToolWindowId::VisualDesigner,
                    IdeToolWindowId::Profiler,
                    IdeToolWindowId::Database,
                ],
                bottom_panels: vec![
                    IdeToolWindowId::Problems,
                    IdeToolWindowId::Output,
                    IdeToolWindowId::Terminal,
                    IdeToolWindowId::Tests,
                ],
                left_active: Some(IdeToolWindowId::Explorer),
                right_active: Some(IdeToolWindowId::Navigation),
                bottom_active: Some(IdeToolWindowId::Terminal),
                left_open: true,
                right_open: true,
                bottom_open: false,
                right_width: 320.0,
            },
            IdeLayoutPreset::ZenFocus => {
                let mut base = Self::from_preset(IdeLayoutPreset::ModernDefault);
                base.preset = IdeLayoutPreset::ZenFocus;
                base.left_open = false;
                base.right_open = false;
                base.bottom_open = false;
                base
            }
        }
    }

    pub fn zone_of(&self, id: IdeToolWindowId) -> DockZone {
        if self.right_panels.contains(&id) {
            DockZone::Right
        } else if self.bottom_panels.contains(&id) {
            DockZone::Bottom
        } else {
            DockZone::Left
        }
    }

    pub fn panels_in(&self, zone: DockZone) -> &[IdeToolWindowId] {
        match zone {
            DockZone::Left => &self.left_panels,
            DockZone::Right => &self.right_panels,
            DockZone::Bottom => &self.bottom_panels,
        }
    }

    pub fn active_in(&self, zone: DockZone) -> Option<IdeToolWindowId> {
        let active = match zone {
            DockZone::Left => self.left_active,
            DockZone::Right => self.right_active,
            DockZone::Bottom => self.bottom_active,
        };
        let list = self.panels_in(zone);
        active
            .filter(|id| list.contains(id))
            .or_else(|| list.first().copied())
    }

    /// Activate a tool window inside whichever zone currently hosts it, opening that zone.
    pub fn focus_panel(&mut self, id: IdeToolWindowId) -> DockZone {
        let zone = self.zone_of(id);
        match zone {
            DockZone::Left => {
                if !self.left_panels.contains(&id) {
                    self.left_panels.push(id);
                }
                self.left_active = Some(id);
                self.left_open = true;
            }
            DockZone::Right => {
                if !self.right_panels.contains(&id) {
                    self.right_panels.push(id);
                }
                self.right_active = Some(id);
                self.right_open = true;
            }
            DockZone::Bottom => {
                if !self.bottom_panels.contains(&id) {
                    self.bottom_panels.push(id);
                }
                self.bottom_active = Some(id);
                self.bottom_open = true;
            }
        }
        zone
    }

    /// Move a tool window to `target_zone`, activate it there, and open `target_zone`.
    pub fn move_panel(&mut self, id: IdeToolWindowId, target_zone: DockZone) {
        self.left_panels.retain(|&p| p != id);
        self.right_panels.retain(|&p| p != id);
        self.bottom_panels.retain(|&p| p != id);

        if self.left_active == Some(id) || self.left_panels.is_empty() {
            self.left_active = self.left_panels.first().copied();
            if self.left_panels.is_empty() {
                self.left_open = false;
            }
        }
        if self.right_active == Some(id) || self.right_panels.is_empty() {
            self.right_active = self.right_panels.first().copied();
            if self.right_panels.is_empty() {
                self.right_open = false;
            }
        }
        if self.bottom_active == Some(id) || self.bottom_panels.is_empty() {
            self.bottom_active = self.bottom_panels.first().copied();
            if self.bottom_panels.is_empty() {
                self.bottom_open = false;
            }
        }

        match target_zone {
            DockZone::Left => {
                self.left_panels.push(id);
                self.left_active = Some(id);
                self.left_open = true;
            }
            DockZone::Right => {
                self.right_panels.push(id);
                self.right_active = Some(id);
                self.right_open = true;
            }
            DockZone::Bottom => {
                self.bottom_panels.push(id);
                self.bottom_active = Some(id);
                self.bottom_open = true;
            }
        }
    }

    /// Ensure newly added tool windows always exist in at least one dock zone after upgrade.
    pub fn ensure_all_registered(&mut self) {
        for id in [
            IdeToolWindowId::Explorer,
            IdeToolWindowId::Search,
            IdeToolWindowId::Navigation,
            IdeToolWindowId::Changes,
            IdeToolWindowId::Plugins,
            IdeToolWindowId::ProjectProperties,
            IdeToolWindowId::VisualDesigner,
            IdeToolWindowId::Profiler,
            IdeToolWindowId::Database,
            IdeToolWindowId::Problems,
            IdeToolWindowId::Output,
            IdeToolWindowId::Terminal,
            IdeToolWindowId::Debug,
            IdeToolWindowId::Tests,
        ] {
            let present = self.left_panels.contains(&id)
                || self.right_panels.contains(&id)
                || self.bottom_panels.contains(&id);
            if !present {
                match id {
                    IdeToolWindowId::ProjectProperties
                    | IdeToolWindowId::VisualDesigner
                    | IdeToolWindowId::Profiler
                    | IdeToolWindowId::Database => {
                        self.right_panels.push(id);
                    }
                    IdeToolWindowId::Problems
                    | IdeToolWindowId::Output
                    | IdeToolWindowId::Terminal
                    | IdeToolWindowId::Debug
                    | IdeToolWindowId::Tests => {
                        self.bottom_panels.push(id);
                    }
                    _ => self.left_panels.push(id),
                }
            }
        }
        self.right_width = self.right_width.clamp(220.0, 460.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn visual_studio_preset_puts_explorer_on_right_and_moves_panels_cleanly() {
        let mut layout = IdeDockLayout::from_preset(IdeLayoutPreset::VisualStudio);
        assert_eq!(layout.zone_of(IdeToolWindowId::Explorer), DockZone::Right);
        assert!(layout.right_open);
        assert!(layout.bottom_open);

        layout.move_panel(IdeToolWindowId::Debug, DockZone::Right);
        assert_eq!(layout.zone_of(IdeToolWindowId::Debug), DockZone::Right);
        assert_eq!(layout.active_in(DockZone::Right), Some(IdeToolWindowId::Debug));
        assert!(!layout.bottom_panels.contains(&IdeToolWindowId::Debug));

        layout.move_panel(IdeToolWindowId::Explorer, DockZone::Left);
        assert_eq!(layout.zone_of(IdeToolWindowId::Explorer), DockZone::Left);
        assert!(layout.left_open);
    }
}
