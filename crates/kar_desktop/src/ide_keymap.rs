//! IDE keymap presets (**IntelliJ IDEA** default on macOS, plus **Visual Studio** & **VS Code**)
//! and pure source-line editing helpers (duplicate, delete, toggle comment, move line, go to line).

use gpui::Keystroke;
use serde::{Deserialize, Serialize};

use crate::ui_primitives::UiLocale;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IdeKeymapPreset {
    #[default]
    IntelliJIdea,
    VisualStudio,
    VsCode,
}

impl IdeKeymapPreset {
    pub const ALL: [Self; 3] = [Self::IntelliJIdea, Self::VisualStudio, Self::VsCode];

    pub fn id(self) -> &'static str {
        match self {
            Self::IntelliJIdea => "intellij_idea",
            Self::VisualStudio => "visual_studio",
            Self::VsCode => "vs_code",
        }
    }

    pub fn short_badge(self) -> &'static str {
        match self {
            Self::IntelliJIdea => "IDEA",
            Self::VisualStudio => "VS",
            Self::VsCode => "VS Code",
        }
    }

    pub fn label(self, loc: UiLocale) -> &'static str {
        match self {
            Self::IntelliJIdea => loc.pick("IntelliJ IDEA（默认）", "IntelliJ IDEA (Default)"),
            Self::VisualStudio => "Visual Studio",
            Self::VsCode => "VS Code",
        }
    }

    pub fn description(self, loc: UiLocale) -> &'static str {
        match self {
            Self::IntelliJIdea => loc.pick(
                "⌘⇧O 查找文件 · ⌘B 跳转定义 · ⇧F6 重命名 · ⌘⌥L 格式化 · ⌘D 复制行 · F8/F7 调试",
                "⌘⇧O Quick Open · ⌘B Definition · ⇧F6 Rename · ⌘⌥L Format · ⌘D Duplicate · F8/F7 Debug",
            ),
            Self::VisualStudio => loc.pick(
                "⌘P 查找文件 · F12 跳转定义 · F2 重命名 · ⌥⇧F 格式化 · F6 构建 · F5/F10/F11 调试",
                "⌘P Quick Open · F12 Definition · F2 Rename · ⌥⇧F Format · F6 Build · F5/F10/F11 Debug",
            ),
            Self::VsCode => loc.pick(
                "⌘P 查找文件 · F12 跳转定义 · F2 重命名 · ⌥⇧F 格式化 · ⌘⇧K 删除行 · F5/F10/F11 调试",
                "⌘P Quick Open · F12 Definition · F2 Rename · ⌥⇧F Format · ⌘⇧K Delete Line · F5/F10/F11 Debug",
            ),
        }
    }

    pub fn hint(self, action: IdeAction) -> &'static str {
        use IdeAction::*;
        match (self, action) {
            (Self::IntelliJIdea, QuickOpenFile) => "⌘⇧O",
            (_, QuickOpenFile) => "⌘P",
            (Self::IntelliJIdea, FindAction) => "⌘⇧A",
            (_, FindAction) => "⌘K",
            (Self::IntelliJIdea, FileStructure) => "⌘F12",
            (_, FileStructure) => "⌘⇧O",
            (Self::IntelliJIdea, GoToDefinition) => "⌘B",
            (_, GoToDefinition) => "F12",
            (Self::IntelliJIdea, FindUsages) => "⌥F7",
            (_, FindUsages) => "⇧F12",
            (Self::IntelliJIdea, RenameSymbol) => "⇧F6",
            (_, RenameSymbol) => "F2",
            (Self::IntelliJIdea, FormatCode) => "⌘⌥L",
            (_, FormatCode) => "⌥⇧F",
            (_, FindInFiles) => "⌘⇧F",
            (Self::IntelliJIdea, GoToLine) => "⌘L",
            (_, GoToLine) => "⌃G",
            (Self::IntelliJIdea, DuplicateLine) => "⌘D",
            (Self::VisualStudio, DuplicateLine) => "⌘D",
            (Self::VsCode, DuplicateLine) => "⌥⇧↓",
            (Self::IntelliJIdea, DeleteLine) => "⌘⌫",
            (_, DeleteLine) => "⌘⇧K",
            (_, ToggleLineComment) => "⌘/",
            (Self::IntelliJIdea, MoveLineUp) => "⌥⇧↑",
            (_, MoveLineUp) => "⌥↑",
            (Self::IntelliJIdea, MoveLineDown) => "⌥⇧↓",
            (_, MoveLineDown) => "⌥↓",
            (Self::IntelliJIdea, ToggleExplorer) => "⌘1",
            (_, ToggleExplorer) => "⌘B",
            (Self::IntelliJIdea, OpenProblems) => "⌘6",
            (_, OpenProblems) => "⌘⇧M",
            (Self::IntelliJIdea, ToggleTerminal) => "⌥F12",
            (_, ToggleTerminal) => "⌘J",
            (Self::IntelliJIdea, OpenGitChanges) => "⌘9",
            (_, OpenGitChanges) => "⌃⇧G",
            (Self::IntelliJIdea, BuildProject) => "⌘F9",
            (_, BuildProject) => "F6",
            (Self::IntelliJIdea, RunProject) => "⌃R",
            (_, RunProject) => "⌃F5",
            (Self::IntelliJIdea, DebugStartOrContinue) => "⌃D",
            (_, DebugStartOrContinue) => "F5",
            (Self::IntelliJIdea, DebugStop) => "⌘F2",
            (_, DebugStop) => "⇧F5",
            (Self::IntelliJIdea, DebugToggleBreakpoint) => "⌘F8",
            (_, DebugToggleBreakpoint) => "F9",
            (Self::IntelliJIdea, DebugStepOver) => "F8",
            (_, DebugStepOver) => "F10",
            (Self::IntelliJIdea, DebugStepInto) => "F7",
            (_, DebugStepInto) => "F11",
            (Self::IntelliJIdea, DebugStepOut) => "⇧F8",
            (_, DebugStepOut) => "⇧F11",
            (_, Save) => "⌘S",
            (_, SaveAll) => "⌘⇧S",
            (_, CloseTab) => "⌘W",
            (_, NewFile) => "⌘N",
            (_, OpenFolder) => "⌘O",
            (_, OpenSettings) => "⌘,",
            (_, OpenPlugins) => "⌘⇧X",
            (Self::IntelliJIdea, QuickFix) => "⌥↩",
            (_, QuickFix) => "⌘.",
            (Self::IntelliJIdea, ShowHover) => "⌃Q",
            (_, ShowHover) => "⌃Q",
            (_, ShowSignatureHelp) => "⌘⇧Space",
            (Self::VsCode, SelectNextOccurrence) => "⌘D",
            (Self::IntelliJIdea, SelectNextOccurrence) => "⌃⇧G",
            (Self::VisualStudio, SelectNextOccurrence) => "⌥⇧.",
            (_, SelectAllOccurrences) => "⌘⇧L",
            (_, WorkspaceSymbols) => "⌘T",
            (_, CallHierarchy) => "⌃⌥H",
            (_, TypeHierarchy) => "⌃⇧H",
            (_, GoToTypeDefinition) => "⌘⇧B",
            (_, GoToImplementation) => "⌘⌥B",
            (_, ExtractVariable) => "⌘⌥V",
            (_, ExtractFunction) => "⌘⌥M",
            (_, OrganizeImports) => "⌃⌥O",
            (_, ToggleMinimap) => "⌥⇧M",
            (_, ToggleInlayHints) => "⌥⇧I",
            (_, UnfoldAll) => "⌘⇧+",
            (_, DebugRunToCursor) => "⌥F9",
            (_, SetNextStatement) => "⌃⇧F10",
            (_, AttachToProcess) => "⌥⌘P",
            (_, InlineVariable) => "⌥⌘N",
            (_, MoveTypeToFile) => "⌥⌘F",
            (_, ChangeSignature) => "⌘F6",
            (_, AddCursorAbove) => "⌥⌘↑",
            (_, AddCursorBelow) => "⌥⌘↓",
            (_, ExpandSelection) => "⌃⇧→",
            (_, ShrinkSelection) => "⌃⇧←",
            (_, ToggleDatabase) => "⌃⌥D",
            (_, ToggleLiveTests) => "⌃⌥T",
            (_, ToggleHotReload) => "⌃⌥R",
            (_, ToggleProfiler) => "⌘⇧Y",
            (_, ToggleProjectProperties) => "⌥↩",
            (_, ToggleVisualDesigner) => "⌃⌥V",
            (_, ExpandMacro) => "⌥⌘E",
            (_, CycleLayoutPreset) => "⌘⌥0",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IdeAction {
    QuickOpenFile,
    FindAction,
    FileStructure,
    GoToDefinition,
    FindUsages,
    RenameSymbol,
    FormatCode,
    FindInFiles,
    GoToLine,
    DuplicateLine,
    DeleteLine,
    ToggleLineComment,
    MoveLineUp,
    MoveLineDown,
    ToggleExplorer,
    OpenProblems,
    ToggleTerminal,
    OpenGitChanges,
    BuildProject,
    RunProject,
    DebugStartOrContinue,
    DebugStop,
    DebugToggleBreakpoint,
    DebugStepOver,
    DebugStepInto,
    DebugStepOut,
    Save,
    SaveAll,
    CloseTab,
    NewFile,
    OpenFolder,
    OpenSettings,
    OpenPlugins,
    QuickFix,
    ShowHover,
    ShowSignatureHelp,
    SelectNextOccurrence,
    SelectAllOccurrences,
    WorkspaceSymbols,
    CallHierarchy,
    TypeHierarchy,
    GoToTypeDefinition,
    GoToImplementation,
    ExtractVariable,
    ExtractFunction,
    InlineVariable,
    MoveTypeToFile,
    ChangeSignature,
    OrganizeImports,
    AddCursorAbove,
    AddCursorBelow,
    ExpandSelection,
    ShrinkSelection,
    ToggleMinimap,
    ToggleInlayHints,
    UnfoldAll,
    DebugRunToCursor,
    SetNextStatement,
    AttachToProcess,
    ToggleHotReload,
    ToggleDatabase,
    ToggleLiveTests,
    ToggleProfiler,
    ToggleProjectProperties,
    ToggleVisualDesigner,
    ExpandMacro,
    CycleLayoutPreset,
}

impl IdeAction {
    /// Parse an action name from user `custom_keybindings` or plugin `plugin.json`
    /// (accepts snake_case, kebab-case, PascalCase, and short aliases).
    pub fn from_name(name: &str) -> Option<Self> {
        let compact: String = name
            .trim()
            .chars()
            .filter(|c| *c != '_' && *c != '-' && !c.is_whitespace())
            .map(|c| c.to_ascii_lowercase())
            .collect();
        match compact.as_str() {
            "quickopen" | "quickopenfile" => Some(Self::QuickOpenFile),
            "findaction" | "commandpalette" => Some(Self::FindAction),
            "filestructure" | "outline" => Some(Self::FileStructure),
            "gotodefinition" => Some(Self::GoToDefinition),
            "findusages" | "references" => Some(Self::FindUsages),
            "renamesymbol" | "rename" => Some(Self::RenameSymbol),
            "formatcode" | "format" => Some(Self::FormatCode),
            "findinfiles" => Some(Self::FindInFiles),
            "gotoline" => Some(Self::GoToLine),
            "duplicateline" => Some(Self::DuplicateLine),
            "deleteline" => Some(Self::DeleteLine),
            "togglelinecomment" => Some(Self::ToggleLineComment),
            "movelineup" => Some(Self::MoveLineUp),
            "movelinedown" => Some(Self::MoveLineDown),
            "toggleexplorer" => Some(Self::ToggleExplorer),
            "openproblems" => Some(Self::OpenProblems),
            "toggleterminal" => Some(Self::ToggleTerminal),
            "opengitchanges" => Some(Self::OpenGitChanges),
            "buildproject" | "build" => Some(Self::BuildProject),
            "runproject" | "run" => Some(Self::RunProject),
            "debugstart" | "debugstartorcontinue" | "debug" => Some(Self::DebugStartOrContinue),
            "debugstop" => Some(Self::DebugStop),
            "togglebreakpoint" | "debugtogglebreakpoint" => Some(Self::DebugToggleBreakpoint),
            "debugstepover" => Some(Self::DebugStepOver),
            "debugstepinto" => Some(Self::DebugStepInto),
            "debugstepout" => Some(Self::DebugStepOut),
            "save" => Some(Self::Save),
            "saveall" => Some(Self::SaveAll),
            "closetab" => Some(Self::CloseTab),
            "newfile" => Some(Self::NewFile),
            "openfolder" => Some(Self::OpenFolder),
            "opensettings" => Some(Self::OpenSettings),
            "openplugins" => Some(Self::OpenPlugins),
            "quickfix" | "codeactions" => Some(Self::QuickFix),
            "showhover" => Some(Self::ShowHover),
            "signaturehelp" | "showsignaturehelp" => Some(Self::ShowSignatureHelp),
            "selectnextoccurrence" => Some(Self::SelectNextOccurrence),
            "selectalloccurrences" => Some(Self::SelectAllOccurrences),
            "workspacesymbols" => Some(Self::WorkspaceSymbols),
            "callhierarchy" => Some(Self::CallHierarchy),
            "typehierarchy" => Some(Self::TypeHierarchy),
            "gototypedefinition" => Some(Self::GoToTypeDefinition),
            "gotoimplementation" => Some(Self::GoToImplementation),
            "extractvariable" => Some(Self::ExtractVariable),
            "extractfunction" => Some(Self::ExtractFunction),
            "inlinevariable" => Some(Self::InlineVariable),
            "movetypetofile" => Some(Self::MoveTypeToFile),
            "changesignature" => Some(Self::ChangeSignature),
            "organizeimports" => Some(Self::OrganizeImports),
            "addcursorabove" => Some(Self::AddCursorAbove),
            "addcursorbelow" => Some(Self::AddCursorBelow),
            "expandselection" | "smartselectexpand" => Some(Self::ExpandSelection),
            "shrinkselection" | "smartselectshrink" => Some(Self::ShrinkSelection),
            "toggleminimap" => Some(Self::ToggleMinimap),
            "toggleinlayhints" => Some(Self::ToggleInlayHints),
            "unfoldall" => Some(Self::UnfoldAll),
            "debugruntocursor" => Some(Self::DebugRunToCursor),
            "setnextstatement" => Some(Self::SetNextStatement),
            "attachtoprocess" => Some(Self::AttachToProcess),
            "togglehotreload" => Some(Self::ToggleHotReload),
            "toggledatabase" => Some(Self::ToggleDatabase),
            "togglelivetests" => Some(Self::ToggleLiveTests),
            "toggleprofiler" => Some(Self::ToggleProfiler),
            "toggleprojectproperties" => Some(Self::ToggleProjectProperties),
            "togglevisualdesigner" | "visualdesigner" => Some(Self::ToggleVisualDesigner),
            "expandmacro" => Some(Self::ExpandMacro),
            "cyclelayoutpreset" => Some(Self::CycleLayoutPreset),
            _ => None,
        }
    }
}

/// Normalize any human-written keybinding string (`Cmd+Shift+P`, `shift-cmd-p`, `alt-enter`)
/// into canonical modifier order: `cmd-ctrl-alt-shift-<key>`.
pub fn normalize_keystroke_id(raw: &str) -> String {
    let mut cmd = false;
    let mut ctrl = false;
    let mut alt = false;
    let mut shift = false;
    let mut main_key = String::new();
    for part in raw.split(['-', '+']).map(str::trim).filter(|p| !p.is_empty()) {
        match part.to_ascii_lowercase().as_str() {
            "cmd" | "super" | "meta" | "platform" => cmd = true,
            "ctrl" | "control" => ctrl = true,
            "alt" | "opt" | "option" => alt = true,
            "shift" => shift = true,
            other => main_key = other.to_string(),
        }
    }
    let mut parts: Vec<&str> = Vec::new();
    if cmd {
        parts.push("cmd");
    }
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    if !main_key.is_empty() {
        parts.push(&main_key);
    }
    parts.join("-")
}

/// Format a `Keystroke` into canonical lowercase string (`cmd-shift-p`, `alt-enter`, `ctrl-q`)
/// for matching user/plugin custom keybindings.
pub fn format_keystroke_id(ks: &Keystroke) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if ks.modifiers.platform {
        parts.push("cmd");
    }
    if ks.modifiers.control {
        parts.push("ctrl");
    }
    if ks.modifiers.alt {
        parts.push("alt");
    }
    if ks.modifiers.shift {
        parts.push("shift");
    }
    parts.push(ks.key.as_str());
    parts.join("-").to_ascii_lowercase()
}

