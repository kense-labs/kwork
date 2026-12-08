//! Interactive IDE Plugins & Extensions panel (Theme plugins, Keymap plugins, Font presets,
//! Icon packs, and toggleable Language/Toolchain extensions).

use gpui::{prelude::*, *};
use kui::primitives::pro_icons::{ProIcon, pro_icon};

use super::KarWorkbench;
use crate::{
    ide_keymap::IdeKeymapPreset,
    ide_plugins::{
        IDE_EXTENSIONS, IdeIconPack, bundled_plugin_catalog, create_plugin_scaffold,
        extensions_dir, install_manifest, is_extension_enabled, load_installed_manifests,
        uninstall_manifest,
    },
    ide_theme::{IdeThemeSource, all_ide_themes, ensure_custom_theme_template},
    ui_motion::{Tactile, icon_button_sm, soft_button_sm},
    ui_primitives::{FS_META, FS_TAG, R_CTRL, R_SM, StudioPalette, mono_font},
};

impl KarWorkbench {
    pub(super) fn toggle_ide_plugins_panel(&mut self, cx: &mut Context<Self>) {
        let opening = !self.ide_surface.plugins_open;
        self.ide_surface.plugins_open = opening;
        if opening {
            self.ide_surface.search.hide();
            self.ide_surface.navigation.hide();
            self.ide_surface.sidebar_hidden = false;
        }
        cx.notify();
    }

    pub(crate) fn select_ide_theme_plugin(&mut self, theme_id: String, cx: &mut Context<Self>) {
        self.prefs.ide_theme_id = theme_id;
        self.save_prefs();
        crate::apply_ide_theme(&self.prefs.ide_theme_id, &self.config.chat_dir, cx);
        self.ide_surface.cached_palette = None;
        self.sync_ide_explorer_style(cx);
        cx.notify();
    }