/// Resolve keystroke checking user/plugin custom keybinding overrides first, then preset defaults.
pub fn resolve_ide_keystroke_with_custom(
    preset: IdeKeymapPreset,
    ks: &Keystroke,
    editor_focused: bool,
    debugging_active: bool,
    custom: &std::collections::BTreeMap<String, String>,
) -> Option<IdeAction> {
    if !custom.is_empty() {
        let id = format_keystroke_id(ks);
        if let Some(action_name) = custom.get(&id).or_else(|| {
            custom
                .iter()
                .find(|(k, _)| normalize_keystroke_id(k) == id)
                .map(|(_, v)| v)
        }) && let Some(action) = IdeAction::from_name(action_name)
        {
            return Some(action);
        }
    }
    resolve_ide_keystroke(preset, ks, editor_focused, debugging_active)
}

/// Resolve a keystroke in IDE mode using the active keymap preset, preserving intuitive
/// cross-keymap ergonomics (e.g. `⌘K`/`⌘P`, `F6`, `F5`, `F2` continue working seamlessly
/// where they do not conflict with the active preset).
pub fn resolve_ide_keystroke(
    preset: IdeKeymapPreset,
    ks: &Keystroke,
    editor_focused: bool,
    debugging_active: bool,
) -> Option<IdeAction> {
    let key = ks.key.as_str();
    let plat = ks.modifiers.platform;
    let ctrl = ks.modifiers.control;
    let alt = ks.modifiers.alt;
    let shift = ks.modifiers.shift;
    // On macOS, platform = Cmd while control = Ctrl (important for IDEA Ctrl+R / Ctrl+D).
    // On non-macOS, treat Ctrl as primary modifier.
    let cmd = if cfg!(target_os = "macos") {
        plat
    } else {
        plat || ctrl
    };

    // 1. Preset-specific primary shortcuts (checked first so IDEA defaults always win!)
    match preset {
        IdeKeymapPreset::IntelliJIdea => {
            if cmd && shift && !alt && key == "o" {
                return Some(IdeAction::QuickOpenFile);
            }
            if cmd && shift && !alt && key == "a" {
                return Some(IdeAction::FindAction);
            }
            if cmd && !shift && !alt && key == "f12" {
                return Some(IdeAction::FileStructure);
            }
            if cmd && !shift && !alt && key == "b" {
                return Some(IdeAction::GoToDefinition);
            }
            if !cmd && !shift && alt && key == "f7" {
                return Some(IdeAction::FindUsages);
            }
            if !cmd && shift && !alt && key == "f6" {
                return Some(IdeAction::RenameSymbol);
            }
            if cmd && !shift && alt && key == "l" {
                return Some(IdeAction::FormatCode);
            }
            if cmd && !shift && !alt && key == "l" {
                return Some(IdeAction::GoToLine);
            }
            if cmd && !shift && !alt && key == "d" && editor_focused {
                return Some(IdeAction::DuplicateLine);
            }
            if cmd && !shift && !alt && key == "backspace" && editor_focused {
                return Some(IdeAction::DeleteLine);
            }
            if !cmd && shift && alt && key == "up" && editor_focused {
                return Some(IdeAction::MoveLineUp);
            }
            if !cmd && shift && alt && key == "down" && editor_focused {
                return Some(IdeAction::MoveLineDown);
            }
            if cmd && !shift && !alt && key == "1" {
                return Some(IdeAction::ToggleExplorer);
            }
            if cmd && !shift && !alt && key == "6" {
                return Some(IdeAction::OpenProblems);
            }
            if cmd && !shift && !alt && key == "9" {
                return Some(IdeAction::OpenGitChanges);
            }
            if !cmd && !shift && alt && key == "f12" {
                return Some(IdeAction::ToggleTerminal);
            }
            if cmd && !shift && !alt && key == "f9" {
                return Some(IdeAction::BuildProject);
            }
            if cfg!(target_os = "macos") && ctrl && !plat && !shift && !alt && key == "r" {
                return Some(IdeAction::RunProject);
            }
            if cfg!(target_os = "macos") && ctrl && !plat && !shift && !alt && key == "d" {
                return Some(IdeAction::DebugStartOrContinue);
            }
            if cmd && !shift && !alt && key == "f2" {
                return Some(IdeAction::DebugStop);
            }
            if cmd && !shift && !alt && key == "f8" {
                return Some(IdeAction::DebugToggleBreakpoint);
            }
            if !cmd && !shift && !alt && key == "f8" && debugging_active {
                return Some(IdeAction::DebugStepOver);
            }
            if !cmd && !shift && !alt && key == "f7" && debugging_active {
                return Some(IdeAction::DebugStepInto);
            }
            if !cmd && shift && !alt && key == "f8" && debugging_active {
                return Some(IdeAction::DebugStepOut);
            }
            if ((cmd && alt && !shift && key == "r") || (!cmd && !alt && !shift && key == "f9"))
                && debugging_active
            {
                return Some(IdeAction::DebugStartOrContinue);
            }
        }
        IdeKeymapPreset::VisualStudio => {
            if cmd && !shift && !alt && key == "b" {
                return Some(IdeAction::ToggleExplorer);
            }
            if cmd && !shift && !alt && key == "d" && editor_focused {
                return Some(IdeAction::DuplicateLine);
            }
            if cmd && shift && !alt && key == "k" && editor_focused {
                return Some(IdeAction::DeleteLine);
            }
            if !cmd && !shift && alt && key == "up" && editor_focused {
                return Some(IdeAction::MoveLineUp);
            }
            if !cmd && !shift && alt && key == "down" && editor_focused {
                return Some(IdeAction::MoveLineDown);
            }
            if cfg!(target_os = "macos") && ctrl && !plat && !shift && !alt && key == "f5" {
                return Some(IdeAction::RunProject);
            }
            if cmd && shift && !alt && key == "b" {
                return Some(IdeAction::BuildProject);
            }
        }
        IdeKeymapPreset::VsCode => {
            if cmd && !shift && !alt && key == "b" {
                return Some(IdeAction::ToggleExplorer);
            }
            if cmd && !shift && !alt && key == "d" && editor_focused {
                return Some(IdeAction::SelectNextOccurrence);
            }
            if cmd && shift && !alt && key == "o" {
                return Some(IdeAction::FileStructure);
            }
            if !cmd && shift && alt && key == "down" && editor_focused {
                return Some(IdeAction::DuplicateLine);
            }
            if cmd && shift && !alt && key == "k" && editor_focused {
                return Some(IdeAction::DeleteLine);
            }
            if !cmd && !shift && alt && key == "up" && editor_focused {
                return Some(IdeAction::MoveLineUp);
            }
            if !cmd && !shift && alt && key == "down" && editor_focused {
                return Some(IdeAction::MoveLineDown);
            }
            if cmd && shift && !alt && key == "b" {
                return Some(IdeAction::BuildProject);
            }
        }
    }

    // 2. Universal & cross-compatible IDE bindings (never override preset bindings above).
    if editor_focused && ((!cmd && !shift && alt && key == "enter") || (cmd && !shift && !alt && key == ".")) {
        return Some(IdeAction::QuickFix);
    }
    if editor_focused && cfg!(target_os = "macos") && ctrl && !plat && !shift && !alt && key == "q" {
        return Some(IdeAction::ShowHover);
    }
    if editor_focused && cmd && shift && !alt && key == "space" {
        return Some(IdeAction::ShowSignatureHelp);
    }
    if editor_focused && cmd && shift && !alt && key == "l" {
        return Some(IdeAction::SelectAllOccurrences);
    }
    if editor_focused && !cmd && shift && alt && key == "." {
        return Some(IdeAction::SelectNextOccurrence);
    }
    if cmd && !shift && !alt && key == "t" {
        return Some(IdeAction::WorkspaceSymbols);
    }
    if ctrl && alt && !shift && !plat && key == "h" {
        return Some(IdeAction::CallHierarchy);
    }
    if ctrl && shift && !alt && !plat && key == "h" {
        return Some(IdeAction::TypeHierarchy);
    }
    if editor_focused && cmd && shift && !alt && key == "b" {
        return Some(IdeAction::GoToTypeDefinition);
    }
    if editor_focused && cmd && !shift && alt && key == "b" {
        return Some(IdeAction::GoToImplementation);
    }
    if editor_focused && cmd && !shift && alt && key == "v" {
        return Some(IdeAction::ExtractVariable);
    }
    if editor_focused && cmd && !shift && alt && key == "m" {
        return Some(IdeAction::ExtractFunction);
    }
    if editor_focused && cmd && !shift && alt && key == "n" {
        return Some(IdeAction::InlineVariable);
    }
    if editor_focused && cmd && !shift && alt && key == "e" {
        return Some(IdeAction::ExpandMacro);
    }
    if ctrl && alt && !shift && !plat && key == "v" {
        return Some(IdeAction::ToggleVisualDesigner);
    }
    if editor_focused && cmd && !shift && !alt && key == "f6" {
        return Some(IdeAction::ChangeSignature);
    }
    if editor_focused && cmd && !shift && alt && key == "up" {
        return Some(IdeAction::AddCursorAbove);
    }
    if editor_focused && cmd && !shift && alt && key == "down" {
        return Some(IdeAction::AddCursorBelow);
    }
    if editor_focused && ctrl && alt && !shift && !plat && key == "o" {
        return Some(IdeAction::OrganizeImports);
    }
    if !cmd && !shift && alt && key == "f9" && editor_focused {
        return Some(IdeAction::DebugRunToCursor);
    }
    if ctrl && shift && !alt && !plat && key == "right" && editor_focused {
        return Some(IdeAction::ExpandSelection);
    }
    if ctrl && shift && !alt && !plat && key == "left" && editor_focused {
        return Some(IdeAction::ShrinkSelection);
    }
    if ctrl && shift && !alt && !plat && key == "f10" && editor_focused {
        return Some(IdeAction::SetNextStatement);
    }
    if cmd && alt && !shift && key == "p" {
        return Some(IdeAction::AttachToProcess);
    }
    if cmd && !shift && alt && key == "0" {
        return Some(IdeAction::CycleLayoutPreset);
    }
    if cmd && !shift && !alt && key == "/" && editor_focused {
        return Some(IdeAction::ToggleLineComment);
    }
    if cfg!(target_os = "macos") && ctrl && !plat && !shift && !alt && key == "g" {
        return Some(IdeAction::GoToLine);
    }
    if !cmd && shift && alt && key == "f" {
        return Some(IdeAction::FormatCode);
    }
    if !cmd && !shift && !alt && key == "f2" {
        return Some(IdeAction::RenameSymbol);
    }
    if !cmd && shift && !alt && key == "f12" {
        return Some(IdeAction::FindUsages);
    }
    if !cmd && !shift && !alt && key == "f12" && editor_focused {
        return Some(IdeAction::GoToDefinition);
    }
    if !cmd && !shift && !alt && key == "f6" {
        return Some(IdeAction::BuildProject);
    }
    if !cmd && !alt && key == "f5" {
        return Some(if shift {
            IdeAction::DebugStop
        } else {
            IdeAction::DebugStartOrContinue
        });
    }
    if !cmd && !shift && !alt && key == "f9" {
        return Some(IdeAction::DebugToggleBreakpoint);
    }
    if !cmd && !shift && !alt && key == "f10" && debugging_active {
        return Some(IdeAction::DebugStepOver);
    }
    if !cmd && !alt && key == "f11" && debugging_active {
        return Some(if shift {
            IdeAction::DebugStepOut
        } else {
            IdeAction::DebugStepInto
        });
    }
    if cmd && !alt {
        match (key, shift) {
            ("k" | "p", false) => return Some(IdeAction::QuickOpenFile),
            ("p", true) => return Some(IdeAction::FindAction),
            ("n", false) => return Some(IdeAction::NewFile),
            ("f", true) => return Some(IdeAction::FindInFiles),
            ("m", true) => return Some(IdeAction::OpenProblems),
            ("x", true) => return Some(IdeAction::OpenPlugins),
            ("o", false) => return Some(IdeAction::OpenFolder),
            ("s", false) => return Some(IdeAction::Save),
            ("s", true) => return Some(IdeAction::SaveAll),
            ("w", false) => return Some(IdeAction::CloseTab),
            ("j", false) | ("t", true) => return Some(IdeAction::ToggleTerminal),
            (",", false) => return Some(IdeAction::OpenSettings),
            _ => {}
        }
    }
    None
}

// ── Pure Source-Line Editing Transforms ─────────────────────────────────────

/// Returns the line-comment token for a given display language name.
pub fn line_comment_prefix(language: &str) -> &'static str {
    match language.to_ascii_lowercase().as_str() {
        "python" | "toml" | "yaml" | "yml" | "shell" | "bash" | "zsh" | "sh" | "fish"
        | "cmake" | "dockerfile" | "ruby" | "makefile" | "nix" | "r" | "elixir" | "perl"
        | "powershell" | "dotenv" | "gitignore" | "nginx" | "terraform" | "graphql" => "#",
        "sql" | "lua" | "haskell" => "--",
        "html" | "xml" | "xaml" | "svg" | "vue" | "svelte" | "astro" | "markdown" => "<!--",
        "latex" | "bibtex" | "erlang" => "%",
        "clojure" | "lisp" | "ini" | "assembly" => ";",
        "vim" => "\"",
        "batch" => "REM",
        "vb.net" => "'",
        _ => "//",
    }
}

/// Parse `line` or `line:col` (1-based user input) into 0-based `(line, col)`.
pub fn parse_go_to_line(input: &str, total_lines: usize) -> Option<(usize, usize)> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (line_str, col_str) = trimmed
        .split_once(':')
        .or_else(|| trimmed.split_once(','))
        .unwrap_or((trimmed, "1"));
    let line_1 = line_str.trim().parse::<usize>().ok()?;
    let col_1 = col_str.trim().parse::<usize>().ok().unwrap_or(1);
    if line_1 == 0 {
        return None;
    }
    let max_line = total_lines.max(1) - 1;
    Some(((line_1 - 1).min(max_line), col_1.saturating_sub(1)))
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineEditResult {
    pub text: String,
    pub cursor_line: usize,
    pub cursor_col: usize,
}