    pub(crate) fn select_ide_keymap_plugin(&mut self, preset: IdeKeymapPreset, cx: &mut Context<Self>) {
        self.prefs.ide_keymap = preset;
        self.save_prefs();
        let loc = self.ui_locale;
        self.notify_toast(
            format!(
                "{} · {}",
                loc.pick("已切换 KDE 快捷键方案", "KDE keymap switched"),
                preset.label(loc)
            ),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn select_ide_icon_pack(&mut self, pack: IdeIconPack, cx: &mut Context<Self>) {
        self.prefs.ide_icon_pack = pack;
        self.save_prefs();
        self.update_ide_explorer_tree(cx);
        cx.notify();
    }

    pub(super) fn toggle_ide_extension(&mut self, id: &str, cx: &mut Context<Self>) {
        if !self.prefs.ide_disabled_plugins.remove(id) {
            self.prefs.ide_disabled_plugins.insert(id.to_owned());
            crate::ide_plugin_runtime::shutdown_persistent_plugin(&self.config.chat_dir, id);
        }
        self.save_prefs();
        if id == "ui.git_decorations" {
            self.update_ide_explorer_tree(cx);
        }
        if id.starts_with("lang.") {
            self.stop_disabled_language_servers(cx);
        }
        cx.notify();
    }

    pub(super) fn install_bundled_ide_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(manifest) = bundled_plugin_catalog().into_iter().find(|m| m.id == id) else {
            return;
        };
        match install_manifest(&self.config.chat_dir, &manifest) {
            Ok(_) => {
                self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
                self.prefs.ide_disabled_plugins.remove(id);
                self.save_prefs();
                self.notify_toast(
                    format!(
                        "{} · {}",
                        self.ui_locale.pick("已安装 KDE 插件", "Installed KDE plugin"),
                        manifest.name
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(super) fn uninstall_ide_plugin(&mut self, id: &str, cx: &mut Context<Self>) {
        crate::ide_plugin_runtime::shutdown_persistent_plugin(&self.config.chat_dir, id);
        match uninstall_manifest(&self.config.chat_dir, id) {
            Ok(()) => {
                self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
                self.prefs.ide_disabled_plugins.remove(id);
                self.save_prefs();
                self.notify_toast(
                    self.ui_locale
                        .pick("已卸载插件", "Uninstalled plugin"),
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    fn next_unique_plugin_id(&self, prefix: &str) -> String {
        let ext_root = extensions_dir(&self.config.chat_dir);
        let mut n = 1usize;
        loop {
            let candidate = if n == 1 && prefix == "user.custom_plugin" {
                prefix.to_string()
            } else {
                format!("{prefix}.{n}")
            };
            let dir_name = candidate.replace(['/', '\\', ' '], "_");
            let in_mem = self.ide_plugin_manifests.iter().any(|m| m.id == candidate);
            let on_disk = ext_root.join(&dir_name).exists();
            if !in_mem && !on_disk {
                return candidate;
            }
            n = n.saturating_add(1);
        }
    }

    pub(super) fn create_and_open_ide_plugin_scaffold(&mut self, cx: &mut Context<Self>) {
        let id = self.next_unique_plugin_id("user.custom_plugin");
        match create_plugin_scaffold(&self.config.chat_dir, &id) {
            Ok(_path) => {
                self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
                #[cfg(not(test))]
                cx.reveal_path(&_path);
                self.notify_toast(
                    self.ui_locale.pick(
                        "已创建插件脚手架 plugin.json（支持片段/命令/快捷键/LSP），编辑后点重载生效",
                        "Created plugin.json scaffold (snippets/commands/keybindings/LSP). Edit and click Reload.",
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => self.notify_warning(err.to_string(), cx),
        }
    }

    pub(super) fn ide_themes_cached(&mut self) -> Vec<crate::ide_theme::IdeThemePlugin> {
        if let Some(cached) = &self.ide_surface.cached_ide_themes {
            return cached.clone();
        }
        let loaded = all_ide_themes(&self.config.chat_dir);
        self.ide_surface.cached_ide_themes = Some(loaded.clone());
        loaded
    }

    pub(super) fn ide_code_fonts_cached(&mut self, cx: &App) -> Vec<SharedString> {
        if let Some(cached) = &self.ide_surface.cached_code_fonts {
            return cached.clone();
        }
        let found: Vec<SharedString> = ["Fira Code", "JetBrains Mono", "SF Mono", "Menlo"]
            .into_iter()
            .filter_map(|candidate| crate::installed_code_font(candidate, cx))
            .collect();
        self.ide_surface.cached_code_fonts = Some(found.clone());
        found
    }

    pub(super) fn create_and_open_theme_plugin_template(&mut self, cx: &mut Context<Self>) {
        let loc = self.ui_locale;
        match ensure_custom_theme_template(&self.config.chat_dir) {
            Ok(_path) => {
                self.ide_surface.cached_ide_themes = None;
                #[cfg(not(test))]
                cx.reveal_path(&_path);
                self.notify_toast(
                    loc.pick(
                        "已创建自定义主题插件模板，编辑后点击重载即可生效",
                        "Created custom theme plugin template. Edit it and click Reload.",
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.notify_warning(
                    format!(
                        "{} · {err}",
                        loc.pick("无法创建主题模板", "Could not create theme template")
                    ),
                    cx,
                );
            }
        }
    }

    pub(super) fn open_ide_plugins_folder(&mut self, cx: &mut Context<Self>) {
        let dir = extensions_dir(&self.config.chat_dir);
        let _ = std::fs::create_dir_all(&dir);
        #[cfg(not(test))]
        cx.reveal_path(&dir);
        #[cfg(test)]
        let _ = cx;
    }

    pub(super) fn reload_ide_plugins(&mut self, cx: &mut Context<Self>) {
        crate::ide_plugin_runtime::shutdown_all_persistent_plugins();
        self.ide_surface.cached_ide_themes = None;
        self.ide_surface.cached_code_fonts = None;
        self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
        crate::apply_ide_theme(&self.prefs.ide_theme_id, &self.config.chat_dir, cx);
        self.ide_surface.cached_palette = None;
        self.sync_ide_explorer_style(cx);
        self.notify_toast(
            self.ui_locale
                .pick("已重新加载 KDE 插件、常驻 Host、片段、命令与主题", "Reloaded KDE plugins, Persistent Host, snippets, commands, and themes"),
            cx,
        );
        cx.notify();
    }

    pub(crate) fn create_persistent_plugin_and_reload(&mut self, cx: &mut Context<Self>) {
        let id = self.next_unique_plugin_id("user.host");
        match crate::ide_plugin_runtime::create_persistent_plugin_scaffold(
            &self.config.chat_dir,
            &id,
        ) {
            Ok(_path) => {
                self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
                #[cfg(not(test))]
                cx.reveal_path(&_path);
                self.notify_toast(
                    self.ui_locale.pick(
                        "已创建常驻 JSON-RPC 插件 (mode=persistent)，保持进程热态毫秒级响应！",
                        "Created Persistent JSON-RPC Host plugin (mode=persistent) with warm <2ms dispatch!",
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.notify_warning(format!("Could not scaffold persistent plugin: {err}"), cx);
            }
        }
    }

    pub(crate) fn run_plugin_hook_command(
        &mut self,
        plugin_id: String,
        hook_cmd: String,
        cx: &mut Context<Self>,
    ) {
        let Some(manifest) = self
            .ide_plugin_manifests
            .iter()
            .find(|m| m.id == plugin_id)
            .cloned()
        else {
            return;
        };
        let chat_dir = self.config.chat_dir.clone();
        let workspace = self.panel_workspace.display().to_string();
        let file = self
            .active_source_path()
            .map(|p| p.display().to_string());
        let req = crate::ide_plugin_runtime::PluginHookRequest {
            hook: "command".into(),
            workspace,
            file,
            content: None,
            prefix: Some(hook_cmd),
            line: None,
        };
        cx.spawn(async move |this, cx| {
            let (resp, log) = cx
                .background_spawn(async move {
                    crate::ide_plugin_runtime::invoke_plugin_hook(&chat_dir, &manifest, &req)
                })
                .await;
            let _ = this.update(cx, |wb, cx| {
                let toast = resp
                    .and_then(|r| r.message)
                    .unwrap_or_else(|| log.summary.clone());
                let ok = log.ok;
                wb.plugin_runtime_logs.push(log);
                if wb.plugin_runtime_logs.len() > 24 {
                    wb.plugin_runtime_logs.remove(0);
                }
                if ok {
                    wb.notify_toast(toast, cx);
                } else {
                    wb.notify_warning(toast, cx);
                }
                cx.notify();
            });
        })
        .detach();
    }

    pub(crate) fn create_programmable_plugin_and_reload(&mut self, cx: &mut Context<Self>) {
        let id = self.next_unique_plugin_id("user.script");
        match crate::ide_plugin_runtime::create_programmable_plugin_scaffold(
            &self.config.chat_dir,
            &id,
        ) {
            Ok(_path) => {
                self.ide_plugin_manifests = load_installed_manifests(&self.config.chat_dir);
                #[cfg(not(test))]
                cx.reveal_path(&_path);
                self.notify_toast(
                    self.ui_locale.pick(
                        "已创建可编程脚本插件 (plugin.json + plugin.py)，保存源码即可触发实时钩子！",
                        "Created programmable plugin (plugin.json + plugin.py) with live save/completion hooks!",
                    ),
                    cx,
                );
                cx.notify();
            }
            Err(err) => {
                self.notify_warning(format!("Could not scaffold programmable plugin: {err}"), cx);
            }
        }
    }

    pub(super) fn render_ide_plugins_panel(
        &mut self,
        wide: f32,
        s: &StudioPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let loc = self.ui_locale;
        let themes = self.ide_themes_cached();
        let installed_fonts = self.ide_code_fonts_cached(cx);
        let active_theme_id = self.prefs.ide_theme_id.as_str();
        let active_keymap = self.prefs.ide_keymap;
        let active_pack = self.prefs.ide_icon_pack;
        let current_mono = mono_font(cx);

        let header = div()
            .h(px(34.))
            .flex_none()
            .pl(px(12.))
            .pr(px(6.))
            .border_b_1()
            .border_color(s.line_soft)
            .flex()
            .items_center()
            .gap(px(2.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_size(px(FS_TAG))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(s.muted)
                    .child(loc.pick("插件与扩展", "PLUGINS & EXTENSIONS")),
            )
            .child(
                icon_button_sm(
                    "ide-plugins-open-dir",
                    ProIcon::FolderOpen,
                    loc.pick("打开自定义插件目录", "Open plugins folder"),
                    s,
                )
                .on_press(cx, |wb, _, cx| wb.open_ide_plugins_folder(cx)),
            )
            .child(
                icon_button_sm(
                    "ide-plugins-reload",
                    ProIcon::Refresh,
                    loc.pick("重新加载插件", "Reload plugins"),
                    s,
                )
                .on_press(cx, |wb, _, cx| wb.reload_ide_plugins(cx)),
            );

        let section_title = |label: &str| {
            div()
                .px(px(10.))
                .pt(px(10.))
                .pb(px(4.))
                .text_size(px(FS_TAG))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(s.muted)
                .child(label.to_owned())
        };

        // 1. Theme Plugins
        let mut theme_rows = div().flex().flex_col().gap(px(4.)).px(px(8.));
        for (ix, theme) in themes.into_iter().enumerate() {
            let selected = theme.id.eq_ignore_ascii_case(active_theme_id);
            let tid = theme.id.clone();
            let swatches = theme.swatches();
            let badge = if theme.source_kind() == IdeThemeSource::UserPlugin {
                Some(loc.pick("自定义", "Custom"))
            } else if theme.id == crate::ide_theme::DEFAULT_IDE_THEME_ID {
                Some(loc.pick("默认", "Default"))
            } else {
                None
            };
            theme_rows = theme_rows.child(
                Tactile::soft(("ide-plugin-theme", ix), s)
                    .w_full()
                    .h_auto()
                    .px(px(9.))
                    .py(px(7.))
                    .radius(R_SM)
                    .outlined(
                        if selected { s.primary } else { s.line_soft },
                        s.line_strong,
                    )
                    .flex_col()
                    .items_start()
                    .gap(px(5.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(theme.name),
                            )
                            .when_some(badge, |row, tag| {
                                row.child(
                                    div()
                                        .flex_none()
                                        .px(px(5.))
                                        .py(px(1.))
                                        .rounded(px(4.))
                                        .bg(s.surface)
                                        .text_size(px(10.))
                                        .text_color(s.muted)
                                        .child(tag),
                                )
                            })
                            .when(selected, |row| {
                                row.child(pro_icon(ProIcon::Check, 12., s.primary))
                            }),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .children(swatches.into_iter().map(|col| {
                                div()
                                    .size(px(10.))
                                    .rounded(px(3.))
                                    .bg(col)
                                    .border_1()
                                    .border_color(s.line_soft)
                            })),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.select_ide_theme_plugin(tid.clone(), cx);
                    }),
            );
        }
        theme_rows = theme_rows.child(
            div().pt(px(2.)).child(
                soft_button_sm(
                    "ide-plugin-new-theme",
                    loc.pick("+ 创建自定义主题插件", "+ New theme plugin"),
                    s,
                )
                .w_full()
                .justify_center()
                .on_press(cx, |wb, _, cx| {
                    wb.create_and_open_theme_plugin_template(cx)
                }),
            ),
        );

        // 2. Keymap Plugins
        let mut keymap_rows = div().flex().flex_col().gap(px(4.)).px(px(8.));
        for (ix, preset) in IdeKeymapPreset::ALL.into_iter().enumerate() {
            let selected = preset == active_keymap;
            keymap_rows = keymap_rows.child(
                Tactile::soft(("ide-plugin-keymap", ix), s)
                    .w_full()
                    .h_auto()
                    .px(px(9.))
                    .py(px(7.))
                    .radius(R_SM)
                    .outlined(
                        if selected { s.primary } else { s.line_soft },
                        s.line_strong,
                    )
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(5.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(s.ink)
                                    .child(preset.label(loc)),
                            )
                            .when(selected, |row| {
                                row.child(pro_icon(ProIcon::Check, 12., s.primary))
                            }),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(preset.description(loc)),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.select_ide_keymap_plugin(preset, cx);
                    }),
            );
        }

        // 3. Font & Ligatures
        let mut font_chips = div().flex().flex_wrap().gap(px(4.)).px(px(8.));
        for (ix, installed) in installed_fonts.into_iter().enumerate() {
            let selected = current_mono.eq_ignore_ascii_case(installed.as_ref());
            let chosen = installed.to_string();
            font_chips = font_chips.child(
                Tactile::soft(("ide-plugin-font", ix), s)
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_SM)
                    .outlined(
                        if selected { s.primary } else { s.line_soft },
                        s.line_strong,
                    )
                    .text_size(px(FS_TAG))
                    .ink(if selected { s.ink } else { s.text }, s.ink)
                    .child(installed)
                    .on_press(cx, move |wb, _, cx| {
                        wb.prefs.code_font_family = Some(chosen.clone());
                        wb.save_prefs();
                        crate::sync_desktop_mode_theme(
                            wb.ide_active(),
                            wb.theme_mode,
                            &wb.prefs,
                            &wb.config.chat_dir,
                            cx,
                        );
                        wb.ide_surface.cached_palette = None;
                        cx.notify();
                    }),
            );
        }
        let mut size_chips = div().flex().flex_wrap().items_center().gap(px(4.)).px(px(8.)).pt(px(4.));
        for (ix, size) in [12.0f32, 13.0, 14.0, 15.0, 16.0].into_iter().enumerate() {
            let selected = (self.prefs.code_font_size - size).abs() < 0.1;
            size_chips = size_chips.child(
                Tactile::soft(("ide-plugin-font-size", ix), s)
                    .h(px(24.))
                    .px(px(7.))
                    .radius(R_SM)
                    .outlined(
                        if selected { s.primary } else { s.line_soft },
                        s.line_strong,
                    )
                    .text_size(px(FS_TAG))
                    .child(format!("{size:.0}px"))
                    .on_press(cx, move |wb, _, cx| {
                        wb.prefs.code_font_size = size;
                        wb.save_prefs();
                        crate::sync_desktop_mode_theme(
                            wb.ide_active(),
                            wb.theme_mode,
                            &wb.prefs,
                            &wb.config.chat_dir,
                            cx,
                        );
                        wb.ide_surface.cached_palette = None;
                        cx.notify();
                    }),
            );
        }

        // 4. Icon Pack Plugins
        let mut icon_rows = div().flex().flex_wrap().gap(px(4.)).px(px(8.));
        for (ix, pack) in IdeIconPack::ALL.into_iter().enumerate() {
            let selected = pack == active_pack;
            icon_rows = icon_rows.child(
                Tactile::soft(("ide-plugin-icons", ix), s)
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_SM)
                    .outlined(
                        if selected { s.primary } else { s.line_soft },
                        s.line_strong,
                    )
                    .text_size(px(FS_TAG))
                    .child(pack.label(loc))
                    .on_press(cx, move |wb, _, cx| wb.select_ide_icon_pack(pack, cx)),
            );
        }

        // 5. Language & Toolchain Extensions
        let mut ext_rows = div().flex().flex_col().gap(px(4.)).px(px(8.)).pb(px(14.));
        for (ix, ext) in IDE_EXTENSIONS.iter().enumerate() {
            let enabled = is_extension_enabled(&self.prefs.ide_disabled_plugins, ext.id);
            let ext_id = ext.id;
            ext_rows = ext_rows.child(
                Tactile::soft(("ide-plugin-ext", ix), s)
                    .w_full()
                    .h_auto()
                    .px(px(9.))
                    .py(px(7.))
                    .radius(R_CTRL)
                    .outlined(s.line_soft, s.line_strong)
                    .flex_col()
                    .items_start()
                    .gap(px(3.))
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .child(pro_icon(
                                ext.icon,
                                13.,
                                if enabled { s.primary } else { s.muted },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if enabled { s.ink } else { s.muted })
                                    .child(ext.name),
                            )
                            .child(
                                div()
                                    .flex_none()
                                    .px(px(6.))
                                    .py(px(1.))
                                    .rounded_full()
                                    .bg(if enabled {
                                        s.primary.opacity(0.16)
                                    } else {
                                        s.surface
                                    })
                                    .text_size(px(10.))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if enabled { s.primary } else { s.muted })
                                    .child(if enabled {
                                        loc.pick("已启用", "On")
                                    } else {
                                        loc.pick("已停用", "Off")
                                    }),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(loc.pick(ext.summary_zh, ext.summary_en)),
                    )
                    .on_press(cx, move |wb, _, cx| {
                        wb.toggle_ide_extension(ext_id, cx);
                    }),
            );
        }

        // Installed User/Catalog Declarative Plugins + Installable Catalog
        let installed_ids: std::collections::BTreeSet<String> = self
            .ide_plugin_manifests
            .iter()
            .map(|m| m.id.clone())
            .collect();
        let mut user_plugin_rows = div().px(px(8.)).pb(px(6.)).flex().flex_col().gap(px(4.));
        user_plugin_rows = user_plugin_rows.child(
            div()
                .flex()
                .flex_wrap()
                .gap(px(4.))
                .pb(px(4.))
                .child(
                    soft_button_sm(
                        "ide-plugin-new-scaffold",
                        loc.pick("+ 新建扩展插件", "+ New Plugin"),
                        s,
                    )
                    .on_press(cx, |wb, _, cx| wb.create_and_open_ide_plugin_scaffold(cx)),
                )
                .child(
                    soft_button_sm(
                        "ide-plugin-open-ext-dir",
                        loc.pick("打开扩展目录", "Extensions Dir"),
                        s,
                    )
                    .on_press(cx, |wb, _, cx| {
                        let d = extensions_dir(&wb.config.chat_dir);
                        let _ = std::fs::create_dir_all(&d);
                        #[cfg(not(test))]
                        cx.reveal_path(&d);
                        #[cfg(test)]
                        let _ = cx;
                    }),
                ),
        );
        for (idx, m) in self.ide_plugin_manifests.iter().enumerate() {
            let enabled = is_extension_enabled(&self.prefs.ide_disabled_plugins, &m.id);
            let id_toggle = m.id.clone();
            let id_rm = m.id.clone();
            let is_persistent = m
                .mode
                .as_deref()
                .is_some_and(|mode| mode.eq_ignore_ascii_case("persistent"));
            let mode_badge = if is_persistent {
                "⚡ Persistent Host · "
            } else if m.entrypoint.is_some() {
                "Script · "
            } else {
                ""
            };
            let contrib = format!(
                "{mode_badge}{} snippets · {} cmds · {} keys · {} LSP",
                m.snippets.len(),
                m.commands.len(),
                m.keybindings.len(),
                m.language_servers.len()
            );
            user_plugin_rows = user_plugin_rows.child(
                div()
                    .p(px(7.))
                    .rounded(px(R_CTRL))
                    .bg(s.card)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if enabled { s.ink } else { s.muted })
                                    .child(m.name.clone()),
                            )
                            .child(
                                soft_button_sm(
                                    ("ide-user-pl-toggle", idx),
                                    if enabled { loc.pick("停用", "Disable") } else { loc.pick("启用", "Enable") },
                                    s,
                                )
                                .on_press(cx, move |wb, _, cx| wb.toggle_ide_extension(&id_toggle, cx)),
                            )
                            .child(
                                Tactile::ghost(("ide-user-pl-rm", idx), s)
                                    .size(px(20.))
                                    .justify_center()
                                    .tip(loc.pick("卸载插件", "Uninstall"))
                                    .child(pro_icon(ProIcon::Close, 10., s.muted))
                                    .on_press(cx, move |wb, _, cx| wb.uninstall_ide_plugin(&id_rm, cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(m.description.clone()),
                    )
                    .child(
                        div()
                            .font_family(mono_font(cx))
                            .text_size(px(10.))
                            .text_color(s.pro.accent_info)
                            .child(contrib),
                    ),
            );
        }

        let mut catalog_rows = div().px(px(8.)).pb(px(12.)).flex().flex_col().gap(px(4.));
        for (idx, pkg) in bundled_plugin_catalog().into_iter().enumerate() {
            if installed_ids.contains(&pkg.id) {
                continue;
            }
            let pkg_id = pkg.id.clone();
            catalog_rows = catalog_rows.child(
                div()
                    .p(px(7.))
                    .rounded(px(R_CTRL))
                    .bg(s.surface)
                    .border_1()
                    .border_color(s.line_soft)
                    .flex()
                    .flex_col()
                    .gap(px(3.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(6.))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .text_size(px(FS_META))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(pkg.name),
                            )
                            .child(
                                soft_button_sm(("ide-cat-install", idx), loc.pick("安装", "Install"), s)
                                    .on_press(cx, move |wb, _, cx| wb.install_bundled_ide_plugin(&pkg_id, cx)),
                            ),
                    )
                    .child(
                        div()
                            .text_size(px(10.5))
                            .text_color(s.muted)
                            .child(pkg.description),
                    ),
            );
        }

        let runtime_logs_section = (!self.plugin_runtime_logs.is_empty()).then(|| {
            let mut log_col = div().px(px(8.)).pb(px(12.)).flex().flex_col().gap(px(3.));
            for entry in self.plugin_runtime_logs.iter().rev().take(8) {
                log_col = log_col.child(
                    div()
                        .min_w_0()
                        .whitespace_normal()
                        .px(px(6.))
                        .py(px(3.))
                        .rounded(px(4.))
                        .bg(s.surface)
                        .font_family(mono_font(cx))
                        .text_size(px(10.))
                        .text_color(if entry.ok { s.muted } else { s.pro.red_ink })
                        .child(format!(
                            "[{} · {} · {}ms] {}",
                            entry.plugin_id, entry.hook, entry.elapsed_ms, entry.summary
                        )),
                );
            }
            log_col
        });

        let script_plugin_btn = div()
            .px(px(8.))
            .pb(px(6.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .child(
                Tactile::soft("ide-create-persistent-plugin", s)
                    .w_full()
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_SM)
                    .outlined(s.line_soft, s.line_strong)
                    .text_size(px(FS_TAG))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(loc.pick(
                                "+ 新建常驻插件 (Persistent JSON-RPC Host)",
                                "+ New Persistent Plugin (JSON-RPC Host)",
                            )),
                    )
                    .on_press(cx, |wb, _, cx| wb.create_persistent_plugin_and_reload(cx)),
            )
            .child(
                Tactile::soft("ide-create-script-plugin", s)
                    .w_full()
                    .h(px(26.))
                    .px(px(8.))
                    .radius(R_SM)
                    .outlined(s.line_soft, s.line_strong)
                    .text_size(px(FS_TAG))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .child(loc.pick(
                                "+ 新建单次脚本插件 (Python/JS Runtime)",
                                "+ New Oneshot Script Plugin",
                            )),
                    )
                    .on_press(cx, |wb, _, cx| wb.create_programmable_plugin_and_reload(cx)),
            );

        div()
            .w(px(wide))
            .h_full()
            .flex_none()
            .overflow_hidden()
            .flex()
            .flex_col()
            .bg(s.stage)
            .border_r_1()
            .border_color(s.line_soft)
            .child(header)
            .child(
                div()
                    .id("ide-plugins-scroll")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .flex()
                    .flex_col()
                    .child(section_title(loc.pick("主题插件", "THEME PLUGINS")))
                    .child(theme_rows)
                    .child(section_title(loc.pick("快捷键方案插件", "KEYMAP PLUGINS")))
                    .child(keymap_rows)
                    .child(section_title(loc.pick("代码字体与字号", "CODE FONT & SIZE")))
                    .child(font_chips)
                    .child(size_chips)
                    .child(section_title(loc.pick("文件图标包", "ICON PACK")))
                    .child(icon_rows)
                    .child(section_title(loc.pick("语言与工程扩展", "LANGUAGE EXTENSIONS")))
                    .child(ext_rows)
                    .child(section_title(loc.pick("已安装扩展插件", "INSTALLED EXTENSIONS")))
                    .child(script_plugin_btn)
                    .child(user_plugin_rows)
                    .when_some(runtime_logs_section, |col, logs| {
                        col.child(section_title(loc.pick("插件运行时日志", "PLUGIN RUNTIME LOG")))
                            .child(logs)
                    })
                    .child(section_title(loc.pick("推荐扩展包（一键安装）", "EXTENSION CATALOG")))
                    .child(catalog_rows),
            )
            .into_any_element()
    }
}