fn split_lines_preserve(text: &str) -> Vec<String> {
    if text.is_empty() {
        return vec![String::new()];
    }
    text.split('\n').map(str::to_owned).collect()
}

/// Duplicate the current line immediately below (IntelliJ `⌘D` / VS `⌘D`).
pub fn duplicate_line_at(text: &str, line: usize, col: usize) -> LineEditResult {
    let mut lines = split_lines_preserve(text);
    let idx = line.min(lines.len().saturating_sub(1));
    let copy = lines[idx].clone();
    lines.insert(idx + 1, copy);
    LineEditResult {
        text: lines.join("\n"),
        cursor_line: idx + 1,
        cursor_col: col.min(lines[idx + 1].chars().count()),
    }
}

/// Delete the current line cleanly (IntelliJ `⌘⌫` / VS Code `⌘⇧K`).
pub fn delete_line_at(text: &str, line: usize) -> LineEditResult {
    let mut lines = split_lines_preserve(text);
    if lines.len() <= 1 {
        return LineEditResult {
            text: String::new(),
            cursor_line: 0,
            cursor_col: 0,
        };
    }
    let idx = line.min(lines.len() - 1);
    lines.remove(idx);
    let next_line = idx.min(lines.len() - 1);
    LineEditResult {
        text: lines.join("\n"),
        cursor_line: next_line,
        cursor_col: 0,
    }
}

/// Toggle line comment (`⌘/`) preserving leading indentation.
pub fn toggle_line_comment_at(
    text: &str,
    line: usize,
    col: usize,
    language: &str,
) -> LineEditResult {
    let mut lines = split_lines_preserve(text);
    let idx = line.min(lines.len().saturating_sub(1));
    let prefix = line_comment_prefix(language);
    let row = &lines[idx];
    let indent_bytes = row
        .bytes()
        .take_while(|b| *b == b' ' || *b == b'\t')
        .count();
    let indent = &row[..indent_bytes];
    let body = &row[indent_bytes..];

    let (new_row, col_delta): (String, isize) = if prefix == "<!--" {
        if let Some(inner) = body
            .trim_end()
            .strip_prefix("<!--")
            .and_then(|s| s.strip_suffix("-->"))
        {
            (format!("{indent}{}", inner.trim()), -5)
        } else {
            (format!("{indent}<!-- {body} -->"), 5)
        }
    } else if let Some(rest) = body.strip_prefix(&format!("{prefix} ")) {
        (format!("{indent}{rest}"), -((prefix.len() + 1) as isize))
    } else if let Some(rest) = body.strip_prefix(prefix) {
        (format!("{indent}{rest}"), -(prefix.len() as isize))
    } else if body.is_empty() {
        (format!("{indent}{prefix} "), (prefix.len() + 1) as isize)
    } else {
        (
            format!("{indent}{prefix} {body}"),
            (prefix.len() + 1) as isize,
        )
    };
    lines[idx] = new_row;
    let new_col = if col_delta >= 0 {
        col.saturating_add(col_delta as usize)
    } else {
        col.saturating_sub((-col_delta) as usize)
    }
    .min(lines[idx].chars().count());
    LineEditResult {
        text: lines.join("\n"),
        cursor_line: idx,
        cursor_col: new_col,
    }
}

/// Move the current line up or down by one row (`⌥⇧↑` / `⌥⇧↓` in IDEA, `⌥↑` / `⌥↓` in VS).
pub fn move_line_at(text: &str, line: usize, col: usize, up: bool) -> Option<LineEditResult> {
    let mut lines = split_lines_preserve(text);
    if lines.len() <= 1 {
        return None;
    }
    let idx = line.min(lines.len() - 1);
    let target = if up {
        idx.checked_sub(1)?
    } else if idx + 1 < lines.len() {
        idx + 1
    } else {
        return None;
    };
    lines.swap(idx, target);
    Some(LineEditResult {
        text: lines.join("\n"),
        cursor_line: target,
        cursor_col: col.min(lines[target].chars().count()),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::Modifiers;

    fn ks(key: &str, plat: bool, ctrl: bool, alt: bool, shift: bool) -> Keystroke {
        Keystroke {
            key: key.into(),
            modifiers: Modifiers {
                platform: plat,
                control: ctrl,
                alt,
                shift,
                function: false,
            },
            key_char: None,
        }
    }

    #[test]
    fn default_preset_is_intellij_idea_and_resolves_core_chords() {
        assert_eq!(IdeKeymapPreset::default(), IdeKeymapPreset::IntelliJIdea);
        let idea = IdeKeymapPreset::IntelliJIdea;
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("o", true, false, false, true), true, false),
            Some(IdeAction::QuickOpenFile)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("b", true, false, false, false), true, false),
            Some(IdeAction::GoToDefinition)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("f6", false, false, false, true), true, false),
            Some(IdeAction::RenameSymbol)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("l", true, false, true, false), true, false),
            Some(IdeAction::FormatCode)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("d", true, false, false, false), true, false),
            Some(IdeAction::DuplicateLine)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("/", true, false, false, false), true, false),
            Some(IdeAction::ToggleLineComment)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("f8", false, false, false, false), true, true),
            Some(IdeAction::DebugStepOver)
        );
        assert_eq!(
            resolve_ide_keystroke(idea, &ks("f7", false, false, false, false), true, true),
            Some(IdeAction::DebugStepInto)
        );
        // Visual Studio preset maps Cmd+B to Explorer and F10 to StepOver.
        let vs = IdeKeymapPreset::VisualStudio;
        assert_eq!(
            resolve_ide_keystroke(vs, &ks("b", true, false, false, false), true, false),
            Some(IdeAction::ToggleExplorer)
        );
        assert_eq!(
            resolve_ide_keystroke(vs, &ks("f10", false, false, false, false), true, true),
            Some(IdeAction::DebugStepOver)
        );
    }

    #[test]
    fn adversarial_line_edits_handle_empty_unicode_and_bounds() {
        // Duplicate empty & unicode lines.
        let dup = duplicate_line_at("let 名字 = \"🚀\";", 0, 5);
        assert_eq!(dup.text, "let 名字 = \"🚀\";\nlet 名字 = \"🚀\";");
        assert_eq!(dup.cursor_line, 1);

        // Delete single-line and multi-line.
        let del0 = delete_line_at("only line", 0);
        assert_eq!(del0.text, "");
        assert_eq!(del0.cursor_line, 0);
        let del1 = delete_line_at("a\nb\nc", 2);
        assert_eq!(del1.text, "a\nb");
        assert_eq!(del1.cursor_line, 1);

        // Toggle comments in Rust, Python, and HTML.
        let c1 = toggle_line_comment_at("    let x = 1;", 0, 6, "Rust");
        assert_eq!(c1.text, "    // let x = 1;");
        let c2 = toggle_line_comment_at(&c1.text, 0, c1.cursor_col, "Rust");
        assert_eq!(c2.text, "    let x = 1;");
        let py = toggle_line_comment_at("  x = 1", 0, 2, "Python");
        assert_eq!(py.text, "  # x = 1");

        // Move line bounds.
        assert!(move_line_at("a\nb", 0, 0, true).is_none());
        assert!(move_line_at("a\nb", 1, 0, false).is_none());
        let moved = move_line_at("first\nsecond\nthird", 1, 2, true).unwrap();
        assert_eq!(moved.text, "second\nfirst\nthird");
        assert_eq!(moved.cursor_line, 0);

        // Go to line parser.
        assert_eq!(parse_go_to_line("42:10", 100), Some((41, 9)));
        assert_eq!(parse_go_to_line("999", 10), Some((9, 0)));
        assert_eq!(parse_go_to_line("0", 10), None);
        assert_eq!(parse_go_to_line("abc", 10), None);
    }

    #[test]
    fn custom_plugin_keybindings_and_new_visual_studio_actions_resolve() {
        let mut custom = std::collections::BTreeMap::new();
        custom.insert("Shift+Cmd+P".to_string(), "ToggleProfiler".to_string());
        let vs = IdeKeymapPreset::VisualStudio;
        let vscode = IdeKeymapPreset::VsCode;
        // Custom override wins regardless of modifier ordering / casing (`Shift+Cmd+P` == `cmd-shift-p`).
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("p", true, false, false, true), true, false, &custom),
            Some(IdeAction::ToggleProfiler)
        );
        // Workspace symbols (Cmd+T), Multi-cursor (VS Code Cmd+D, universal Cmd+Shift+L), Quick Fix (Alt+Enter)
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("t", true, false, false, false), true, false, &custom),
            Some(IdeAction::WorkspaceSymbols)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vscode, &ks("d", true, false, false, false), true, false, &custom),
            Some(IdeAction::SelectNextOccurrence)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("l", true, false, false, true), true, false, &custom),
            Some(IdeAction::SelectAllOccurrences)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("enter", false, false, true, false), true, false, &custom),
            Some(IdeAction::QuickFix)
        );
        assert_eq!(IdeAction::from_name("ExtractVariable"), Some(IdeAction::ExtractVariable));
        assert_eq!(IdeAction::from_name("cycle_layout_preset"), Some(IdeAction::CycleLayoutPreset));
        assert_eq!(IdeAction::from_name("ExpandSelection"), Some(IdeAction::ExpandSelection));
        assert_eq!(IdeAction::from_name("shrink_selection"), Some(IdeAction::ShrinkSelection));
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("right", false, true, false, true), true, false, &custom),
            Some(IdeAction::ExpandSelection)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("left", false, true, false, true), true, false, &custom),
            Some(IdeAction::ShrinkSelection)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("f10", false, true, false, true), true, false, &custom),
            Some(IdeAction::SetNextStatement)
        );
        assert_eq!(
            resolve_ide_keystroke_with_custom(vs, &ks("p", true, false, true, false), true, false, &custom),
            Some(IdeAction::AttachToProcess)
        );
    }
}
